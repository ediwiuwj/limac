#!/usr/bin/env python3
# simbolos_dsc.py [--raiz R] [--salida D] [imagen...]: listados de símbolos exportados de la caché de dyld de macOS,
# sin ipsw. Lee el «export trie» de cada imagen de la caché (y sus subcachés .01, .02...) y escribe un listado por
# imagen, «0xdirección: (tipo) símbolo», en el mismo formato y carpeta que usan sym.py y gen_tbd.py:
# ~/.cache/tahoe-syms/<caché>-<tamaño>/. Con nombres de imagen (p. ej. libobjc.A.dylib) solo escribe esas.
# --raiz: sistema de macOS extraído (por omisión TAHOE_ROOT o ~/macos26/base/macOS Base System).
# Solo lee la copia de macOS de cada cual: no se sube nada de Apple.
import sys as _sys
if any(_a in ("-h", "--help") for _a in _sys.argv[1:]):
    _h = []
    for _i, _l in enumerate(open(__file__, encoding="utf-8", errors="replace")):
        if _i == 0 and _l.startswith("#!"): continue
        if _l.startswith("#"): _h.append(_l[2:] if _l.startswith("# ") else _l[1:])
        else: break
    print("".join(_h).strip())
    raise SystemExit(0)
import argparse, bisect, glob, mmap, os, struct, sys

p = argparse.ArgumentParser(add_help=False)
p.add_argument("--raiz", default=os.environ.get("TAHOE_ROOT", os.path.expanduser("~/macos26/base/macOS Base System")))
p.add_argument("--salida")
p.add_argument("imagenes", nargs="*")
a = p.parse_args()

def buscar_cache(raiz):
    for c in ("System/Library/dyld/dyld_shared_cache_x86_64",
              "System/Volumes/Preboot/Cryptexes/OS/System/Library/dyld/dyld_shared_cache_x86_64h",
              "System/Volumes/Preboot/Cryptexes/OS/System/Library/dyld/dyld_shared_cache_x86_64"):
        if os.path.exists(os.path.join(raiz, c)): return os.path.join(raiz, c)
    sys.exit("no encuentro la caché de dyld en " + raiz)

C = buscar_cache(a.raiz)
SAL = a.salida or os.path.expanduser("~/.cache/tahoe-syms/%s-%x" % (os.path.basename(C), os.path.getsize(C)))
os.makedirs(SAL, exist_ok=True)

# mapa de direcciones: cada archivo de la caché (principal y subcachés) declara sus regiones
regiones = []          # (dirección, tamaño, mmap, desplazamiento en el archivo)
for f in [C] + sorted(glob.glob(C + ".*")):
    if f.endswith(".map") or f.endswith(".atlas"): continue
    fd = open(f, "rb")
    if os.path.getsize(f) < 0x200: continue
    m = mmap.mmap(fd.fileno(), 0, access=mmap.ACCESS_READ)
    if not m[:6] == b"dyld_v": continue
    mo, mc = struct.unpack_from("<II", m, 0x10)
    for i in range(mc):
        dirv, tam, off, _, _ = struct.unpack_from("<QQQII", m, mo + i * 32)
        if tam: regiones.append((dirv, tam, m, off))
regiones.sort(key=lambda r: r[0])
inicios = [r[0] for r in regiones]

def leer(dirv, n):
    k = bisect.bisect(inicios, dirv) - 1
    if k < 0: raise KeyError(hex(dirv))
    d, t, m, off = regiones[k]
    if dirv + n > d + t: raise KeyError(hex(dirv))
    o = off + dirv - d
    return m[o:o + n]

def uleb(b, i):
    v = s = 0
    while True:
        c = b[i]; i += 1
        v |= (c & 0x7f) << s; s += 7
        if c < 0x80: return v, i

def trie(b, base):
    fuera, pila, visto = [], [(0, "")], set()
    while pila:
        n, pref = pila.pop()
        if n in visto or n >= len(b): continue
        visto.add(n)
        tam, i = uleb(b, n)
        if tam:
            fl, j = uleb(b, i)
            if fl & 0x08:                        # reexportado desde otra imagen
                _, j = uleb(b, j)
                fuera.append((1, "re-exported", pref))
            elif fl & 0x10:                      # stub y resolutor
                st, j = uleb(b, j)
                fuera.append((base + st, "resolver", pref))
            else:
                ad, j = uleb(b, j)
                tipo = {0: "regular", 1: "thread-local", 2: "absolute"}.get(fl & 3, "regular")
                fuera.append((ad if fl & 3 == 2 else base + ad, tipo, pref))
        i += tam
        hijos = b[i]; i += 1
        for _ in range(hijos):
            e = b.index(0, i); s = b[i:e].decode("utf-8", "replace"); i = e + 1
            o, i = uleb(b, i)
            pila.append((o, pref + s))
    return fuera

def exportados(dirv):
    mh = leer(dirv, 32)
    if struct.unpack_from("<I", mh)[0] != 0xfeedfacf: return None
    ncmds, tamcmds = struct.unpack_from("<II", mh, 16)
    lc = leer(dirv + 32, tamcmds)
    le = datos = None; i = 0
    for _ in range(ncmds):
        cmd, cs = struct.unpack_from("<II", lc, i)
        if cmd == 0x19 and lc[i + 8:i + 24].rstrip(b"\0") == b"__LINKEDIT":
            le = struct.unpack_from("<QQQ", lc, i + 24)            # vmaddr, vmsize, fileoff
        elif cmd == 0x80000033:                                     # LC_DYLD_EXPORTS_TRIE
            datos = struct.unpack_from("<II", lc, i + 8)
        elif cmd in (0x22, 0x80000022) and datos is None:           # LC_DYLD_INFO(_ONLY)
            datos = struct.unpack_from("<II", lc, i + 40)
        i += cs
    if not le or not datos or not datos[1]: return []
    return trie(leer(le[0] + datos[0] - le[2], datos[1]), dirv)

fd0 = open(C, "rb"); h = fd0.read(0x1c8)
io, ic = struct.unpack_from("<II", h, 0x1c0)
if not ic: io, ic = struct.unpack_from("<II", h, 0x18)
fd0.seek(io); t = fd0.read(ic * 32)
pedidas = set(a.imagenes); hechas = fallos = 0
for k in range(ic):
    dirv, _, _, po, _ = struct.unpack_from("<QQQII", t, k * 32)
    fd0.seek(po); nombre = fd0.read(400).split(b"\0")[0].decode("utf-8", "replace").split("/")[-1]
    if pedidas and nombre not in pedidas: continue
    try: s = exportados(dirv)
    except (KeyError, IndexError, struct.error, ValueError): s = None
    if s is None: fallos += 1; continue
    with open(os.path.join(SAL, nombre + ".txt"), "w") as o:
        for ad, tipo, n in sorted(s): o.write(f"0x{ad:x}: ({tipo}) {n}\n")
    hechas += 1
print(f"{SAL}: {hechas} imágenes" + (f", {fallos} sin leer" if fallos else ""))
