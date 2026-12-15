#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Saca reims-graphics.bundle (el driver Metal del invitado, x86_64) del RgfxGate.kext precompilado de reims-vgpu.

    rgfx/extraer-bundle.py [FUENTES_REIMS_VGPU] [DESTINO]

FUENTES_REIMS_VGPU es una copia de git de reims-vgpu (por omisión $RGFX_FUENTES/reims-vgpu, la que prepara
rgfx/fuentes.sh) y DESTINO el directorio de TAHOE_METAL (por omisión ./target/rgfx/metal); el bundle queda en
DESTINO/reims-graphics.bundle, donde LiMac lo redirige como /Library/GPUBundles/reims-graphics.bundle.

RgfxGate (reims-vgpu, GPL-2.0-or-later OR LGPL-3.0-or-later) lleva el bundle firmado dentro, como los arreglos que
escribe guest/rgfxgate/tools/pack-payload.py, y lo instala en el invitado. LiMac no carga kexts, así que este
script lee el binario del kext del commit fijado en rgfx/fuentes.lock (el contenido de git, no la copia de trabajo)
y escribe los cuatro archivos del bundle. Cada uno se comprueba: el ejecutable por su tamaño en los comandos de
carga y su SHA-256 fijado aquí, Info.plist y CodeResources por los hashes de su firma (las ranuras especiales del
CodeDirectory). El resultado es salida de compilación: nunca se sube al repositorio.
"""
import hashlib, os, struct, subprocess, sys

COMMIT = "abc5591f05303feed659d4236edfdef15c03aec7"
KEXT = "guest/prebuilt/RgfxGate.kext/Contents/MacOS/RgfxGate"
TAM_EJECUTABLE = 2338272
SHA_EJECUTABLE = "1c87d5a55300c2ffe2fe91cf092f9658dc769b8e7a2d77905f5456bc1bf57e5e"

def morir(m):
    sys.stderr.write("extraer-bundle: " + m + "\n"); sys.exit(2)

def plist_con(d, clave):
    i = 0
    while True:
        a = d.find(b"<?xml", i)
        if a < 0:
            return None
        b = d.find(b"</plist>\n", a)
        if b < 0:
            return None
        p = d[a:b + 9]
        if clave in p:
            return p
        i = a + 5

def ejecutable(d):
    """El primer Mach-O x86_64 de tipo MH_BUNDLE dentro del kext, cortado a su tamaño."""
    i = 1
    while True:
        o = d.find(b"\xcf\xfa\xed\xfe", i)
        if o < 0:
            return None
        _, cpu, _, tipo, ncmds, _, _, _ = struct.unpack_from("<IiiIIIII", d, o)
        if cpu == 0x01000007 and tipo == 8:
            fin, off = 0, o + 32
            for _ in range(ncmds):
                cmd, cs = struct.unpack_from("<II", d, off)
                if cmd == 0x19:
                    fo, fs = struct.unpack_from("<QQ", d, off + 40); fin = max(fin, fo + fs)
                elif cmd == 0x1D:
                    do, ds = struct.unpack_from("<II", d, off + 8); fin = max(fin, do + ds)
                off += cs
            return d[o:o + fin]
        i = o + 4

def ranuras_especiales(m):
    """Hashes de las ranuras especiales del CodeDirectory principal: {1: Info.plist, 3: CodeResources}."""
    off = 32
    ncmds = struct.unpack_from("<I", m, 16)[0]
    firma = None
    for _ in range(ncmds):
        cmd, cs = struct.unpack_from("<II", m, off)
        if cmd == 0x1D:
            firma = struct.unpack_from("<II", m, off + 8)
        off += cs
    if not firma:
        morir("el ejecutable no tiene firma")
    s = m[firma[0]:firma[0] + firma[1]]
    magia, _, n = struct.unpack_from(">III", s, 0)
    if magia != 0xFADE0CC0:
        morir("la firma no es un SuperBlob")
    for k in range(n):
        tipo, o = struct.unpack_from(">II", s, 12 + 8 * k)
        if tipo != 0:
            continue
        cd = s[o:]
        if struct.unpack_from(">I", cd, 0)[0] != 0xFADE0C02:
            morir("CodeDirectory inválido")
        hash_off, _, n_especiales = struct.unpack_from(">III", cd, 16)
        tam_hash, tipo_hash = cd[36], cd[37]
        algo = {1: "sha1", 2: "sha256"}.get(tipo_hash)
        if not algo:
            morir("tipo de hash %d desconocido" % tipo_hash)
        r = {}
        for ranura in (1, 3):
            if ranura <= n_especiales:
                a = hash_off - ranura * tam_hash
                r[ranura] = (algo, cd[a:a + tam_hash])
        return r
    morir("la firma no tiene CodeDirectory")

def comprobar(nombre, datos, esperado):
    algo, h = esperado
    if hashlib.new(algo, datos).digest()[:len(h)] != h:
        morir(nombre + " no coincide con la firma del ejecutable")

def main():
    fuentes = sys.argv[1] if len(sys.argv) > 1 else os.path.join(
        os.environ.get("RGFX_FUENTES", os.path.expanduser("~/.cache/limac-rgfx")), "reims-vgpu")
    destino = sys.argv[2] if len(sys.argv) > 2 else os.path.join("target", "rgfx", "metal")
    r = subprocess.run(["git", "-C", fuentes, "show", COMMIT + ":" + KEXT], capture_output=True)
    if r.returncode != 0:
        morir("no pude leer %s en %s: %s" % (KEXT, COMMIT[:12], r.stderr.decode().strip()))
    d = r.stdout
    info = plist_con(d, b"<string>RgfxMetalDevice</string>")
    recursos = plist_con(d, b"Resources/wire-version-3")
    exe = ejecutable(d)
    if not info or not recursos or not exe:
        morir("no encontré el bundle dentro del kext")
    if len(exe) != TAM_EJECUTABLE:
        morir("el ejecutable mide %d bytes, se esperaban %d" % (len(exe), TAM_EJECUTABLE))
    if SHA_EJECUTABLE and hashlib.sha256(exe).hexdigest() != SHA_EJECUTABLE:
        morir("el SHA-256 del ejecutable no es el fijado")
    ranuras = ranuras_especiales(exe)
    if 1 not in ranuras or 3 not in ranuras:
        morir("la firma no cubre Info.plist y CodeResources")
    comprobar("Info.plist", info, ranuras[1])
    comprobar("CodeResources", recursos, ranuras[3])
    b = os.path.join(destino, "reims-graphics.bundle")
    archivos = {
        "Contents/Info.plist": info,
        "Contents/MacOS/reims-graphics": exe,
        "Contents/Resources/wire-version-3": b"",
        "Contents/_CodeSignature/CodeResources": recursos,
    }
    for rel, datos in archivos.items():
        p = os.path.join(b, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "wb") as f:
            f.write(datos)
    os.chmod(os.path.join(b, "Contents/MacOS/reims-graphics"), 0o755)
    print("bundle en %s (ejecutable %d bytes, sha256 %s)" % (b, len(exe), hashlib.sha256(exe).hexdigest()))

main()
