#!/usr/bin/env python3
# entrada.py <orden>...: manda teclado y ratón al macOS que corre (el mismo socket que usa tahoe-view, ver
# tools/tahoe-view/src/entrada.rs). Para probar sin la ventana. Órdenes:
#   tecla <uso hex>      pulsa y suelta esa tecla (uso HID de la página 7: 0x28 Intro, 0x2c espacio, 0x04 «a»...)
#   texto <letras>       letras, cifras, espacios y signos de un teclado estadounidense (con mayúsculas)
#   mueve <x> <y>        el puntero a ese píxel de la pantalla de macOS
#   clic <x> <y>         mueve y hace clic con el botón izquierdo
#   rueda <dy>           líneas de rueda (positivo hacia arriba)
#   espera <s>           pausa
# El socket es /dev/shm/tahoe-input-<id> del arranque más reciente (o TAHOE_INPUT).
import sys as _sys
if any(_a in ("-h", "--help") for _a in _sys.argv[1:]):
    if __doc__:
        print(__doc__.strip())
    else:
        _h = []
        for _i, _l in enumerate(open(__file__, encoding="utf-8", errors="replace")):
            if _i == 0 and _l.startswith("#!"): continue
            if _l.startswith("#"): _h.append(_l[2:] if _l.startswith("# ") else _l[1:])
            else: break
        print("".join(_h).strip() or f"Uso: {_sys.argv[0]}")
    raise SystemExit(0)
import glob, os, socket, struct, sys, time

def ruta():
    if os.environ.get("TAHOE_INPUT"): return os.environ["TAHOE_INPUT"]
    s = sorted(glob.glob("/dev/shm/tahoe-input-*"), key=os.path.getmtime)
    if not s: sys.exit("entrada.py: no hay /dev/shm/tahoe-input-* (¿WindowServer arrancado?)")
    return s[-1]

S = socket.socket(socket.AF_UNIX, socket.SOCK_DGRAM); R = ruta()
def manda(t, a, b, c): S.sendto(struct.pack("<Iiii", t, a, b, c), R)
def tecla(u): manda(1, 7, u, 1); time.sleep(0.03); manda(1, 7, u, 0); time.sleep(0.03)
SIMBOLOS = {"0": 0x27, " ": 0x2c, "\n": 0x28, "\t": 0x2b, "-": 0x2d, "=": 0x2e, "[": 0x2f, "]": 0x30, "\\": 0x31,
            ";": 0x33, "'": 0x34, "`": 0x35, ",": 0x36, ".": 0x37, "/": 0x38}
CON_MAYUS = dict(zip('!@#$%^&*()_+{}|:"~<>?', [0x1e, 0x1f, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2d, 0x2e,
                                               0x2f, 0x30, 0x31, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38]))
def uso(ch):
    """Uso HID de la tecla y si va con mayúsculas (distribución estadounidense)."""
    if "a" <= ch <= "z": return 4 + ord(ch) - ord("a"), False
    if "A" <= ch <= "Z": return 4 + ord(ch) - ord("A"), True
    if "1" <= ch <= "9": return 0x1e + ord(ch) - ord("1"), False
    if ch in CON_MAYUS: return CON_MAYUS[ch], True
    return SIMBOLOS.get(ch), False
def con_mayus(u):
    manda(1, 7, 0xE1, 1); time.sleep(0.03); tecla(u); manda(1, 7, 0xE1, 0); time.sleep(0.03)

a = sys.argv[1:]
while a:
    o = a.pop(0)
    if o == "tecla": tecla(int(a.pop(0), 16))
    elif o == "texto":
        for ch in a.pop(0):
            u, mayus = uso(ch)
            if u is None: sys.exit(f"entrada.py: «{ch}» no está en la tabla")
            con_mayus(u) if mayus else tecla(u)
    elif o == "mueve": x, y = int(a.pop(0)), int(a.pop(0)); manda(2, x, y, 0)
    elif o == "clic": x, y = int(a.pop(0)), int(a.pop(0)); manda(2, x, y, 0); time.sleep(0.05); manda(2, x, y, 1); time.sleep(0.08); manda(2, x, y, 0)
    elif o == "rueda": manda(3, 0, int(a.pop(0)), 0)
    elif o == "espera": time.sleep(float(a.pop(0)))
    else: sys.exit(f"entrada.py: orden desconocida «{o}»")
