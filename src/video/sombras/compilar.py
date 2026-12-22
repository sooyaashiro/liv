# Compila los sombreadores con el compilador que trae Windows. Uso: python sombras/compilar.py
import ctypes as C, os
d = os.path.dirname(os.path.abspath(__file__)); k = C.WinDLL('d3dcompiler_47'); s = open(d + '/video.hlsl', 'rb').read()
def m(p, i, r): return C.WINFUNCTYPE(r, C.c_void_p)(C.cast(C.cast(p, C.POINTER(C.c_void_p))[0], C.POINTER(C.c_void_p))[i])(p)
for f, t in (('vs', 'vs_5_0'), ('ps', 'ps_5_0'), ('nitidez', 'ps_5_0')):
    o, e = C.c_void_p(), C.c_void_p()
    r = k.D3DCompile(s, C.c_size_t(len(s)), b'video.hlsl', None, None, f.encode(), t.encode(), 1 << 15, 0, C.byref(o), C.byref(e))
    if r: raise SystemExit(C.string_at(m(e, 3, C.c_void_p)).decode())
    open(f'{d}/{f}.cso', 'wb').write(C.string_at(m(o, 3, C.c_void_p), m(o, 4, C.c_size_t)))
    print(f, os.path.getsize(f'{d}/{f}.cso'))
