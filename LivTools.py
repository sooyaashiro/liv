"""Herramientas locales de Liv. Los medios se leen desde la selección de la galería."""
import os,sys,io,json,hashlib,subprocess,threading,queue,math,tempfile
from pathlib import Path
from collections import defaultdict
import tkinter as tk
from tkinter import ttk,messagebox,filedialog,simpledialog
from PIL import Image, ImageOps, ImageTk

def atomic(file,content):
    tmp=file.with_suffix(f'.{os.getpid()}.tmp')
    tmp.write_text(json.dumps(content,ensure_ascii=False),encoding='utf8')
    os.replace(tmp,file)

def photo(path):
    with Image.open(path) as im:
        return ImageOps.exif_transpose(im).convert('RGBA')

def digest(p):
    with open(p,'rb') as f:
        return hashlib.file_digest(f,'sha256').digest()

def visual(p):
    with Image.open(p) as img:
        img.draft('RGB',(96,96))
        pix=list(ImageOps.exif_transpose(img).convert('L').resize((9,8)).tobytes())
    return sum((pix[i]>pix[i+1])<<i for i in range(72) if i%9<8)

def groups(paths,similar=False):
    sizes=defaultdict(list)
    result=[]; failed=0
    for path in paths:
        try:sizes[0 if similar else path.stat().st_size].append(path)
        except OSError:failed+=1
    buckets=defaultdict(list)
    for group in sizes.values():
        if len(group)<2:continue
        by=defaultdict(list)
        for p in group:
            try:
                if similar:
                    h=visual(p)
                    candidates=set()
                    for i in range(6):candidates.update(buckets[i,(h>>(i*11))&2047])
                    match=next((v for v in candidates if (v^h).bit_count()<=5),h)
                    if match==h and h not in by:
                        for i in range(6):buckets[i,(h>>(i*11))&2047].append(h)
                    by[match].append(p)
                else:by[digest(p)].append(p)
            except Exception:failed+=1
        result.extend(g for g in by.values() if len(g)>1)
    return result,failed

def plan(paths,prefix):
    if not prefix.strip() or len(prefix)>140 or any(c in '<>:"/\\|?*' or ord(c)<32 for c in prefix):
        raise ValueError('Escribe un prefijo válido, sin separadores.')
    ops=[(p,p.with_name(f'{prefix} {n:04d}{p.suffix}')) for n,p in enumerate(paths,1)]
    return [(p,q) for p,q in ops if p!=q]

def marker_file(data,path):
    return data/('marca-'+hashlib.sha256(os.fsencode(path)).hexdigest()+'.json')

def stamp(p):
    st=p.stat()
    return [st.st_dev,st.st_ino,st.st_size,st.st_mtime_ns]

def rename(ops,journal,undo=False):
    if not ops:return []
    if len({q for _,q in ops})!=len(ops):raise ValueError('Hay dos destinos iguales.')
    if not undo and journal.exists():raise ValueError('Deshaz o archiva el lote anterior antes de continuar.')
    for p,q in ops:
        if not p.is_file() or p.is_symlink() or p.parent!=q.parent or os.path.lexists(q):
            raise ValueError(f'Archivo no disponible o destino ocupado\n{p}\n{q}')
    if undo:
        history=json.loads(journal.read_text(encoding='utf8'))
        if len(ops)!=len(history) or any((p,q)!=(Path(dst),Path(src)) or stamp(p)!=s for (p,q),(src,dst,s) in zip(ops,history)):raise ValueError('El contenido ha cambiado.')
    else:
        atomic(journal,[[str(p),str(q),stamp(p)] for p,q in ops])
    done=[]
    try:
        for p,q in ops:
            os.rename(p,q) # en Windows falla si el destino ya existe
            done.append((str(p),str(q)))
    except OSError:
        for p,q in reversed(done):os.rename(q,p)
        if not undo:journal.unlink()
        raise
    for p,q in ops:
        original=marker_file(journal.parent,p)
        target=marker_file(journal.parent,q)
        if original.exists() and not target.exists():
            try:original.rename(target)
            except OSError:pass
    if undo:journal.unlink()
    return done

def encode(path,fmt,width,quality,strip):
    im=photo(path)
    if width>0:im.thumbnail((width,width),Image.Resampling.LANCZOS)
    opts={}
    if not strip and im.info.get('exif'):opts['exif']=im.info['exif']
    if fmt=='JPEG':
        base=Image.new('RGB',im.size,'white')
        base.paste(im,mask=im.getchannel('A'));im=base
    im.info.clear()
    b=io.BytesIO()
    im.save(b,format=fmt,quality=quality,**opts)
    return b.getvalue(),im.size

def trim(path,start,end,dest):
    if not (math.isfinite(start) and math.isfinite(end) and 0<=start<end):
        raise ValueError('Revisa los segundos de inicio y fin.')
    if dest.suffix.lower()!='.mp4':raise ValueError('El destino debe ser MP4.')
    if os.path.lexists(dest):raise FileExistsError(dest)
    root=Path(sys.executable).resolve().parent.parent if getattr(sys,'frozen',False) else Path(__file__).resolve().parent
    ff=root/'ffmpeg.exe'
    if not ff.is_file():raise RuntimeError('Falta el motor de exportación. Instala el paquete completo de Liv.')
    # El archivo de salida sólo se publica si el proceso terminó correctamente.
    with tempfile.TemporaryDirectory(dir=dest.parent,prefix='.liv-') as temp:
        part=Path(temp)/'tramo.mp4'
        cmd=[str(ff),'-nostdin','-loglevel','error','-n','-ss',str(start),'-protocol_whitelist','file',
             '-i',str(path.resolve()),'-t',str(end-start),'-map','0:v:0','-map','0:a:0?',
             '-vf','pad=ceil(iw/2)*2:ceil(ih/2)*2','-c:v','libx264','-pix_fmt','yuv420p',
             '-crf','18','-c:a','aac','-map_metadata','-1','-movflags','+faststart',str(part)]
        env=os.environ.copy()
        for key in ('FFREPORT','AV_LOG_FORCE_COLOR','FFMPEG_DATADIR'):env.pop(key,None)
        env['PATH']=str(root)+os.pathsep+str(Path(os.environ['SystemRoot'])/'System32')
        r=subprocess.run(cmd,capture_output=True,cwd=root,env=env,creationflags=subprocess.CREATE_NO_WINDOW)
        if r.returncode or not part.is_file() or not part.stat().st_size:
            raise RuntimeError(r.stderr.decode('utf8','replace')[-480:] or 'No se generó el tramo')
        os.rename(part,dest)

def run(req):
    paths=list(dict.fromkeys(map(Path,req['paths'])))
    root=tk.Tk()
    root.title('Liv   ·   Herramientas')
    root.geometry('920x610');root.minsize(650,430)
    style=ttk.Style();style.theme_use('clam')
    bg='#181722';fg='#f4f1ff';accent='#c1a8ff';panel='#272535'
    root.configure(bg=bg)
    style.configure('.',background=bg,foreground=fg,font=('Segoe UI',10),borderwidth=0)
    style.configure('TButton',background='#413853',padding=(11,7))
    style.map('TButton',background=[('active','#645281')])
    style.configure('TEntry',fieldbackground=panel,foreground=fg,insertcolor=fg,padding=6)
    style.configure('TNotebook.Tab',padding=(13,8),background=panel)
    style.map('TNotebook.Tab',background=[('selected','#5b467e')])
    style.configure('TCheckbutton',background=bg);style.map('TCheckbutton',background=[('active',panel)])
    result={'renames':[],'path':str(paths[0])}
    data=Path(req['data']);journal=data/'ultimo-lote.json'
    def error(*exc):messagebox.showerror('Liv',str(exc[1]),parent=root)
    root.report_callback_exception=error
    def row(p):
        f=ttk.Frame(p);f.pack(fill='x',pady=5);return f
    def btn(p,t,cb):
        b=ttk.Button(p,text=t,command=cb);b.pack(side='left',padx=4);return b
    def label(p,t):ttk.Label(p,text=t,wraplength=820).pack(side='left',padx=5)
    def entry(p,t,w):
        v=tk.StringVar(value=t);ttk.Entry(p,textvariable=v,width=w).pack(side='left',padx=4);return v
    def listing(p):
        b=tk.Listbox(p,bg=panel,fg=fg,selectbackground='#655084',font=('Segoe UI',10),borderwidth=0,highlightthickness=0,selectmode='extended',exportselection=False)
        sb=ttk.Scrollbar(p,command=b.yview);b.config(yscrollcommand=sb.set)
        sb.pack(side='right',fill='y');b.pack(fill='both',expand=True);return b
    def tab(title):
        f=ttk.Frame(book,padding=10);book.add(f,text=title);return f
    def finish(**kw):
        result.update(kw);root.destroy()
    state=tk.StringVar(value='Los originales se conservan al exportar.')
    tasks=queue.Queue()
    busy=False
    def background(work,show):
        nonlocal busy
        if busy:return
        busy=True;state.set('Procesando…')
        def thread():
            try:tasks.put((True,work()))
            except Exception as exc:tasks.put((False,exc))
        def poll():
            nonlocal busy
            if tasks.empty():root.after(100,poll);return
            busy=False;ok,obj=tasks.get();state.set('Listo' if ok else str(obj))
            if ok:show(obj)
            else:messagebox.showerror('Liv',str(obj))
        threading.Thread(target=thread,daemon=True).start();poll()
    root.protocol('WM_DELETE_WINDOW',lambda:finish() if not busy else state.set('Espera a que termine el proceso.'))
    ttk.Label(root,text=f'  Liv    /    {len(paths)} archivo(s)     ·     {paths[0].name[:60]}',font=('Segoe UI Semibold',14),foreground=accent).pack(anchor='w',pady=14)
    ttk.Label(root,textvariable=state,foreground=accent,wraplength=840).pack(side='bottom',pady=9)
    book=ttk.Notebook(root);book.pack(fill='both',expand=True,padx=12)
    def compare(pair):
        if len(pair)!=2:raise ValueError('Selecciona dos fotos.')
        ims=[photo(p) for p in pair]
        win=tk.Toplevel(root);win.geometry('1024x630');win.title('Comparar · rueda para acercar, arrastra para desplazar, doble clic para ajustar')
        cv=tk.Canvas(win,bg='#111019',highlightthickness=0);cv.pack(fill='both',expand=True)
        zoom=1.;x=y=.5
        def draw(event=None):
            w,h=cv.winfo_width()//2,cv.winfo_height()-44
            if min(w,h)<5:return
            cv.delete('all');cv.photos=[]
            for n,im in enumerate(ims):
                scale=min(w/im.width,h/im.height)*zoom
                l=x*im.width-w/scale/2;t=y*im.height-h/scale/2
                thumb=im.transform((w,h),Image.Transform.EXTENT,(l,t,l+w/scale,t+h/scale),Image.Resampling.BILINEAR)
                cv.photos.append(ImageTk.PhotoImage(thumb))
                cv.create_image(n*w,42,anchor='nw',image=cv.photos[-1])
                cv.create_text(n*w+15,20,anchor='w',fill=accent,text=f'{im.width} × {im.height}    {pair[n].name[:40]}')
        def change(e):
            nonlocal zoom,x,y
            zoom=max(1.,min(16.,zoom*(1.25 if e.delta>0 else .8)))
            if zoom==1:x=y=.5
            draw()
        def move(e):
            nonlocal x,y
            x=max(0,min(1,x+(cv.last[0]-e.x)*2/max(1,cv.winfo_width())/zoom))
            y=max(0,min(1,y+(cv.last[1]-e.y)/max(1,cv.winfo_height())/zoom))
            cv.last=(e.x,e.y);draw()
        def reset(e):
            nonlocal x,y,zoom
            x=y=.5;zoom=1.;draw()
        cv.bind('<Configure>',draw);cv.bind('<MouseWheel>',change);cv.bind('<ButtonPress-1>',lambda e:setattr(cv,'last',(e.x,e.y)))
        cv.bind('<B1-Motion>',move);cv.bind('<Double-1>',reset);win.bind('<Escape>',lambda e:win.destroy())
    if req['video']:
        v=tab('Vídeo')
        now,dur,a,b=req['times']
        marks_file=marker_file(data,paths[0])
        marks=json.loads(marks_file.read_text(encoding='utf8')) if marks_file.exists() and not req['private'] else []
        f=row(v);label(f,f'Posición   {now or 0:.2f} s');name=entry(f,'',22)
        def update():
            ml.delete(0,'end')
            for t,s in marks:ml.insert('end',f'  {t:.2f} s     {s}')
            if not req['private']:atomic(marks_file,marks)
        def add():
            marks.append([now or 0,name.get().strip() or 'Marcador']);marks.sort();update()
        def drop():
            if ml.curselection():marks.pop(ml.curselection()[0]);update()
        def seek():
            if ml.curselection():finish(seek=marks[ml.curselection()[0]][0])
        btn(f,'Añadir marcador',add);btn(f,'Ir',seek);btn(f,'Quitar',drop)
        f=row(v);label(f,'Tramo en segundos    A');va=entry(f,str(round(a or 0,3)),9);label(f,'B');vb=entry(f,str(round(b or dur or 0,3)),9)
        def cut():
            start,end=float(va.get()),float(vb.get())
            if dur and end>dur+.01:raise ValueError('B supera la duración.')
            to=filedialog.asksaveasfilename(defaultextension='.mp4',initialfile=paths[0].stem+' - tramo.mp4',filetypes=[('MP4','*.mp4')])
            if to:background(lambda:trim(paths[0],start,end,Path(to)),lambda _:state.set('Tramo exportado en '+to))
        btn(f,'Exportar MP4',cut)
        label(row(v),'Doble clic en un marcador para reanudar.'+(' Los marcadores privados se descartan al cerrar.' if req['private'] else ''))
        ml=listing(v)
        for t,s in marks:ml.insert('end',f'  {t:.2f} s     {s}')
        ml.bind('<Double-1>',lambda e:seek())
    d=tab('Duplicados y comparación')
    line=row(d);shown=list(paths)
    def scan(sim):
        def show(out):
            gs,failed=out;shown.clear();lb.delete(0,'end')
            size=0
            for n,g in enumerate(gs,1):
                size+=sum(p.stat().st_size for p in g[1:])
                for p in g:
                    lb.insert('end',f'  {n:03d}     {p}');shown.append(p)
            state.set(f'{len(gs)} grupos   ·   {failed} omitidos   ·   '+('Similitud estimada, revisa cada foto' if sim else f'{size/1048576:.2f} MiB en copias adicionales'))
        background(lambda:groups(paths,sim),show)
    def chosen():return [shown[i] for i in lb.curselection()]
    btn(line,'Exactos',lambda:scan(False));btn(line,'Fotos similares',lambda:scan(True))
    btn(line,'Comparar dos',lambda:compare(chosen() or shown[:2]))
    btn(line,'Ver en carpeta',lambda:subprocess.Popen(['explorer.exe','/select,',str(chosen()[0])]) if chosen() else None)
    btn(line,'Ver todos',lambda:populate())
    label(row(d),'Selecciona dos fotos con Ctrl. La detección no borra archivos. Los grupos de similitud son orientativos.')
    lb=listing(d)
    def populate():
        shown[:]=paths;lb.delete(0,'end')
        for n in range(0,len(paths),1000):lb.insert('end',*('   '+str(p) for p in paths[n:n+1000]))
    populate()
    ex=tab('Exportar foto')
    label(row(ex),'Exporta la primera foto de la selección. Para exportar cambios del editor, abre primero la copia editada.')
    line=row(ex);fmt=tk.StringVar(value='JPEG')
    ttk.Combobox(line,textvariable=fmt,values=['JPEG','PNG','WEBP'],state='readonly',width=8).pack(side='left')
    label(line,'Lado máximo (0 = original)');width=entry(line,'0',7);label(line,'Calidad');quality=entry(line,'92',5)
    strip=tk.BooleanVar(value=True)
    ttk.Checkbutton(ex,text='Quitar metadatos EXIF, incluida la ubicación GPS',variable=strip).pack(anchor='w',pady=8)
    preview=ttk.Label(ex)
    def export(save):
        f=fmt.get();w=int(width.get());q=int(quality.get());clear=strip.get()
        if w<0 or not 1<=q<=100:raise ValueError('Revisa tamaño y calidad.')
        def ready(res):
            buf,size=res
            im=Image.open(io.BytesIO(buf));im.thumbnail((520,240))
            preview.image=ImageTk.PhotoImage(im);preview.configure(image=preview.image)
            state.set(f'{size[0]} × {size[1]}   ·   {len(buf)/1024:.1f} KiB')
            if save:
                ext={'JPEG':'.jpg','WEBP':'.webp','PNG':'.png'}[f]
                out=filedialog.asksaveasfilename(defaultextension=ext,initialfile=paths[0].stem+' - exportada'+ext,filetypes=[(f,'*'+ext)])
                if out:
                    with open(out,'xb') as dest:dest.write(buf)
                    state.set('Copia guardada en '+out)
        background(lambda:encode(paths[0],f,w,q,clear),ready)
    line=row(ex);btn(line,'Vista previa y tamaño',lambda:export(False));btn(line,'Guardar copia…',lambda:export(True))
    preview.pack(pady=8)
    if not req['viewing']:
        q=tab('Cola')
        todo=list(paths)
        def redraw():
            ql.delete(0,'end')
            for n in range(0,len(todo),1000):ql.insert('end',*('  '+p.name for p in todo[n:n+1000]))
        def shift(n):
            if not ql.curselection():return
            i=ql.curselection()[0]
            if n==0:todo.pop(i)
            elif 0<=i+n<len(todo):todo[i],todo[i+n]=todo[i+n],todo[i]
            else:return
            redraw()
            if todo:ql.selection_set(min(i+n,len(todo)-1))
        line=row(q);btn(line,'Subir',lambda:shift(-1));btn(line,'Bajar',lambda:shift(1));btn(line,'Quitar',lambda:shift(0))
        btn(line,'Abrir cola en Liv',lambda:finish(queue=list(map(str,todo))) if todo and not busy else None)
        ql=listing(q);redraw()
        if not req['private']:
            r=tab('Renombrar')
            line=row(r);label(line,'Prefijo');prefix=entry(line,'Foto',18)
            preview_ops=[]
            def show_ops():
                ops=plan(paths,prefix.get())
                preview_ops[:]=ops
                rl.delete(0,'end')
                for p,t in ops:rl.insert('end',f'   {p.name}     →     {t.name}   '+('  (ocupado)' if t.exists() else ''))
            def apply(undo):
                if busy:return
                if undo:
                    history=json.loads(journal.read_text(encoding='utf8'))
                    ops=[(Path(q),Path(p)) for p,q,_ in history]
                else:
                    ops=plan(paths,prefix.get())
                    if ops!=preview_ops:show_ops();return
                if not ops:return
                title='Deshacer último lote' if undo else 'Renombrar archivos'
                if messagebox.askyesno(title,f'{len(ops)} cambios en disco.\nEjemplo\n{ops[0][0]}\n→ {ops[0][1]}\n¿Continuar?'):
                    result['renames']=rename(ops,journal,undo);finish()
            btn(line,'Vista previa',show_ops);btn(line,'Aplicar lote',lambda:apply(False))
            if journal.exists():
                btn(line,'Deshacer último lote',lambda:apply(True))
                def archive():
                    if messagebox.askyesno('Archivar','El lote se conserva en el registro, pero ya no se podrá deshacer desde Liv. ¿Continuar?'):
                        import time
                        journal.rename(data/f'lote-{time.time_ns()}.json');finish()
                btn(line,'Archivar lote',archive)
            label(row(r),'Los nombres se numeran en orden de selección de la galería. Nunca se sobrescribe un destino.')
            rl=listing(r)
    if __name__!='__main__' and hasattr(run,'test'):
        root.after(400,lambda:run.test(root,book,finish))
    root.mainloop()
    return result

if __name__=='__main__':
    sys.stdin.reconfigure(encoding='utf8')
    sys.stdout.reconfigure(encoding='utf8')
    print(json.dumps(run(json.load(sys.stdin)),ensure_ascii=False))
