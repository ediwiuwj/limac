#!/usr/bin/env python3
"""Saca archivos de una imagen .dmg (UDIF con HFS+) sin montarla.

LiMac no puede montar imágenes con hdiutil attach, así que para instalar
una app distribuida en .dmg este programa lee la imagen directamente:
descomprime los bloques UDIF a demanda (zlib, bzip2, LZMA, sin compresión)
y recorre el sistema de archivos HFS+/HFSX de la partición Apple_HFS.

Uso:
  dmg_extraer.py IMAGEN.dmg --listar
  dmg_extraer.py IMAGEN.dmg DESTINO [--solo "Nombre.app"]

Ejemplo, instalar Brave en la raíz de macOS de LiMac:
  dmg_extraer.py ~/lm/macos/Users/prueba/Downloads/Brave-Browser.dmg \\
      ~/lm/macos/Applications --solo "Brave Browser.app"

Conserva permisos, enlaces simbólicos, enlaces duros y archivos con
compresión HFS (decmpfs zlib y LZVN). No escribe fuera de DESTINO.
"""
import argparse
import bisect
import bz2
import lzma
import os
import plistlib
import struct
import sys
import zlib

SECTOR = 512


class Udif:
    """Lectura aleatoria de una imagen UDIF descomprimiendo por bloques."""

    def __init__(self, ruta):
        self.f = open(ruta, 'rb')
        self.f.seek(-512, 2)
        k = self.f.read(512)
        if k[:4] != b'koly':
            raise SystemExit('No es una imagen UDIF (falta koly)')
        self.base = struct.unpack('>Q', k[0x18:0x20])[0]
        xo, xl = struct.unpack('>QQ', k[0xd8:0xe8])
        self.f.seek(xo)
        pl = plistlib.loads(self.f.read(xl))
        self.particiones = []
        for blk in pl['resource-fork']['blkx']:
            d = blk['Data']
            if d[:4] != b'mish':
                continue
            s0, ns = struct.unpack('>QQ', d[8:24])
            doff = struct.unpack('>Q', d[24:32])[0]
            n = struct.unpack('>I', d[200:204])[0]
            trozos = []
            for i in range(n):
                t, _, so, sc, co, cl = struct.unpack('>IIQQQQ', d[204 + 40 * i:244 + 40 * i])
                if t == 0xffffffff:
                    break
                if t in (0x7ffffffe,):
                    continue
                trozos.append((s0 + so, sc, t, self.base + doff + co, cl))
            self.particiones.append((blk.get('Name', ''), s0, ns, trozos))
        self.trozos = sorted(t for p in self.particiones for t in p[3])
        self.inicios = [t[0] for t in self.trozos]
        self.cache = {}

    def _trozo(self, i):
        if i in self.cache:
            return self.cache[i]
        s, sc, t, co, cl = self.trozos[i]
        if t in (0, 2):
            datos = bytes(sc * SECTOR)
        else:
            self.f.seek(co)
            crudo = self.f.read(cl)
            if t == 1:
                datos = crudo
            elif t == 0x80000005:
                datos = zlib.decompress(crudo)
            elif t == 0x80000006:
                datos = bz2.decompress(crudo)
            elif t == 0x80000008:
                datos = lzma.decompress(crudo)
            else:
                raise SystemExit(f'Compresión UDIF no soportada: {t:#x}')
        if len(self.cache) > 8:
            self.cache.pop(next(iter(self.cache)))
        self.cache[i] = datos
        return datos

    def leer(self, off, n):
        out = bytearray()
        while n > 0:
            sec = off // SECTOR
            i = bisect.bisect_right(self.inicios, sec) - 1
            if i < 0 or sec >= self.trozos[i][0] + self.trozos[i][1]:
                # Hueco sin bloque descrito: ceros.
                sig = self.inicios[i + 1] * SECTOR if i + 1 < len(self.inicios) else off + n
                k = min(n, max(sig - off, 1))
                out += bytes(k)
            else:
                datos = self._trozo(i)
                rel = off - self.trozos[i][0] * SECTOR
                k = min(n, len(datos) - rel)
                if k <= 0:
                    k = min(n, (self.trozos[i][0] + self.trozos[i][1]) * SECTOR - off)
                    out += bytes(k)
                else:
                    out += datos[rel:rel + k]
            off += k
            n -= k
        return bytes(out)


def lzvn_descomprimir(src, tam):
    """Decodificador LZVN (compresión HFS tipo 7/8)."""
    dst = bytearray()
    i = 0
    d = 0
    n = len(src)
    while i < n and len(dst) < tam:
        op = src[i]
        if op == 0x06:  # fin de flujo
            break
        if op in (0x0e, 0x16):  # nop
            i += 1
            continue
        if op == 0xe0:  # literal grande
            L = src[i + 1] + 16
            dst += src[i + 2:i + 2 + L]
            i += 2 + L
            continue
        if op & 0xf0 == 0xe0:  # literal pequeño
            L = op & 0xf
            dst += src[i + 1:i + 1 + L]
            i += 1 + L
            continue
        if op & 0xf0 == 0xf0:  # match con la distancia anterior
            if op == 0xf0:
                M = src[i + 1] + 16
                i += 2
            else:
                M = op & 0xf
                i += 1
            L = 0
        elif op & 0xe0 == 0xa0:  # distancia media
            b1, b2 = src[i + 1], src[i + 2]
            L = (op >> 3) & 3
            M = ((op & 7) << 2 | (b1 & 3)) + 3
            d = (b2 << 6) | (b1 >> 2)
            i += 3
        elif op & 0xf0 in (0x70, 0xd0) or op in (0x1e, 0x26, 0x2e, 0x36, 0x3e):
            raise ValueError(f'opcode LZVN no válido {op:#x}')
        else:
            L = op >> 6
            M = ((op >> 3) & 7) + 3
            if op & 7 == 7:  # distancia grande
                d = src[i + 1] | src[i + 2] << 8
                i += 3
            elif op & 7 == 6:  # distancia anterior
                i += 1
            else:  # distancia pequeña
                d = (op & 7) << 8 | src[i + 1]
                i += 2
        dst += src[i:i + L]
        i += L
        if M and (d <= 0 or d > len(dst)):
            raise ValueError('distancia LZVN fuera de rango')
        for _ in range(M):
            dst.append(dst[-d])
    return bytes(dst[:tam])


class Hfs:
    def __init__(self, disco, inicio):
        self.disco = disco
        self.inicio = inicio
        vh = disco.leer(inicio + 1024, 512)
        if vh[:2] not in (b'H+', b'HX'):
            raise SystemExit('La partición no tiene HFS+')
        self.bloque = struct.unpack('>I', vh[40:44])[0]
        self.extents_f = self._fork(vh[192:272])
        self.catalogo_f = self._fork(vh[272:352])
        self.atributos_f = self._fork(vh[352:432])
        self.extra = {}
        self._cargar_extents()
        self.cat = {}      # (padre, nombre) -> registro
        self.hijos = {}    # padre -> [nombre]
        self.ids = {}      # cnid -> (padre, nombre)
        self._cargar_catalogo()
        self.attrs = {}    # (cnid, nombre) -> bytes
        self._cargar_atributos()

    @staticmethod
    def _fork(b):
        tam, _, nb = struct.unpack('>QII', b[:16])
        ext = [struct.unpack('>II', b[16 + 8 * i:24 + 8 * i]) for i in range(8)]
        return tam, nb, [e for e in ext if e[1]]

    def _leer_fork(self, fork, cnid=None, tipo=0, off=0, n=None):
        tam, nb, ext = fork
        ext = list(ext)
        if cnid is not None and sum(e[1] for e in ext) < nb:
            ext += self.extra.get((tipo, cnid), [])
        if n is None:
            n = tam - off
        n = max(0, min(n, tam - off))
        out = bytearray()
        pos = 0
        for b0, cnt in ext:
            largo = cnt * self.bloque
            if off < pos + largo and n > len(out):
                ini = max(off - pos, 0)
                k = min(largo - ini, n - len(out))
                out += self.disco.leer(self.inicio + b0 * self.bloque + ini, k)
            pos += largo
            if len(out) >= n:
                break
        return bytes(out)

    def _hojas(self, fork, cnid):
        cab = self._leer_fork(fork, cnid, 0, 0, 512)
        nodo_tam = struct.unpack('>H', cab[14 + 18:14 + 20])[0]
        hoja = struct.unpack('>I', cab[14 + 10:14 + 14])[0]
        while hoja:
            nd = self._leer_fork(fork, cnid, 0, hoja * nodo_tam, nodo_tam)
            sig, _, tipo, _, nrec = struct.unpack('>IIbBH', nd[:12])
            offs = [struct.unpack('>H', nd[nodo_tam - 2 * (i + 1):nodo_tam - 2 * i])[0]
                    for i in range(nrec + 1)]
            for i in range(nrec):
                yield nd[offs[i]:offs[i + 1]]
            hoja = sig

    def _cargar_extents(self):
        if not self.extents_f[0]:
            return
        for r in self._hojas(self.extents_f, None):
            kl = struct.unpack('>H', r[:2])[0]
            tipo, _, cnid, b0 = struct.unpack('>BBII', r[2:12])
            datos = r[2 + kl:2 + kl + 64]
            ext = [struct.unpack('>II', datos[8 * i:8 * i + 8]) for i in range(8)]
            self.extra.setdefault((tipo, cnid), []).extend(e for e in ext if e[1])

    def _cargar_catalogo(self):
        for r in self._hojas(self.catalogo_f, 4):
            kl, padre, nl = struct.unpack('>HIH', r[:8])
            nombre = r[8:8 + 2 * nl].decode('utf-16-be')
            datos = r[2 + kl:]
            tipo = struct.unpack('>h', datos[:2])[0]
            if tipo not in (1, 2):
                continue
            cnid = struct.unpack('>I', datos[8:12])[0]
            self.cat[(padre, nombre)] = datos
            self.hijos.setdefault(padre, []).append(nombre)
            self.ids[cnid] = (padre, nombre)

    def _cargar_atributos(self):
        if not self.atributos_f[0]:
            return
        for r in self._hojas(self.atributos_f, 8):
            kl, _, cnid, _, nl = struct.unpack('>HHIIH', r[:14])
            nombre = r[14:14 + 2 * nl].decode('utf-16-be')
            if nombre != 'com.apple.decmpfs':
                continue
            datos = r[2 + kl:]
            if struct.unpack('>I', datos[:4])[0] == 0x10:
                tam = struct.unpack('>I', datos[12:16])[0]
                self.attrs[(cnid, nombre)] = datos[16:16 + tam]

    def contenido(self, datos):
        cnid = struct.unpack('>I', datos[8:12])[0]
        dfork = self._fork(datos[88:168])
        rfork = self._fork(datos[168:248])
        comp = datos[32 + 9] & 0x20  # UF_COMPRESSED en ownerFlags
        dec = self.attrs.get((cnid, 'com.apple.decmpfs'))
        if not comp or dec is None:
            return self._leer_fork(dfork, cnid, 0)
        magia, tipo, tam = struct.unpack('<IIQ', dec[:16])
        if magia != 0x636d7066:
            raise ValueError('decmpfs sin firma fpmc')
        if tipo == 3:
            cuerpo = dec[16:]
            return cuerpo[1:tam + 1] if cuerpo[:1] and cuerpo[0] & 0x0f == 0x0f else zlib.decompress(cuerpo)
        if tipo == 7:
            cuerpo = dec[16:]
            return cuerpo[1:tam + 1] if cuerpo[:1] == b'\x06' else lzvn_descomprimir(cuerpo, tam)
        if tipo == 1:
            return dec[16:16 + tam]
        rsrc = self._leer_fork(rfork, cnid, 0xff)
        if tipo == 4:
            base = struct.unpack('>I', rsrc[:4])[0]
            n = struct.unpack('<I', rsrc[base + 4:base + 8])[0]
            out = bytearray()
            for i in range(n):
                o, s = struct.unpack('<II', rsrc[base + 8 + 8 * i:base + 16 + 8 * i])
                b = rsrc[base + 4 + o:base + 4 + o + s]
                out += b[1:] if b[:1] and b[0] & 0x0f == 0x0f else zlib.decompress(b)
            return bytes(out[:tam])
        if tipo == 8:
            n = struct.unpack('<I', rsrc[:4])[0] // 4
            offs = [struct.unpack('<I', rsrc[4 * i:4 * i + 4])[0] for i in range(n)]
            out = bytearray()
            for i in range(n - 1):
                b = rsrc[offs[i]:offs[i + 1]]
                falta = min(65536, tam - len(out))
                out += b[1:] if b[:1] == b'\x06' else lzvn_descomprimir(b, falta)
            return bytes(out[:tam])
        raise ValueError(f'compresión HFS tipo {tipo} no soportada')

    def recorrer(self, padre=1, ruta=''):
        for nombre in sorted(self.hijos.get(padre, [])):
            datos = self.cat[(padre, nombre)]
            r = f'{ruta}/{nombre}' if ruta else nombre
            yield r, datos
            if struct.unpack('>h', datos[:2])[0] == 1:
                yield from self.recorrer(struct.unpack('>I', datos[8:12])[0], r)


def particion_hfs(disco):
    for nombre, s0, ns, _ in disco.particiones:
        if 'Apple_HFS' in nombre or 'HFS' in nombre:
            return s0 * SECTOR
    for nombre, s0, ns, _ in disco.particiones:
        if disco.leer(s0 * SECTOR + 1024, 2) in (b'H+', b'HX'):
            return s0 * SECTOR
    raise SystemExit('No encontré una partición HFS+ en la imagen')


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument('imagen')
    p.add_argument('destino', nargs='?')
    p.add_argument('--listar', action='store_true', help='solo lista el contenido')
    p.add_argument('--solo', help='extrae solo esta ruta de la imagen (p. ej. "Brave Browser.app")')
    a = p.parse_args()
    disco = Udif(a.imagen)
    hfs = Hfs(disco, particion_hfs(disco))
    raiz = hfs.ids.get(2, (1, ''))[1]
    entradas = [(r.split('/', 1)[1] if '/' in r else '', d)
                for r, d in hfs.recorrer(1) if r != raiz]
    # Carpetas internas de HFS+ para enlaces duros: no se copian.
    entradas = [(r, d) for r, d in entradas
                if not any(c.startswith('\0') or '\r' in c for c in r.split('/'))]
    if a.solo:
        entradas = [(r, d) for r, d in entradas if r == a.solo or r.startswith(a.solo + '/')]
        if not entradas:
            raise SystemExit(f'No existe {a.solo!r} en la imagen')
    if a.listar or not a.destino:
        for r, d in entradas:
            print(('d ' if struct.unpack('>h', d[:2])[0] == 1 else '- ') + r)
        return
    destino = os.path.realpath(a.destino)
    os.makedirs(destino, exist_ok=True)
    privado = None
    for (padre, nombre), d in hfs.cat.items():
        if padre == 2 and nombre == '\0\0\0\0HFS+ Private Data':
            privado = struct.unpack('>I', d[8:12])[0]
    n_arch = n_dir = n_enl = 0
    directorios = []
    for r, d in entradas:
        if not r:
            continue
        ruta = os.path.join(destino, r)
        if os.path.commonpath([destino, os.path.realpath(os.path.dirname(ruta))]) != destino:
            raise SystemExit(f'Ruta fuera del destino: {r}')
        modo = struct.unpack('>H', d[42:44])[0]
        if struct.unpack('>h', d[:2])[0] == 1:
            os.makedirs(ruta, exist_ok=True)
            directorios.append((ruta, modo))
            n_dir += 1
            continue
        ftipo, creador = d[48:52], d[52:56]
        if ftipo == b'slnk' and creador == b'rhap':
            destino_enl = hfs.contenido(d).decode()
            if os.path.lexists(ruta):
                os.unlink(ruta)
            os.symlink(destino_enl, ruta)
            n_enl += 1
            continue
        if ftipo == b'hlnk' and creador == b'hfs+' and privado:
            inodo = struct.unpack('>I', d[44:48])[0]
            real = hfs.cat.get((privado, f'iNode{inodo}'))
            if real is not None:
                d = real
                modo = struct.unpack('>H', d[42:44])[0]
        datos = hfs.contenido(d)
        if os.path.lexists(ruta):
            os.unlink(ruta)
        with open(ruta, 'wb') as f:
            f.write(datos)
        os.chmod(ruta, (modo & 0o7777) or 0o644)
        n_arch += 1
    for ruta, modo in reversed(directorios):
        os.chmod(ruta, (modo & 0o7777) or 0o755)
    print(f'Extraído en {destino}: {n_dir} carpetas, {n_arch} archivos, {n_enl} enlaces')


if __name__ == '__main__':
    main()
