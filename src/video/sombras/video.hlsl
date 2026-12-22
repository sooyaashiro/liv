// YUV -> pantalla: escalado, desentrelazado, bandas, HDR y ajustes de color.
Texture2D<float> Y : register(t0);
Texture2D<float2> C : register(t1);
SamplerState S : register(s0);
cbuffer K : register(b0) {
    float4 rect;       // centro y medio tamaño, en coordenadas de pantalla
    float4 tex;        // zona útil de la textura (u,v) y tamaño de un punto
    float4 m0, m1, m2; // YUV -> RGB, con el desplazamiento en w
    float4 mode;       // x: curva (0 SDR, 1 PQ, 2 HLG), y: primarios 2020, z: giro/90, w: calidad
    float4 adj;        // brillo, contraste, saturación, gamma
    float4 fld;        // x: campo (0 entero, 1 superior, 2 inferior), y: espejo, z y w: puntos de brillo por punto de color
    float4 ext;        // x, y: puntos del video por punto de pantalla; z: bandas; w: compresión de luces
    float4 hue;        // giro del tono, luz máxima (1 = blanco normal), alcance del núcleo redondo
    float4 lut[16];    // núcleo redondo (jinc) muestreado de 0 a su alcance
};
struct V { float4 p : SV_Position; float2 uv : T0; };
V vs(uint i : SV_VertexID) {
    float2 c = float2(i & 1, i >> 1);
    V o;
    o.p = float4(rect.xy + (c * 2 - 1) * rect.zw * float2(1, -1), 0, 1);
    int r = (int)mode.z;
    if (fld.y > 0) c.x = 1 - c.x;
    o.uv = r == 1 ? float2(c.y, 1 - c.x) : r == 2 ? 1 - c : r == 3 ? float2(1 - c.y, c.x) : c;
    return o;
}
float3 lum(float2 p, float2 lo, float2 hi) { return float3(Y.SampleLevel(S, clamp(p, lo, hi), 0), 0, 0); }
float3 chr(float2 p, float2 lo, float2 hi) { return float3(C.SampleLevel(S, clamp(p, lo, hi), 0), 0); }
// Catmull-Rom con 9 lecturas: nítido al ampliar
#define CUBIC(name, get) float3 name(float2 uv, float2 px, float2 lo, float2 hi) { \
    float2 p = uv / px, b = floor(p - .5) + .5, f = p - b; \
    float2 w0 = f * (-.5 + f * (1 - .5 * f)), w1 = 1 + f * f * (-2.5 + 1.5 * f); \
    float2 w2 = f * (.5 + f * (2 - 1.5 * f)), w3 = f * f * (-.5 + .5 * f), w = w1 + w2; \
    float2 a = (b - 1) * px, m = (b + w2 / w) * px, z = (b + 2) * px; \
    return (get(float2(a.x, a.y), lo, hi) * w0.x + get(float2(m.x, a.y), lo, hi) * w.x + get(float2(z.x, a.y), lo, hi) * w3.x) * w0.y \
         + (get(float2(a.x, m.y), lo, hi) * w0.x + get(float2(m.x, m.y), lo, hi) * w.x + get(float2(z.x, m.y), lo, hi) * w3.x) * w.y \
         + (get(float2(a.x, z.y), lo, hi) * w0.x + get(float2(m.x, z.y), lo, hi) * w.x + get(float2(z.x, z.y), lo, hi) * w3.x) * w3.y; }
// Al reducir se promedia todo lo que cae en cada punto (Hermite): sin dientes ni parpadeo
#define AREA(name, get) float3 name(float2 uv, float2 px, float2 r, float2 lo, float2 hi) { \
    int2 n = clamp((int2)ceil(2 * r), 1, 10); float3 a = 0; float t = 0; \
    [loop] for (int y = 0; y < n.y; y++) [loop] for (int x = 0; x < n.x; x++) { \
        float2 q = (float2(x, y) + .5) / n * 2 - 1, k = 1 - q * q * (3 - 2 * abs(q)); float w = k.x * k.y; \
        a += get(uv + q * r * px, lo, hi) * w; t += w; } \
    return a / t; }
CUBIC(cubicY, lum) CUBIC(cubicC, chr) AREA(areaY, lum) AREA(areaC, chr)
// Lanczos circular con freno a los halos
float round_(float2 uv, float2 px, float2 lo, float2 hi) {
    float2 p = uv / px, b = floor(p - .5) + .5;
    int n = (int)ceil(hue.w);
    float a = 0, t = 0, mn = 1, mx = 0;
    [loop] for (int y = 1 - n; y <= n; y++) [loop] for (int x = 1 - n; x <= n; x++) {
        float2 q = b + float2(x, y); float d = length(q - p) / hue.w * 63;
        if (d >= 63) continue;
        int i = (int)d;
        float w = lerp(lut[i / 4][i % 4], lut[(i + 1) / 4][(i + 1) % 4], d - i), v = Y.SampleLevel(S, clamp(q * px, lo, hi), 0);
        a += v * w; t += w;
        if (x >= 0 && x <= 1 && y >= 0 && y <= 1) { mn = min(mn, v); mx = max(mx, v); }
    }
    a /= t;
    return lerp(a, clamp(a, mn, mx), .8);
}
float rnd(float2 p) { return frac(52.9829189 * frac(dot(p, float2(.06711056, .00583715)))); }
// suaviza escalones en zonas casi lisas
float3 flat_(float3 v, float3 a, float3 c) {
    float3 d = a - c;
    return v + d * saturate(1.6 - abs(d) / .0034);
}
float3 toPq(float3 l) { float3 p = pow(max(l, 0) * .0203, .1593017578125); return pow((.8359375 + 18.8515625 * p) / (1 + 18.6875 * p), 78.84375); }
float3 pq(float3 e) {
    float3 p = pow(saturate(e), 1 / 78.84375);
    return 10000 * pow(max(p - .8359375, 0) / (18.8515625 - 18.6875 * p), 1 / .1593017578125);
}
float3 hlg(float3 e) {
    float3 l = e <= .5 ? e * e / 3 : (exp((e - .55991073) / .17883277) + .28466892) / 12;
    return 1000 * l * pow(max(dot(l, float3(.2627, .678, .0593)), 1e-6), .2);
}
float hable(float x) { return (x * (.15 * x + .05) + .004) / (x * (.15 * x + .5) + .06) - .02 / .3; }
// luz máxima P -> 1
float tone(float x) {
    float P = max(hue.z, 1.001);
    if (ext.w < .5) return x <= .6 ? x : .6 + .4 * (1 - exp(-(x - .6) / .4));
    x = min(x, P);
    if (ext.w < 2.5) { // BT.2390 y una variante con el codo más bajo
        float t = toPq(P.xxx).x, e = toPq(x.xxx).x / t, m = toPq(1.0.xxx).x / t, k = ext.w < 1.5 ? 1.5 * m - .5 : .72 * m;
        if (e > k) {
            float q = (e - k) / (1 - k), q2 = q * q, q3 = q2 * q;
            e = (2 * q3 - 3 * q2 + 1) * k + (q3 - 2 * q2 + q) * (1 - k) + (3 * q2 - 2 * q3) * m;
        }
        return pq((e * t).xxx).x / 203;
    }
    if (ext.w < 3.5) {
        float j = .3, a = -j * j * (P - 1) / (j * j - 2 * j + P), b = (j * j - 2 * j * P + P) / max(P - 1, 1e-6);
        return x <= j ? x : (b * b + 2 * b * j + j * j) / (b - a) * (x + a) / (x + b);
    }
    return hable(x * 2) / hable(P * 2);
}
// una sola de las dos mitades de un cuadro entrelazado, con las líneas que faltan interpoladas
void lines(float v, float h, out float a, out float b, out float f) {
    float k = (v / h - .5 - (fld.x - 1)) / 2, n = floor(k);
    f = k - n; a = (2 * n + fld.x - .5) * h; b = a + 2 * h;
}
float4 ps(V i) : SV_Target {
    float2 px = tex.zw, uv = i.uv * tex.xy, lo = px * .5, hi = tex.xy - lo, cp = px * fld.zw, clo = cp * .5, chi = tex.xy - clo;
    // el color va alineado a la izquierda de cada pareja de puntos
    float2 cu = uv + float2((fld.z - 1) * .5 * px.x, 0), r = ext.xy, rc = r / fld.zw, c;
    float y, a, b, f;
    int q = (int)mode.w;
    if (fld.x > 0) {
        lines(uv.y, px.y, a, b, f);
        y = lerp(lum(float2(uv.x, a), lo, hi).x, lum(float2(uv.x, b), lo, hi).x, f);
        lines(cu.y, cp.y, a, b, f);
        c = lerp(chr(float2(cu.x, a), clo, chi), chr(float2(cu.x, b), clo, chi), f).xy;
    } else {
        bool down = q > 0 && max(r.x, r.y) > 1.02, downC = q > 0 && max(rc.x, rc.y) > 1.02;
        bool same = max(abs(r.x - 1), abs(r.y - 1)) < .004;
        y = down ? areaY(uv, px, max(r, 1), lo, hi).x : q == 0 || same ? lum(uv, lo, hi).x : q == 1 ? cubicY(uv, px, lo, hi).x : round_(uv, px, lo, hi);
        c = (downC ? areaC(cu, cp, max(rc, 1), clo, chi) : q < 2 || (same && fld.z < 1.5) ? chr(cu, clo, chi) : cubicC(cu, cp, clo, chi)).xy;
        if (ext.z > 0) {
            float2 s, n = i.p.xy;
            sincos(rnd(n) * 6.2831853, s.x, s.y);
            s *= (3 + 13 * rnd(n.yx + 17)) * px;
            float2 t = float2(-s.y, s.x);
            y = flat_(y, (lum(uv + s, lo, hi).x + lum(uv - s, lo, hi).x + lum(uv + t, lo, hi).x + lum(uv - t, lo, hi).x) / 4, lum(uv, lo, hi).x).x;
            s *= fld.zw; t *= fld.zw;
            c = flat_(float3(c, 0), (chr(cu + s, clo, chi) + chr(cu - s, clo, chi) + chr(cu + t, clo, chi) + chr(cu - t, clo, chi)) / 4, chr(cu, clo, chi)).xy;
        }
    }
    float4 v = float4(y, c, 1);
    float3 o = float3(dot(m0, v), dot(m1, v), dot(m2, v));
    if (mode.x > 0) {
        float3 l = (mode.x < 1.5 ? pq(o) : hlg(o)) / 203;
        // se comprime el canal mayor y los demás lo siguen, para no virar el tono
        float x = max(max(l.r, l.g), max(l.b, 1e-5));
        l *= tone(x) / x;
        if (mode.y > 0) {
            l = float3(dot(l, float3(1.6605, -.5876, -.0728)), dot(l, float3(-.1246, 1.1329, -.0083)), dot(l, float3(-.0182, -.1006, 1.1187)));
            // lo que la pantalla no alcanza se acerca al gris de su mismo brillo: se conserva el matiz y el detalle
            float u = saturate(dot(l, float3(.2126, .7152, .0722)));
            float3 d = l - u, k = d < 0 ? u / max(-d, 1e-6) : (1 - u) / max(d, 1e-6);
            l = u + d * saturate(min(k.r, min(k.g, k.b)));
        }
        o = pow(saturate(l), 1 / 2.2);
    }
    o = (o - .5) * adj.y + .5 + adj.x;
    float g = dot(o, float3(.2126, .7152, .0722));
    o = lerp(g, o, adj.z);
    if (hue.y != 0) {
        float u = (o.b - g) / 1.8556, w = (o.r - g) / 1.5748, u2 = u * hue.x - w * hue.y, w2 = u * hue.y + w * hue.x;
        o = float3(g + 1.5748 * w2, g - .1873 * u2 - .4681 * w2, g + 1.8556 * u2);
    }
    if (adj.w != 1) o = pow(saturate(o), adj.w);
    return float4(o + (rnd(i.p.xy) - .5) / 255, 1);
}

// Segunda pasada: nitidez adaptada al contraste de cada zona, sin halos.
Texture2D<float4> T : register(t2);
float4 nitidez(V i) : SV_Target {
    int3 p = int3(i.p.xy, 0);
    int2 m; T.GetDimensions(m.x, m.y); m -= 1;
    float3 c = T.Load(p).rgb, n = T.Load(int3(p.x, max(p.y - 1, 0), 0)).rgb, s = T.Load(int3(p.x, min(p.y + 1, m.y), 0)).rgb;
    float3 e = T.Load(int3(min(p.x + 1, m.x), p.y, 0)).rgb, w = T.Load(int3(max(p.x - 1, 0), p.y, 0)).rgb;
    float3 lo = min(c, min(min(n, s), min(e, w))), hi = max(c, max(max(n, s), max(e, w)));
    float3 k = -sqrt(saturate(min(lo, 1 - hi) / max(hi, 1e-4))) * adj.x;
    return float4(saturate((c + (n + s + e + w) * k) / (1 + 4 * k)), 1);
}
