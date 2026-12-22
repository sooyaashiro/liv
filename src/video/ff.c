// Puente mínimo con FFmpeg: abrir, leer, decodificar en la gráfica y entregar texturas.
#define COBJMACROS
#include <initguid.h>
#include <libavcodec/avcodec.h>
#include <libavformat/avformat.h>
#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_d3d11va.h>
#include <libavutil/mastering_display_metadata.h>
#include <libavutil/imgutils.h>
#include <libavutil/time.h>
#include <libavutil/display.h>
#include <libavutil/opt.h>
#include <libavutil/pixdesc.h>
#include <libswresample/swresample.h>
#include <libswscale/swscale.h>
#include <stdatomic.h>

DEFINE_GUID(PERFIL_AV1, 0xb8be4ccb, 0xcf53, 0x46ba, 0x8d, 0x59, 0xd6, 0xb8, 0xa6, 0xda, 0x5d, 0x2a);

typedef struct {
    AVFormatContext *fmt;
    AVCodecContext *v, *a, *s[64];
    AVBufferRef *dev;
    struct SwsContext *sws;
    SwrContext *swr;
    AVFrame *vf, *af;
    int vi, ai, rate, ch, soft, queue;
    double t0;
    int64_t until; // la lectura se rinde a esta hora (0: nunca)
    atomic_int abort;
    AVIOContext *pb;
    HANDLE file;
} Ff;

// ---------------------------------------------------------------- lectura del archivo
// Como la de FFmpeg, pero deja que otros lo renombren, muevan o borren mientras se ve.

static int f_read(void *o, uint8_t *b, int n) {
    DWORD got = 0;
    if (!ReadFile(((Ff *)o)->file, b, n, &got, NULL)) return AVERROR(EIO);
    return got ? (int)got : AVERROR_EOF;
}
static int64_t f_seek(void *o, int64_t at, int how) {
    LARGE_INTEGER d = {.QuadPart = at}, r;
    HANDLE f = ((Ff *)o)->file;
    if (how & AVSEEK_SIZE) return GetFileSizeEx(f, &r) ? r.QuadPart : AVERROR(EIO);
    how &= 3;
    return SetFilePointerEx(f, d, &r, how == SEEK_SET ? FILE_BEGIN : how == SEEK_CUR ? FILE_CURRENT : FILE_END) ? r.QuadPart : AVERROR(EIO);
}
// Liv abre un único medio con su propio descriptor. No cargar recursos secundarios.
static int solo_medio(AVFormatContext *ctx, AVIOContext **pb, const char *url, int flags, AVDictionary **opts) {
    return AVERROR(EACCES);
}
static int f_open(Ff *h, const char *path, int size, AVDictionary **op) {
    int n = MultiByteToWideChar(CP_UTF8, 0, path, -1, NULL, 0), k = 0, unc = !strncmp(path, "\\\\", 2), raw = !strncmp(path, "\\\\?", 3);
    if (!n) return AVERROR(EINVAL);
    wchar_t *w = av_malloc((n + 16) * sizeof *w);
    if (!w) return AVERROR(ENOMEM);
    // las rutas de más de 260 letras necesitan el prefijo
    if (n > 250 && !raw) {
        wcscpy(w, unc ? L"\\\\?\\UNC" : L"\\\\?\\");
        k = (int)wcslen(w);
    }
    MultiByteToWideChar(CP_UTF8, 0, path + (k && unc), -1, w + k, n);
    for (int i = k; w[i]; i++)
        if (w[i] == '/') w[i] = '\\';
    h->file = CreateFileW(w, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, OPEN_EXISTING, 0, NULL);
    DWORD e = GetLastError();
    av_free(w);
    if (h->file == INVALID_HANDLE_VALUE) {
        h->file = NULL;
        avformat_free_context(h->fmt);
        h->fmt = NULL;
        return e == ERROR_FILE_NOT_FOUND || e == ERROR_PATH_NOT_FOUND ? AVERROR(ENOENT) : e == ERROR_ACCESS_DENIED || e == ERROR_SHARING_VIOLATION ? AVERROR(EACCES) : AVERROR(EIO);
    }
    unsigned char *buf = av_malloc(size);
    if (!buf) return AVERROR(ENOMEM);
    h->pb = avio_alloc_context(buf, size, 0, h, f_read, NULL, f_seek);
    if (!h->pb) { av_free(buf); return AVERROR(ENOMEM); }
    h->fmt->io_open = solo_medio;
    h->fmt->flags |= AVFMT_FLAG_CUSTOM_IO;
    h->fmt->pb = h->pb;
    return avformat_open_input(&h->fmt, path, NULL, op);
}
static void f_close(Ff *h) {
    if (h->pb) av_freep(&h->pb->buffer);
    avio_context_free(&h->pb);
    if (h->file) CloseHandle(h->file);
    h->file = NULL;
}

typedef struct {
    double dur, fps, sar;
    int w, h, rot, video, audio, probed;
    char codec[32], acodec[32];
    int streams, chapters;
    double rate;
    char format[32];
} FfInfo;

typedef struct {
    AVFrame *av;
    ID3D11Texture2D *tex;
    const uint8_t *d0, *d1;
    double pts, dur;
    int idx, s0, s1, w, h, ten, space, full, trc, prim, inter, wide;
    float peak;
} FfFrame;

typedef struct {
    int id, kind, ch, rate, def;
    char codec[24], lang[16], title[96];
} FfTrack;

typedef struct {
    int id, x, y, w, h, cw, ch;
    double start, end;
    char *text;
    uint8_t *rgba;
} FfSub;

static int on_abort(void *p) { Ff *h = p; return atomic_load(&h->abort) || (h->until && av_gettime_relative() > h->until); }

void *ff_device(ID3D11Device *d) {
    av_log_set_level(AV_LOG_FATAL);
    AVBufferRef *r = av_hwdevice_ctx_alloc(AV_HWDEVICE_TYPE_D3D11VA);
    AVD3D11VADeviceContext *c = ((AVHWDeviceContext *)r->data)->hwctx;
    ID3D11Device_AddRef(d);
    c->device = d;
    if (av_hwdevice_ctx_init(r) < 0) av_buffer_unref(&r);
    return r;
}

static enum AVPixelFormat pick(AVCodecContext *c, const enum AVPixelFormat *f) {
    Ff *h = c->opaque;
    for (const enum AVPixelFormat *p = f; *p != AV_PIX_FMT_NONE; p++) {
        if (*p != AV_PIX_FMT_D3D11 || h->soft || !h->dev) continue;
        AVBufferRef *r = NULL;
        if (avcodec_get_hw_frames_parameters(c, h->dev, AV_PIX_FMT_D3D11, &r) < 0) continue;
        AVHWFramesContext *fc = (AVHWFramesContext *)r->data;
        // que el sombreador lea la misma textura en que escribe el decodificador: ni una copia
        ((AVD3D11VAFramesContext *)fc->hwctx)->BindFlags |= D3D11_BIND_DECODER | D3D11_BIND_SHADER_RESOURCE;
        if (fc->initial_pool_size) fc->initial_pool_size += h->queue;
        if (av_hwframe_ctx_init(r) < 0) { av_buffer_unref(&r); continue; }
        av_buffer_unref(&c->hw_frames_ctx);
        c->hw_frames_ctx = r;
        return *p;
    }
    for (const enum AVPixelFormat *p = f; *p != AV_PIX_FMT_NONE; p++)
        if (!(av_pix_fmt_desc_get(*p)->flags & AV_PIX_FMT_FLAG_HWACCEL)) return *p;
    return AV_PIX_FMT_NONE;
}

static int gpu_av1(AVBufferRef *dev) {
    if (!dev) return 0;
    AVD3D11VADeviceContext *c = ((AVHWDeviceContext *)dev->data)->hwctx;
    BOOL ok = 0;
    return c->video_device && SUCCEEDED(ID3D11VideoDevice_CheckVideoDecoderFormat(c->video_device, &PERFIL_AV1, DXGI_FORMAT_NV12, &ok)) && ok;
}

int ff_vopen(Ff *h, int soft) {
    AVStream *s = h->fmt->streams[h->vi];
    const AVCodec *k = NULL;
    avcodec_free_context(&h->v);
    if (s->codecpar->codec_id == AV_CODEC_ID_AV1 && !soft && gpu_av1(h->dev)) k = avcodec_find_decoder_by_name("av1");
    if (!k) k = avcodec_find_decoder(s->codecpar->codec_id);
    if (!k) return -1;
    int hw = 0;
    const AVCodecHWConfig *g;
    for (int i = 0; (g = avcodec_get_hw_config(k, i)); i++) hw |= g->pix_fmt == AV_PIX_FMT_D3D11;
    h->soft = soft || !hw;
    h->v = avcodec_alloc_context3(k);
    if (!h->v) return AVERROR(ENOMEM);
    if (avcodec_parameters_to_context(h->v, s->codecpar) < 0) return AVERROR_INVALIDDATA;
    h->v->opaque = h;
    h->v->get_format = pick;
    h->v->pkt_timebase = s->time_base;
    h->v->thread_count = h->soft ? 0 : 1; // con la gráfica, más hilos sólo gastan memoria
    return avcodec_open2(h->v, k, NULL);
}

void ff_close(Ff *h) {
    if (!h) return;
    avcodec_free_context(&h->v);
    avcodec_free_context(&h->a);
    for (int i = 0; i < 64; i++) avcodec_free_context(&h->s[i]);
    sws_freeContext(h->sws);
    swr_free(&h->swr);
    av_frame_free(&h->vf);
    av_frame_free(&h->af);
    av_buffer_unref(&h->dev);
    avformat_close_input(&h->fmt);
    f_close(h);
    av_free(h);
}

// want: pista de sonido, -1 la mejor, -2 ninguna, -3 sólo interesan los subtítulos
Ff *ff_open(const char *path, AVBufferRef *dev, int queue, int rate, int ch, int want, int soft, FfInfo *o, char *err) {
    Ff *h = av_mallocz(sizeof *h);
    int e = AVERROR(ENOMEM);
    if (!h) goto bad;
    memset(o, 0, sizeof *o);
    h->fmt = avformat_alloc_context();
    if (!h->fmt) goto bad;
    h->fmt->interrupt_callback = (AVIOInterruptCB){on_abort, h};
    h->queue = queue;
    if ((e = f_open(h, path, 1 << 17, NULL)) < 0) goto bad;
    // MP4 y MKV ya lo declaran todo en la cabecera: analizar el contenido sería perder tiempo
    int need = !strstr(h->fmt->iformat->name, "mp4") && !strstr(h->fmt->iformat->name, "matroska");
    int seen = 0;
    for (unsigned i = 0; i < h->fmt->nb_streams; i++) {
        AVCodecParameters *p = h->fmt->streams[i]->codecpar;
        if (p->codec_type == AVMEDIA_TYPE_VIDEO) seen = 1, need |= !p->width || !p->codec_id;
        if (p->codec_type == AVMEDIA_TYPE_AUDIO) need |= !p->sample_rate || !p->ch_layout.nb_channels || !p->codec_id;
    }
    if (need || !seen) { o->probed = 1; if ((e = avformat_find_stream_info(h->fmt, NULL)) < 0) goto bad; }
    h->vi = av_find_best_stream(h->fmt, AVMEDIA_TYPE_VIDEO, -1, -1, NULL, 0);
    h->ai = want <= -2 ? -1 : av_find_best_stream(h->fmt, AVMEDIA_TYPE_AUDIO, want, h->vi, NULL, 0);
    if (h->vi >= 0 && h->fmt->streams[h->vi]->disposition & AV_DISPOSITION_ATTACHED_PIC) h->vi = -1;
    if (want == -3) h->vi = -1;
    else if (h->vi < 0 && h->ai < 0) { e = AVERROR_STREAM_NOT_FOUND; goto bad; }
    if (dev) h->dev = av_buffer_ref(dev);
    if (h->vi >= 0 && (e = ff_vopen(h, soft)) < 0) goto bad;
    if (h->ai >= 0 && rate) {
        AVStream *s = h->fmt->streams[h->ai];
        const AVCodec *k = avcodec_find_decoder(s->codecpar->codec_id);
        if (k) {
            h->a = avcodec_alloc_context3(k);
            avcodec_parameters_to_context(h->a, s->codecpar);
            h->a->pkt_timebase = s->time_base;
            if (avcodec_open2(h->a, k, NULL) < 0) avcodec_free_context(&h->a);
        }
    }
    for (int i = 0; i < (int)h->fmt->nb_streams; i++)
        if (i != h->vi && !(i == h->ai && h->a)) {
            AVStream *s = h->fmt->streams[i];
            const AVCodec *k = s->codecpar->codec_type == AVMEDIA_TYPE_SUBTITLE && i < 64 && want != -2 ? avcodec_find_decoder(s->codecpar->codec_id) : NULL;
            if (k) {
                h->s[i] = avcodec_alloc_context3(k);
                avcodec_parameters_to_context(h->s[i], s->codecpar);
                h->s[i]->pkt_timebase = s->time_base;
                if (avcodec_open2(h->s[i], k, NULL) < 0) avcodec_free_context(&h->s[i]);
            }
            if (i >= 64 || !h->s[i]) s->discard = AVDISCARD_ALL;
        }
    h->rate = rate; h->ch = ch;
    h->vf = av_frame_alloc(); h->af = av_frame_alloc();
    if (!h->vf || !h->af) { e = AVERROR(ENOMEM); goto bad; }
    // sin analizar el contenido, inicio y duración sólo constan en cada pista
    double end = h->fmt->duration > 0 ? h->fmt->duration / (double)AV_TIME_BASE : 0;
    h->t0 = h->fmt->start_time == AV_NOPTS_VALUE ? 1e9 : h->fmt->start_time / (double)AV_TIME_BASE;
    for (int i = 0; i < (int)h->fmt->nb_streams; i++) {
        AVStream *q = h->fmt->streams[i];
        if (i != h->vi && !(i == h->ai && h->a)) continue;
        if (h->fmt->start_time == AV_NOPTS_VALUE && q->start_time != AV_NOPTS_VALUE) h->t0 = FFMIN(h->t0, q->start_time * av_q2d(q->time_base));
        if (h->fmt->duration <= 0 && q->duration > 0) end = FFMAX(end, q->duration * av_q2d(q->time_base));
    }
    if (h->t0 > 9e8) h->t0 = 0;
    o->dur = end;
    o->audio = h->a != NULL;
    o->streams = h->fmt->nb_streams; o->chapters = h->fmt->nb_chapters;
    o->rate = h->fmt->bit_rate;
    snprintf(o->format, sizeof o->format, "%s", h->fmt->iformat->name);
    if (h->a) snprintf(o->acodec, sizeof o->acodec, "%s", h->a->codec->name);
    if (h->vi < 0) return h;
    AVStream *s = h->fmt->streams[h->vi];
    AVRational r = s->avg_frame_rate.num ? s->avg_frame_rate : s->r_frame_rate, sar = av_guess_sample_aspect_ratio(h->fmt, s, NULL);
    o->fps = r.num ? av_q2d(r) : 0;
    o->sar = sar.num ? av_q2d(sar) : 1;
    o->w = s->codecpar->width; o->h = s->codecpar->height;
    o->video = 1;
    const AVPacketSideData *m = av_packet_side_data_get(s->codecpar->coded_side_data, s->codecpar->nb_coded_side_data, AV_PKT_DATA_DISPLAYMATRIX);
    if (m) { double a = -av_display_rotation_get((const int32_t *)m->data); o->rot = ((int)(a / 90 + (a < 0 ? -.5 : .5)) % 4 + 4) % 4; }
    snprintf(o->codec, sizeof o->codec, "%s", h->v->codec->name);
    return h;
bad:
    av_strerror(e, err, 200);
    ff_close(h);
    return NULL;
}

void ff_abort(Ff *h, int v) { atomic_store(&h->abort, v); }

// 0 video, 1 audio, 2 subtítulo, -1 fin
int ff_read(Ff *h, AVPacket **out, double *pts) {
    AVPacket *p = av_packet_alloc();
    for (int bad = 0;;) {
        int e = av_read_frame(h->fmt, p);
        if (e < 0) {
            if (e == AVERROR(EAGAIN) || (e != AVERROR_EOF && !on_abort(h) && ++bad < 50)) continue;
            av_packet_free(&p);
            return -1;
        }
        int k = p->stream_index == h->vi ? 0 : p->stream_index == h->ai && h->a ? 1 : p->stream_index < 64 && h->s[p->stream_index] ? 2 : -1;
        if (k >= 0) {
            int64_t t = p->pts != AV_NOPTS_VALUE ? p->pts : p->dts;
            *pts = t == AV_NOPTS_VALUE ? NAN : t * av_q2d(h->fmt->streams[p->stream_index]->time_base) - h->t0;
            *out = p;
            return k;
        }
        av_packet_unref(p);
    }
}
int ff_size(AVPacket *p) { return p->size; }
void ff_pfree(AVPacket *p) { av_packet_free(&p); }

int ff_seek(Ff *h, double t) {
    // sin índice (MPEG de TV) el salto cae a ojo: se apunta antes y se decodifica hasta el punto exacto
    if (!strncmp(h->fmt->iformat->name, "mpeg", 4)) t = FFMAX(t - 1.5, 0);
    int64_t x = (int64_t)((t + h->t0) * AV_TIME_BASE);
    int e = avformat_seek_file(h->fmt, -1, INT64_MIN, x, x, 0);
    return e < 0 ? av_seek_frame(h->fmt, -1, x, AVSEEK_FLAG_BACKWARD) : e;
}

void ff_vskip(Ff *h, int on) { h->v->skip_frame = on ? AVDISCARD_NONREF : AVDISCARD_DEFAULT; }
void ff_vflush(Ff *h) { avcodec_flush_buffers(h->v); }
void ff_aflush(Ff *h) { avcodec_flush_buffers(h->a); swr_free(&h->swr); }
int ff_vsend(Ff *h, AVPacket *p) { int e = avcodec_send_packet(h->v, p); av_packet_free(&p); return e; }
int ff_asend(Ff *h, AVPacket *p) { int e = avcodec_send_packet(h->a, p); av_packet_free(&p); return e; }
void ff_ffree(AVFrame *f) { av_frame_free(&f); }

// 1 cuadro, 0 falta entrada, -1 fin, -2 hay que reabrir sin gráfica (con todos los hilos)
int ff_vrecv(Ff *h, FfFrame *o) {
    int e = avcodec_receive_frame(h->v, h->vf);
    if (e == AVERROR(EAGAIN)) return 0;
    if (e == AVERROR_EOF) return -1;
    if (e < 0) return 0;
    AVFrame *f = h->vf;
    const AVFrameSideData *sd;
    if (f->format != AV_PIX_FMT_D3D11 && !h->soft) { av_frame_unref(f); return -2; }
    AVRational tb = h->fmt->streams[h->vi]->time_base;
    memset(o, 0, sizeof *o);
    o->pts = f->best_effort_timestamp == AV_NOPTS_VALUE ? NAN : f->best_effort_timestamp * av_q2d(tb) - h->t0;
    o->dur = f->duration * av_q2d(tb);
    o->w = f->width; o->h = f->height;
    o->space = f->colorspace; o->full = f->color_range == AVCOL_RANGE_JPEG;
    o->trc = f->color_trc; o->prim = f->color_primaries;
    o->inter = f->flags & AV_FRAME_FLAG_INTERLACED ? f->flags & AV_FRAME_FLAG_TOP_FIELD_FIRST ? 1 : 2 : 0;
    if ((sd = av_frame_get_side_data(f, AV_FRAME_DATA_CONTENT_LIGHT_LEVEL))) o->peak = ((AVContentLightMetadata *)sd->data)->MaxCLL;
    if (o->peak < 1 && (sd = av_frame_get_side_data(f, AV_FRAME_DATA_MASTERING_DISPLAY_METADATA)) && ((AVMasteringDisplayMetadata *)sd->data)->has_luminance)
        o->peak = av_q2d(((AVMasteringDisplayMetadata *)sd->data)->max_luminance);
    if (f->format == AV_PIX_FMT_D3D11) {
        o->tex = (ID3D11Texture2D *)f->data[0];
        o->idx = (int)(intptr_t)f->data[1];
        o->ten = ((AVHWFramesContext *)f->hw_frames_ctx->data)->sw_format != AV_PIX_FMT_NV12;
        o->av = av_frame_alloc();
        av_frame_move_ref(o->av, f);
        return 1;
    }
    const AVPixFmtDescriptor *d = av_pix_fmt_desc_get(f->format);
    o->ten = d->comp[0].depth > 8;
    int rgb = d->flags & (AV_PIX_FMT_FLAG_RGB | AV_PIX_FMT_FLAG_PAL);
    if (rgb) o->space = AVCOL_SPC_BT709, o->full = 0;
    // con todo su color, o las letras de los GIF salen con los bordes corridos
    o->wide = rgb || (d->nb_components > 2 && !d->log2_chroma_w && !d->log2_chroma_h);
    AVFrame *n = av_frame_alloc();
    n->format = o->wide ? o->ten ? AV_PIX_FMT_P410 : AV_PIX_FMT_NV24 : o->ten ? AV_PIX_FMT_P010 : AV_PIX_FMT_NV12;
    n->width = f->width; n->height = f->height;
    av_frame_get_buffer(n, 64);
    int first = !h->sws;
    h->sws = sws_getCachedContext(h->sws, f->width, f->height, f->format, f->width, f->height, n->format, SWS_BILINEAR, NULL, NULL, NULL);
    if (!h->sws) { av_frame_free(&n); av_frame_unref(f); return 0; }
    // que no toque el color: de eso se encarga el sombreador
    if (first) {
        const int *k = sws_getCoefficients(SWS_CS_ITU709);
        sws_setColorspaceDetails(h->sws, k, rgb ? 1 : o->full, k, o->full, 0, 1 << 16, 1 << 16);
    }
    sws_scale(h->sws, (const uint8_t *const *)f->data, f->linesize, 0, f->height, n->data, n->linesize);
    av_frame_unref(f);
    o->av = n; o->d0 = n->data[0]; o->d1 = n->data[1]; o->s0 = n->linesize[0]; o->s1 = n->linesize[1];
    return 1;
}

// muestras escritas (>0), 0 falta entrada, -1 fin
int ff_arecv(Ff *h, float *out, int cap, double *pts) {
    int e = avcodec_receive_frame(h->a, h->af);
    if (e == AVERROR_EOF) return -1;
    if (e < 0) return 0;
    AVFrame *f = h->af;
    if (!h->swr) {
        AVChannelLayout l;
        av_channel_layout_default(&l, h->ch);
        if (f->ch_layout.order == AV_CHANNEL_ORDER_UNSPEC) av_channel_layout_default(&f->ch_layout, f->ch_layout.nb_channels);
        if (swr_alloc_set_opts2(&h->swr, &l, AV_SAMPLE_FMT_FLT, h->rate, &f->ch_layout, f->format, f->sample_rate, 0, NULL) < 0 || swr_init(h->swr) < 0) {
            swr_free(&h->swr); av_frame_unref(f); return 0;
        }
    }
    *pts = f->best_effort_timestamp == AV_NOPTS_VALUE ? NAN : f->best_effort_timestamp * av_q2d(h->fmt->streams[h->ai]->time_base) - h->t0 - swr_get_delay(h->swr, 1000000) / 1e6;
    uint8_t *q = (uint8_t *)out;
    int n = swr_convert(h->swr, &q, cap, (const uint8_t **)f->extended_data, f->nb_samples);
    av_frame_unref(f);
    return n > 0 ? n : 0;
}

static void tag(char *o, int n, AVDictionary *d, const char *k) {
    AVDictionaryEntry *e = av_dict_get(d, k, NULL, 0);
    snprintf(o, n, "%s", e ? e->value : "");
}
int ff_track(Ff *h, int i, FfTrack *o) {
    AVStream *s = h->fmt->streams[i];
    AVCodecParameters *p = s->codecpar;
    memset(o, 0, sizeof *o);
    o->id = i;
    o->kind = p->codec_type == AVMEDIA_TYPE_VIDEO ? 0 : p->codec_type == AVMEDIA_TYPE_AUDIO ? 1 : p->codec_type == AVMEDIA_TYPE_SUBTITLE ? 2 : 3;
    o->ch = p->ch_layout.nb_channels; o->rate = p->sample_rate;
    o->def = !!(s->disposition & AV_DISPOSITION_DEFAULT);
    snprintf(o->codec, sizeof o->codec, "%s", avcodec_get_name(p->codec_id));
    tag(o->lang, sizeof o->lang, s->metadata, "language");
    tag(o->title, sizeof o->title, s->metadata, "title");
    return i == h->ai;
}
double ff_chapter(Ff *h, int i, char *name, int n) {
    AVChapter *c = h->fmt->chapters[i];
    tag(name, n, c->metadata, "title");
    return c->start * av_q2d(c->time_base) - h->t0;
}
// decodifica un subtítulo; devuelve cuántas piezas dejó en `o` (texto ASS o imagen)
int ff_sub(Ff *h, AVPacket *p, double pts, FfSub *o, int cap) {
    AVCodecContext *c = h->s[p->stream_index];
    AVSubtitle s;
    int got = 0, n = 0;
    if (avcodec_decode_subtitle2(c, &s, &got, p) < 0 || !got) return 0;
    double a = pts + s.start_display_time / 1e3, dur = p->duration * av_q2d(h->fmt->streams[p->stream_index]->time_base);
    double b = s.end_display_time && s.end_display_time != UINT32_MAX ? pts + s.end_display_time / 1e3 : dur > 0 ? pts + dur : 1e9;
    for (unsigned i = 0; i < s.num_rects && n < cap; i++) {
        AVSubtitleRect *r = s.rects[i];
        FfSub *q = &o[n];
        memset(q, 0, sizeof *q);
        q->id = p->stream_index; q->start = a; q->end = b;
        if (r->ass) { q->text = av_strdup(r->ass); n++; }
        else if (r->text) { q->text = av_strdup(r->text); n++; }
        else if (r->type == SUBTITLE_BITMAP && r->w > 0 && r->h > 0) {
            q->x = r->x; q->y = r->y; q->w = r->w; q->h = r->h;
            q->cw = c->width ? c->width : h->v ? h->v->width : 1920; q->ch = c->height ? c->height : h->v ? h->v->height : 1080;
            q->rgba = av_malloc((size_t)r->w * r->h * 4);
            const uint32_t *pal = (const uint32_t *)r->data[1];
            for (int y = 0; y < r->h; y++) for (int x = 0; x < r->w; x++) {
                uint32_t v = pal[r->data[0][y * r->linesize[0] + x]], A = v >> 24;
                uint8_t *d = q->rgba + (y * r->w + x) * 4;
                d[0] = (v >> 16 & 255) * A / 255; d[1] = (v >> 8 & 255) * A / 255; d[2] = (v & 255) * A / 255; d[3] = A;
            }
            n++;
        }
    }
    if (!n && cap) { memset(o, 0, sizeof *o); o->id = p->stream_index; o->start = a; o->end = a; n = 1; } // «borrar lo anterior»
    avsubtitle_free(&s);
    return n;
}
void ff_mfree(void *p) { av_free(p); }

// cabecera de estilos de una pista de subtítulos
const char *ff_subhead(Ff *h, int i) { return i >= 0 && i < 64 && h->s[i] && h->s[i]->subtitle_header ? (const char *)h->s[i]->subtitle_header : ""; }

// datos para la ficha: 0 formato de punto, 1 primarios, 2 curva, 3 códec de video, 4 códec de sonido, 5 canales, 6 tipo de muestra, 7 y 8 bits por segundo
void ff_text(Ff *h, int k, char *o, int n) {
    AVCodecParameters *v = h->vi >= 0 ? h->fmt->streams[h->vi]->codecpar : NULL, *a = h->ai >= 0 ? h->fmt->streams[h->ai]->codecpar : NULL;
    const char *s = NULL;
    const AVCodecDescriptor *d;
    *o = 0;
    if (k < 4 ? !v : k < 7 ? !a : 0) return;
    if (k == 0) s = v->format >= 0 ? av_get_pix_fmt_name(v->format) : av_get_pix_fmt_name(h->v->sw_pix_fmt);
    if (k == 1) s = (v->color_primaries != AVCOL_PRI_UNSPECIFIED ? v->color_primaries : h->v->color_primaries) != AVCOL_PRI_UNSPECIFIED ? av_color_primaries_name(v->color_primaries != AVCOL_PRI_UNSPECIFIED ? v->color_primaries : h->v->color_primaries) : NULL;
    if (k == 2) s = (v->color_trc != AVCOL_TRC_UNSPECIFIED ? v->color_trc : h->v->color_trc) != AVCOL_TRC_UNSPECIFIED ? av_color_transfer_name(v->color_trc != AVCOL_TRC_UNSPECIFIED ? v->color_trc : h->v->color_trc) : NULL;
    if (k == 3 && (d = avcodec_descriptor_get(v->codec_id))) s = d->long_name ? d->long_name : d->name;
    if (k == 4 && (d = avcodec_descriptor_get(a->codec_id))) s = d->long_name ? d->long_name : d->name;
    if (k == 5) {
        AVChannelLayout l = a->ch_layout;
        if (l.order == AV_CHANNEL_ORDER_UNSPEC) av_channel_layout_default(&l, a->ch_layout.nb_channels);
        av_channel_layout_describe(&l, o, n);
    }
    if (k == 6 && h->a) s = av_get_sample_fmt_name(h->a->sample_fmt);
    if (k == 7 || k == 8) {
        int i = k == 7 ? h->vi : h->ai;
        int64_t b = i < 0 ? 0 : h->fmt->streams[i]->codecpar->bit_rate;
        AVDictionaryEntry *e = b || i < 0 ? NULL : av_dict_get(h->fmt->streams[i]->metadata, "BPS", NULL, 0);
        snprintf(o, n, "%lld", (long long)(e ? atoll(e->value) : b));
    }
    if (s) snprintf(o, n, "%s", s);
}

// ---------------------------------------------------------------- cuadros sueltos por la CPU

typedef struct {
    double dur, sar;
    int w, h, rot, trc, prim;
} FfPic;

// abre sólo la imagen, con lo justo para sacar un cuadro
Ff *ff_gopen(const char *path, int threads, int64_t budget) {
    Ff *h = av_mallocz(sizeof *h);
    if (!h) return NULL;
    AVDictionary *op = NULL;
    av_log_set_level(AV_LOG_QUIET);
    h->fmt = avformat_alloc_context();
    if (!h->fmt) goto bad;
    h->fmt->interrupt_callback = (AVIOInterruptCB){on_abort, h};
    h->until = av_gettime_relative() + budget;
    h->ai = -1;
    int e = f_open(h, path, 1 << 15, &op);
    if (e < 0) goto bad;
    int need = 1;
    if (strstr(h->fmt->iformat->name, "mp4") || strstr(h->fmt->iformat->name, "matroska"))
        for (unsigned i = 0; i < h->fmt->nb_streams; i++) {
            AVCodecParameters *p = h->fmt->streams[i]->codecpar;
            if (p->codec_type == AVMEDIA_TYPE_VIDEO && p->width && p->codec_id) need = 0;
        }
    if (need && avformat_find_stream_info(h->fmt, NULL) < 0) goto bad;
    const AVCodec *k = NULL;
    h->vi = av_find_best_stream(h->fmt, AVMEDIA_TYPE_VIDEO, -1, -1, &k, 0);
    if (h->vi < 0 || !k) goto bad;
    for (unsigned i = 0; i < h->fmt->nb_streams; i++) if ((int)i != h->vi) h->fmt->streams[i]->discard = AVDISCARD_ALL;
    h->v = avcodec_alloc_context3(k);
    if (!h->v || avcodec_parameters_to_context(h->v, h->fmt->streams[h->vi]->codecpar) < 0) goto bad;
    h->v->pkt_timebase = h->fmt->streams[h->vi]->time_base;
    h->v->thread_count = threads;
    h->v->thread_type = FF_THREAD_SLICE; // por cuadros habría que decodificar varios para ver uno
    h->v->flags2 |= AV_CODEC_FLAG2_FAST;
    h->v->skip_loop_filter = AVDISCARD_NONKEY;
    if (avcodec_open2(h->v, k, NULL) < 0) goto bad;
    h->vf = av_frame_alloc();
    if (!h->vf) goto bad;
    h->t0 = h->fmt->start_time == AV_NOPTS_VALUE ? 0 : h->fmt->start_time / (double)AV_TIME_BASE;
    return h;
bad:
    ff_close(h);
    return NULL;
}

// cuadro clave cercano a `at` (segundos, o fracción de la duración); queda en h->vf
int ff_gseek(Ff *h, double at, int frac, int64_t budget, FfPic *o) {
    AVStream *s = h->fmt->streams[h->vi];
    AVFrame *f = h->vf;
    h->until = av_gettime_relative() + budget;
    o->dur = h->fmt->duration > 0 ? h->fmt->duration / (double)AV_TIME_BASE : s->duration > 0 ? s->duration * av_q2d(s->time_base) : 0;
    if (frac) at *= o->dur;
    if (at > 0 || h->v->frame_num) {
        int64_t x = (int64_t)((at + h->t0) * AV_TIME_BASE);
        if (avformat_seek_file(h->fmt, -1, INT64_MIN, x, x, 0) < 0 && av_seek_frame(h->fmt, -1, x, AVSEEK_FLAG_BACKWARD) < 0 && at > 0) av_seek_frame(h->fmt, -1, (int64_t)(h->t0 * AV_TIME_BASE), AVSEEK_FLAG_BACKWARD);
        avcodec_flush_buffers(h->v);
    }
    av_frame_unref(f);
    AVPacket *p = av_packet_alloc();
    int ok = 0, end = 0;
    // sin índice puede caer a mitad de un grupo: se espera a un cuadro entero, pero no para siempre
    for (int n = 0; !ok && n < 600 && !on_abort(h);) {
        int e = avcodec_receive_frame(h->v, f);
        if (!e) { ok = !(f->flags & AV_FRAME_FLAG_CORRUPT) || ++n > 40; if (!ok) av_frame_unref(f); continue; }
        if (e != AVERROR(EAGAIN) || end) break;
        while ((e = av_read_frame(h->fmt, p)) >= 0 && p->stream_index != h->vi) av_packet_unref(p);
        end = e < 0;
        n++;
        avcodec_send_packet(h->v, end ? NULL : p);
        av_packet_unref(p);
    }
    av_packet_free(&p);
    if (!ok || f->width <= 0) return 0;
    AVRational sar = av_guess_sample_aspect_ratio(h->fmt, s, f);
    o->sar = sar.num > 0 && sar.den > 0 ? av_q2d(sar) : 1;
    o->w = f->width; o->h = f->height; o->trc = f->color_trc; o->prim = f->color_primaries;
    o->rot = 0;
    const AVPacketSideData *m = av_packet_side_data_get(s->codecpar->coded_side_data, s->codecpar->nb_coded_side_data, AV_PKT_DATA_DISPLAYMATRIX);
    if (m) { double a = -av_display_rotation_get((const int32_t *)m->data); o->rot = ((int)(a / 90 + (a < 0 ? -.5 : .5)) % 4 + 4) % 4; }
    return 1;
}

// el cuadro de ff_gseek, reducido a w x h en RGBA
int ff_gpic(Ff *h, uint8_t *out, int w, int ht) {
    AVFrame *f = h->vf;
    const AVPixFmtDescriptor *d = av_pix_fmt_desc_get(f->format);
    int rgb = d->flags & (AV_PIX_FMT_FLAG_RGB | AV_PIX_FMT_FLAG_PAL);
    h->sws = sws_getCachedContext(h->sws, f->width, f->height, f->format, w, ht, AV_PIX_FMT_RGBA, SWS_AREA, NULL, NULL, NULL);
    if (!h->sws) return 0;
    int cs = f->colorspace == AVCOL_SPC_UNSPECIFIED ? f->height < 720 ? SWS_CS_ITU601 : SWS_CS_ITU709 : f->colorspace;
    const int *k = sws_getCoefficients(cs);
    sws_setColorspaceDetails(h->sws, k, rgb || f->color_range == AVCOL_RANGE_JPEG, sws_getCoefficients(SWS_CS_DEFAULT), 1, 0, 1 << 16, 1 << 16);
    // swscale escribe por bloques y se pasa del final de la fila: a un cuadro con margen, y de ahí a `out`
    AVFrame *n = av_frame_alloc();
    if (!n) return 0;
    n->format = AV_PIX_FMT_RGBA; n->width = FFALIGN(w, 64) + 64; n->height = ht + 2;
    int ok = av_frame_get_buffer(n, 64) >= 0 && sws_scale(h->sws, (const uint8_t *const *)f->data, f->linesize, 0, f->height, n->data, n->linesize) == ht;
    for (int y = 0; ok && y < ht; y++) memcpy(out + (size_t)y * w * 4, n->data[0] + (ptrdiff_t)y * n->linesize[0], w * 4);
    av_frame_free(&n);
    return ok;
}
