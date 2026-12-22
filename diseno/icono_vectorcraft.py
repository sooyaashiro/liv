"""Dibuja el icono de Liv en VectorCraft (por su línea de órdenes) y exporta el documento editable y los PNG.
uso: python icono_vectorcraft.py CARPETA_SALIDA"""
import json, math, subprocess, sys, os
VC = r'C:\Program Files\ArtCraft\VectorCraft\vectorcraft-cli.exe'
OUT = sys.argv[1]
N = 1024

def tile(m, n=5.0, k=72):
    """Baldosa de esquinas continuas (superelipse) hecha de curvas suaves."""
    c, r = N / 2, N / 2 - m
    f = lambda a: (c + r * math.copysign(abs(math.cos(a)) ** (2 / n), math.cos(a)), c + r * math.copysign(abs(math.sin(a)) ** (2 / n), math.sin(a)))
    P = [f(2 * math.pi * (i + .5) / k) for i in range(k)]
    d = f'M{P[0][0]:.2f} {P[0][1]:.2f}'
    for i in range(k):   # Catmull-Rom a Bézier
        a, b, e, g = P[i - 1], P[i], P[(i + 1) % k], P[(i + 2) % k]
        d += f' C{b[0]+(e[0]-a[0])/6:.2f} {b[1]+(e[1]-a[1])/6:.2f} {e[0]-(g[0]-b[0])/6:.2f} {e[1]-(g[1]-b[1])/6:.2f} {e[0]:.2f} {e[1]:.2f}'
    return d + 'Z'

class Petal:
    """Pétalo de cuatro curvas: base, vientre y punta. `curl` dobla la punta."""
    def __init__(s, base, L, w, g, curl=0.0):
        q, c = math.sin(math.radians(g)), math.cos(math.radians(g))
        def at(x, y):
            x = x * w + curl * L * (y ** 2)
            return base[0] + x * c + y * L * q, base[1] + x * q - y * L * c
        s.at = at
        z = lambda *p: ' '.join(f'{v:.2f}' for a in p for v in at(*a))
        s.d = f'M{z((0,0))} C{z((.62,.06),(1,.30),(1,.50))} C{z((1,.70),(.42,.90),(0,1))} C{z((-.42,.90),(-1,.70),(-1,.50))} C{z((-1,.30),(-.62,.06),(0,0))}Z'
        s.half = f'M{z((0,0))} C{z((.62,.06),(1,.30),(1,.50))} C{z((1,.70),(.42,.90),(0,1))} C{z((.10,.70),(.10,.30),(0,0))}Z'
        s.base, s.tip = at(0, 0), at(0, 1)

class Doc:
    def __init__(s): s.steps = [dict(command='file.new', params=dict(name='Liv', width=N, height=N, units='Pixels', colorMode='rgb', rasterEffectsPpi=144))]
    def do(s, c, **p): s.steps.append(dict(command=c, params=p)); return f'${len(s.steps)-1}.id'
    def path(s, name, d, stops, a=None, b=None, kind='linear', op=100, blend=None, blur=0, stroke=None, sw=0, **kw):
        i = s.do('path.create', d=d, closed=True)
        if stops: s.do('paint.setFill', ids=[i], gradient=dict(kind=kind, method='classic', stops=[dict(offset=o, color=c, opacity=t) for o, c, t in stops], start=a, end=b, **kw))
        else: s.do('paint.setFill', ids=[i], none=True)
        if stroke:
            s.do('paint.setStroke', ids=[i], gradient=dict(kind='linear', stops=[dict(offset=o, color=c, opacity=t) for o, c, t in stroke], start=a, end=b)); s.do('stroke.set', ids=[i], weight=sw)
        else: s.do('paint.setStroke', ids=[i], none=True)
        if blur: s.do('effect.apply', ids=[i], effect='blur.gaussian', params=dict(radius=blur))
        s.do('object.setProps', ids=[i], name=name, opacity=op, **({'blend': blend} if blend else {}))
        return i
    def oval(s, name, cx, cy, rx, ry, stops, op=100, blend=None, blur=0):
        k = .5523
        d = f'M{cx-rx} {cy} C{cx-rx} {cy-ry*k} {cx-rx*k} {cy-ry} {cx} {cy-ry} C{cx+rx*k} {cy-ry} {cx+rx} {cy-ry*k} {cx+rx} {cy} C{cx+rx} {cy+ry*k} {cx+rx*k} {cy+ry} {cx} {cy+ry} C{cx-rx*k} {cy+ry} {cx-rx} {cy+ry*k} {cx-rx} {cy}Z'
        return s.path(name, d, stops, [cx, cy], [cx + rx, cy], 'radial', op, blend, blur, aspect=100 * ry / rx)
    def clip(s, name, ids, d):
        """Agrupa y recorta con la forma `d`."""
        m = s.do('path.create', d=d, closed=True)
        g = s.do('object.clippingMask.make', ids=ids + [m]); s.do('object.setProps', ids=[g], name=name); return g
    def run(s, name, sizes):
        f = os.path.join(OUT, name + '.json'); v = os.path.join(OUT, name + '.vectorcraft')
        s.do('file.saveAs', path=v)
        json.dump(s.steps, open(f, 'w', encoding='utf8'))
        r = subprocess.run([VC, 'run', '--commands', f], capture_output=True, text=True, encoding='utf8')
        if r.returncode or 'rror' in r.stderr: print(r.stdout[-1500:], r.stderr[-1500:]); sys.exit(1)
        for z in sizes:
            r = subprocess.run([VC, 'convert', v, os.path.join(OUT, f'{name}-{z}.png'), '--width', str(z), '--background', 'transparent'], capture_output=True, text=True, encoding='utf8')
            if r.returncode: print(r.stderr); sys.exit(1)

W, DEEP, MID, LIL = '#ffffff', '#3b1c9c', '#6a42dc', '#b79dff'

def grande(medio=False):
    """Versión completa; `medio` (40 a 64 px) lleva menos pétalos y bordes más gruesos."""
    d = Doc(); m = 20 if medio else 44; T = tile(m); base = (512, 880 if medio else 842)
    body = d.path('Fondo', T, [(0, '#cdb9ff', 1), (.42, '#987af4', 1), (1, '#5a34d2', 1)], [300, 40], [720, 990])
    ids = [body]
    ids.append(d.oval('Luz cenital', 420, 40, 720, 470, [(0, W, .62), (.55, '#efe6ff', .18), (1, W, 0)], blend='Screen'))
    ids.append(d.oval('Sombra de fondo', 780, 1040, 640, 420, [(0, '#3a18a4', .55), (1, '#3a18a4', 0)], blend='Multiply'))
    ids.append(d.oval('Halo de la flor', 512, 560, 430, 430, [(0, '#ffe9ff', .62), (.5, '#d9c4ff', .25), (1, '#c5a9ff', 0)], blend='Screen'))
    def petal(name, L, w, g, curl, top, bot, sh, rim=1):
        # tornasol: rosado a la izquierda, azulado a la derecha
        near, far = ('#ffe3fb', '#d9a8ff') if g < 0 else ('#e4e6ff', '#a9a4ff')
        p = Petal(base, L, w, g, curl); q = Petal((base[0], base[1] + 20), L * .99, w, g, curl)
        ids.append(d.path(name + ' · sombra', q.d, [(0, '#5a30d8', sh * .35), (.5, '#4a22c4', sh), (1, DEEP, sh)], list(q.tip), list(q.base), blend='Multiply', blur=20))
        ids.append(d.path(name, p.d, [(0, W, top), (.5, near, (top + bot) / 2), (1, far, bot)], list(p.tip), list(p.base), stroke=[(0, W, rim), (.5, W, rim * .45), (1, W, .04)], sw=9 if medio else 3.4))
        return p
    LR = ((-1, 'izquierdo'), (1, 'derecho'))
    if medio:
        for s, n in LR: petal(f'Pétalo exterior {n}', 545, 112, 66 * s, -.13 * s, .74, .30, .16)
        for s, n in LR: petal(f'Pétalo interior {n}', 690, 150, 34 * s, -.08 * s, .90, .44, .34)
        p = Petal(base, 790, 192, 0); q = Petal((512, 904), 800, 200, 0)
    else:
        for s, n in LR: petal(f'Pétalo exterior {n}', 456, 76, 72 * s, -.13 * s, .60, .16, .16)
        for s, n in LR: petal(f'Pétalo medio {n}', 566, 104, 47 * s, -.10 * s, .74, .24, .26)
        for s, n in LR: petal(f'Pétalo interior {n}', 640, 124, 23 * s, -.05 * s, .88, .38, .34)
        p = Petal(base, 712, 156, 0); q = Petal((512, 866), 708, 158, 0)
    ids.append(d.path('Pétalo central · sombra', q.d, [(0, DEEP, .52), (1, DEEP, .5)], list(q.tip), list(q.base), blend='Multiply', blur=26))
    ids.append(d.path('Pétalo central', p.d, [(0, W, 1), (.6, '#fbf8ff', 1), (1, '#dccdff', 1)], list(p.tip), list(p.base)))
    ids.append(d.path('Pliegue', p.half, [(0, '#b79dff', 0), (.5, '#b79dff', .16), (1, '#8a66ee', .38)], [540, 200], [600, 838]))
    ids.append(d.path('Borde de cristal', T, None, [330, 40], [690, 990], stroke=[(0, W, .95), (.32, W, .22), (.7, W, .05), (1, '#d9c8ff', .5)], sw=16 if medio else 10))
    d.clip('Icono de Liv', ids, T)
    return d

def chico():
    """≤ 32 px: menos piezas, más gruesas y sin margen."""
    d = Doc(); T = tile(8); base = (512, 900)
    ids = [d.path('Fondo', T, [(0, '#b89dff', 1), (.5, '#7f5ce8', 1), (1, '#4c27c2', 1)], [300, 0], [720, 1024])]
    for s in (-1, 1):
        p = Petal(base, 600, 150, 56 * s, -.10 * s)
        ids.append(d.path('Pétalo', p.d, [(0, W, .74), (1, '#d8c6ff', .42)], list(p.tip), list(p.base)))
    p = Petal(base, 790, 196, 0)
    ids.append(d.path('Contorno central', Petal((512, 930), 850, 236, 0).d, [(0, '#5a34d0', .9), (1, '#5a34d0', .9)], [512, 90], [512, 900]))
    ids.append(d.path('Pétalo central', p.d, [(0, W, 1), (1, '#efe6ff', 1)], list(p.tip), list(p.base)))
    d.clip('Icono de Liv (pequeño)', ids, T)
    return d

if __name__ == '__main__':
    grande().run('liv', [1024, 256, 128, 96]); grande(True).run('liv-medio', [256, 64, 48, 40]); chico().run('liv-chico', [32, 24, 20, 16, 256])
