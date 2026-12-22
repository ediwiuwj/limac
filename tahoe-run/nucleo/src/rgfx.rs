// SPDX-License-Identifier: GPL-3.0-or-later
//! Lógica pura del acelerador `RgfxAccelerator` de la rama Metal (experimento con iKernel).
//!
//! Es una traducción a Rust de las partes sin E/S de `kernel/gpu.cpp` y `kernel/gpu_link.h` de iDroid
//! (<https://github.com/tiann/iDroid>, commit 433de58, Copyright (C) 2026 the iDroid authors, GPL-3.0-or-later),
//! adaptadas a LiMac (macOS x86_64 sobre Linux). El «truco» de iKernel: el kext invitado de reims-vgpu no existe;
//! el núcleo emulado publica el acelerador y reenvía, tal cual, las llamadas del *user client* `'RGFX'` del bundle
//! `reims-graphics.bundle` a un proceso de Linux (`gpu-host`, en `rgfx/host`) que las ejecuta con Vulkan mediante
//! reims-vgpu y metal2vulkan.
//!
//! Aquí solo hay codificación del protocolo `gpulink` (petición/respuesta de 176 bytes), validación del registro del
//! dispositivo que devuelve `kHello`, las dos respuestas fijas del *user client* IOGPU que construye el
//! `MTLDevice`, y comprobaciones de rangos. La E/S (sockets, `mmap`) vive en [`super::rgfx_ffi`].
#![forbid(unsafe_code)]

use super::iokit::{K_IO_RETURN_BAD_ARGUMENT, K_IO_RETURN_UNSUPPORTED};

/// `"IGLK"` en little-endian: la marca de cada petición.
pub const MAGIA: u32 = 0x4b4c_4749;
/// Escalares de entrada/salida por llamada.
pub const ESCALARES: usize = 16;
/// Bytes máximos de estructura de entrada o salida por llamada.
pub const ESTRUCTURA_MAX: usize = 64 * 1024;
/// Tamaño de `gpulink::Request` y de `gpulink::Reply` (sin la estructura que les sigue).
pub const TAM_PETICION: usize = 48 + ESCALARES * 8;
pub const TAM_RESPUESTA: usize = 48 + ESCALARES * 8;

/// Operaciones de `gpulink` (iDroid `kernel/gpu_link.h`).
pub const OP_HELLO: u32 = 1;
pub const OP_OPEN: u32 = 2;
pub const OP_ATTACH: u32 = 3;
pub const OP_METHOD: u32 = 4;
/// Un puerto de evento compartido (`kEventPort`): la respuesta trae el nombre en `salida[0]`.
pub const OP_PUERTO_EVENTO: u32 = 5;
/// Export del puerto (`kEventExport`): nombre, contexto, id del evento y cola de escucha.
pub const OP_EXPORTAR_EVENTO: u32 = 6;
/// Import del puerto (`kEventImport`): las mismas entradas; estado y valor señalizado.
pub const OP_IMPORTAR_EVENTO: u32 = 7;
/// Nadie retiene el puerto (`kEventUnname`): el nombre va en `entrada[0]`.
pub const OP_SOLTAR_EVENTO: u32 = 8;

/// Selectores del cliente `'RGSE'` (el kext, `kRgfxSharedEventMethodExport` / `Import`).
pub const SEL_EVENTO_EXPORTAR: u32 = 10;
pub const SEL_EVENTO_IMPORTAR: u32 = 11;

/// Registro del dispositivo (`"IGDV"`) que precede a la información del dispositivo en la respuesta de `kHello`.
pub const MAGIA_REGISTRO: u32 = 0x5644_4749;
pub const TAM_REGISTRO: usize = 48;
/// Versión del protocolo de reims-vgpu que habla el bundle (`reims_graphics_wire.h`).
pub const VERSION_WIRE: u32 = 3;
/// Primer desplazamiento de las asignaciones en la región (el anillo de control va antes).
pub const DESPLAZAMIENTO_ASIGNACIONES: u64 = 4 << 20;

/// Tipos de *user client* (`IOServiceOpen`).
pub const CLIENTE_RGFX: u32 = 0x5247_4658; // 'RGFX'
pub const CLIENTE_EVENTOS: u32 = 0x5247_5345; // 'RGSE'
pub const CLIENTE_IOGPU_IOS: u32 = 1;
pub const CLIENTE_IOGPU_MAC: u32 = 5;

/// Selectores del cliente `'RGFX'` que el núcleo mira (mapa de selectores 1 de reims-vgpu).
pub const SEL_ABRIR_CONTEXTO: u32 = 0x100;
pub const SEL_LIBERAR: u32 = 0x102;
pub const SEL_ESPERAR_FINALIZADOS: u32 = 0x107;
pub const SEL_BLOQUE_SUPERFICIE: u32 = 0x109;

/// Selectores y tamaños del *user client* IOGPU (`RgfxIOGPUReplies.hpp` de reims-vgpu).
pub const SEL_IOGPU_CONFIG: u32 = 0;
pub const SEL_IOGPU_INFO: u32 = 2;
pub const TAM_IOGPU_CONFIG: usize = 0x40;
pub const TAM_IOGPU_INFO: usize = 0x218;
const IOGPU_CONFIG_MEMORIA_COMPARTIDA: usize = 0x20;

/// Qué es un *user client* abierto sobre `RgfxAccelerator`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TipoCliente {
    /// El cliente propio del bundle: cada llamada va al anfitrión.
    Rgfx,
    /// El cliente de la base `IOGPUMetalDevice`: dos respuestas fijas.
    Iogpu,
    /// Puerto de un evento compartido (`'RGSE'`): export e import van al anfitrión.
    Eventos,
    Otro,
}

pub fn tipo_cliente(ctype: u32) -> TipoCliente {
    if ctype == CLIENTE_RGFX {
        TipoCliente::Rgfx
    } else if ctype == CLIENTE_EVENTOS {
        TipoCliente::Eventos
    } else if matches!(ctype & 0xffff, CLIENTE_IOGPU_IOS | CLIENTE_IOGPU_MAC) {
        TipoCliente::Iogpu
    } else {
        TipoCliente::Otro
    }
}

/// Una petición `gpulink::Request`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Peticion {
    pub op: u32,
    pub cliente: u64,
    pub clave: u64,
    pub selector: u32,
    pub n_entrada: u32,
    pub n_salida: u32,
    pub tam_estructura: u32,
    pub salida_max: u64,
    pub entrada: [u64; ESCALARES],
}

impl Peticion {
    pub fn codificar(&self, b: &mut [u8; TAM_PETICION]) {
        b[0..4].copy_from_slice(&MAGIA.to_le_bytes());
        b[4..8].copy_from_slice(&self.op.to_le_bytes());
        b[8..16].copy_from_slice(&self.cliente.to_le_bytes());
        b[16..24].copy_from_slice(&self.clave.to_le_bytes());
        b[24..28].copy_from_slice(&self.selector.to_le_bytes());
        b[28..32].copy_from_slice(&self.n_entrada.to_le_bytes());
        b[32..36].copy_from_slice(&self.n_salida.to_le_bytes());
        b[36..40].copy_from_slice(&self.tam_estructura.to_le_bytes());
        b[40..48].copy_from_slice(&self.salida_max.to_le_bytes());
        for (i, v) in self.entrada.iter().enumerate() {
            b[48 + i * 8..56 + i * 8].copy_from_slice(&v.to_le_bytes());
        }
    }

    /// Una llamada del cliente con sus escalares y la longitud de su estructura de entrada.
    pub fn metodo(selector: u32, entrada: &[u64], n_salida: usize, tam_estructura: usize, salida_max: u64) -> Result<Self, i32> {
        if entrada.len() > ESCALARES || n_salida > ESCALARES || tam_estructura > ESTRUCTURA_MAX {
            return Err(K_IO_RETURN_BAD_ARGUMENT);
        }
        let mut p = Peticion {
            op: OP_METHOD,
            selector,
            n_entrada: entrada.len() as u32,
            n_salida: n_salida as u32,
            tam_estructura: tam_estructura as u32,
            salida_max,
            ..Default::default()
        };
        p.entrada[..entrada.len()].copy_from_slice(entrada);
        Ok(p)
    }

    /// Una operación que no es un método del cliente (`kEventPort`, export, import, unname).
    pub fn operacion(op: u32, entrada: &[u64], n_salida: usize) -> Result<Self, i32> {
        if entrada.len() > ESCALARES || n_salida > ESCALARES {
            return Err(K_IO_RETURN_BAD_ARGUMENT);
        }
        let mut p = Peticion {
            op,
            n_entrada: entrada.len() as u32,
            n_salida: n_salida as u32,
            ..Default::default()
        };
        p.entrada[..entrada.len()].copy_from_slice(entrada);
        Ok(p)
    }
}

/// Una respuesta `gpulink::Reply`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Respuesta {
    pub resultado: i32,
    pub n_salida: u32,
    pub tam_estructura: u32,
    pub cliente: u64,
    pub clave: u64,
    /// Bloque de la región que el cliente ahora tiene, para mapear en `ventana + desplazamiento`; tamaño 0 = ninguno.
    pub bloque_desp: u64,
    pub bloque_tam: u64,
    pub salida: [u64; ESCALARES],
}

impl Respuesta {
    /// Lee una respuesta de `n` bytes recibidos (cabecera + estructura). `None` si no cuadra.
    pub fn decodificar(b: &[u8]) -> Option<Self> {
        if b.len() < TAM_RESPUESTA {
            return None;
        }
        let u32_en = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
        let u64_en = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
        let mut r = Respuesta {
            resultado: u32_en(0) as i32,
            n_salida: u32_en(4),
            tam_estructura: u32_en(8),
            cliente: u64_en(16),
            clave: u64_en(24),
            bloque_desp: u64_en(32),
            bloque_tam: u64_en(40),
            salida: [0; ESCALARES],
        };
        for (i, v) in r.salida.iter_mut().enumerate() {
            *v = u64_en(48 + i * 8);
        }
        if r.n_salida as usize > ESCALARES || TAM_RESPUESTA + r.tam_estructura as usize != b.len() {
            return None;
        }
        Some(r)
    }

    pub fn codificar(&self, b: &mut [u8; TAM_RESPUESTA]) {
        b.fill(0);
        b[0..4].copy_from_slice(&self.resultado.to_le_bytes());
        b[4..8].copy_from_slice(&self.n_salida.to_le_bytes());
        b[8..12].copy_from_slice(&self.tam_estructura.to_le_bytes());
        b[16..24].copy_from_slice(&self.cliente.to_le_bytes());
        b[24..32].copy_from_slice(&self.clave.to_le_bytes());
        b[32..40].copy_from_slice(&self.bloque_desp.to_le_bytes());
        b[40..48].copy_from_slice(&self.bloque_tam.to_le_bytes());
        for (i, v) in self.salida.iter().enumerate() {
            b[48 + i * 8..56 + i * 8].copy_from_slice(&v.to_le_bytes());
        }
    }
}

/// La cabecera del registro del dispositivo (`Record` de iKernel).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Registro {
    pub version_wire: u32,
    pub tam_region: u64,
    pub funciones: u64,
    pub tomadas: u64,
    pub funciones_ext: u32,
    pub tam_info: u32,
    pub tam_video: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorRegistro {
    NoEsRegistro,
    OtraVersion(u32),
    Region(u64),
}

/// Valida los bytes de la respuesta de `kHello`: registro + información del dispositivo + capacidades de vídeo.
pub fn leer_registro(b: &[u8]) -> Result<Registro, ErrorRegistro> {
    if b.len() < TAM_REGISTRO {
        return Err(ErrorRegistro::NoEsRegistro);
    }
    let u32_en = |o: usize| u32::from_le_bytes(b[o..o + 4].try_into().unwrap());
    let u64_en = |o: usize| u64::from_le_bytes(b[o..o + 8].try_into().unwrap());
    let r = Registro {
        version_wire: u32_en(4),
        tam_region: u64_en(8),
        funciones: u64_en(16),
        tomadas: u64_en(24),
        funciones_ext: u32_en(32),
        tam_info: u32_en(36),
        tam_video: u32_en(40),
    };
    let ok = u32_en(0) == MAGIA_REGISTRO
        && r.tam_info != 0
        && r.tam_info <= 1 << 20
        && r.tam_video <= 1 << 20
        && b.len() == TAM_REGISTRO + r.tam_info as usize + r.tam_video as usize;
    if !ok {
        return Err(ErrorRegistro::NoEsRegistro);
    }
    if r.version_wire != VERSION_WIRE {
        return Err(ErrorRegistro::OtraVersion(r.version_wire));
    }
    if r.tam_region < DESPLAZAMIENTO_ASIGNACIONES || !r.tam_region.is_power_of_two() || r.tam_region > 4 << 30 {
        return Err(ErrorRegistro::Region(r.tam_region));
    }
    Ok(r)
}

/// Las dos llamadas de la base IOGPU: el tamaño de la respuesta escrita en `out`, o el error.
pub fn respuesta_iogpu(
    selector: u32,
    n_entrada: usize,
    n_salida: usize,
    tam_estructura: usize,
    salida_max: u64,
    tam_region: u64,
    out: &mut [u8; TAM_IOGPU_INFO],
) -> Result<usize, i32> {
    if n_entrada != 0 || n_salida != 0 || tam_estructura != 0 {
        return Err(K_IO_RETURN_UNSUPPORTED);
    }
    out.fill(0);
    if selector == SEL_IOGPU_INFO && salida_max == TAM_IOGPU_INFO as u64 {
        // Todo ceros: el u32 en 0x14 cuenta una tabla que la base lee, y este dispositivo no tiene.
        return Ok(TAM_IOGPU_INFO);
    }
    if selector == SEL_IOGPU_CONFIG && salida_max == TAM_IOGPU_CONFIG as u64 {
        // Sin memoria propia de la GPU (0x10); la compartida es la región.
        out[IOGPU_CONFIG_MEMORIA_COMPARTIDA..IOGPU_CONFIG_MEMORIA_COMPARTIDA + 8].copy_from_slice(&tam_region.to_le_bytes());
        return Ok(TAM_IOGPU_CONFIG);
    }
    Err(K_IO_RETURN_UNSUPPORTED)
}

/// `true` si el bloque `[desp, desp + tam)` cabe en la región y está alineado a página.
pub fn bloque_valido(desp: u64, tam: u64, tam_region: u64) -> bool {
    tam != 0 && desp <= tam_region && tam <= tam_region - desp && desp % 4096 == 0 && tam % 4096 == 0
}

/// Ruta del socket del anfitrión como `sockaddr_un`: `@nombre` es el espacio abstracto de Linux.
/// Devuelve la longitud de la dirección (familia incluida) o `None` si no cabe.
pub fn direccion_unix(ruta: &[u8], sun_path: &mut [u8; 108]) -> Option<usize> {
    if ruta.is_empty() || ruta.len() >= sun_path.len() {
        return None;
    }
    sun_path.fill(0);
    sun_path[..ruta.len()].copy_from_slice(ruta);
    if ruta[0] == b'@' {
        sun_path[0] = 0;
    }
    Some(2 + ruta.len())
}

/// `true` si el ejecutable `ruta` está en `lista` (nombres separados por `:` o `,`, comparados con el último
/// componente de la ruta). Una lista vacía permite todos. Es la versión de LiMac de `--gpu-only`/`--gpu-not` de iKernel:
/// permite probar el bundle de reims-vgpu en unos programas mientras el resto sigue con `TahoeMetal`.
pub fn programa_permitido(lista: &[u8], ruta: &[u8]) -> bool {
    if lista.iter().all(|&c| c == b':' || c == b',' || c == b' ') {
        return true;
    }
    let base = match ruta.iter().rposition(|&c| c == b'/') {
        Some(i) => &ruta[i + 1..],
        None => ruta,
    };
    if base.is_empty() {
        return false;
    }
    lista.split(|&c| c == b':' || c == b',').map(|n| n.trim_ascii()).any(|n| n == base)
}

/// Tabla de bloques mapeados en la ventana: desplazamiento → tamaño, para deshacerlos al liberarlos.
pub struct Bloques<const N: usize> {
    desp: [u64; N],
    tam: [u64; N],
    n: usize,
}

impl<const N: usize> Default for Bloques<N> {
    fn default() -> Self {
        Self::nueva()
    }
}

impl<const N: usize> Bloques<N> {
    pub const fn nueva() -> Self {
        Self { desp: [0; N], tam: [0; N], n: 0 }
    }

    /// Anota un bloque (reemplaza el que empiece en el mismo sitio). `false` si la tabla está llena.
    pub fn poner(&mut self, desp: u64, tam: u64) -> bool {
        if let Some(i) = self.desp[..self.n].iter().position(|&d| d == desp) {
            self.tam[i] = tam;
            return true;
        }
        if self.n == N {
            return false;
        }
        self.desp[self.n] = desp;
        self.tam[self.n] = tam;
        self.n += 1;
        true
    }

    /// Quita el bloque que empieza en `desp` y devuelve su tamaño.
    pub fn quitar(&mut self, desp: u64) -> Option<u64> {
        let i = self.desp[..self.n].iter().position(|&d| d == desp)?;
        let tam = self.tam[i];
        self.n -= 1;
        self.desp[i] = self.desp[self.n];
        self.tam[i] = self.tam[self.n];
        Some(tam)
    }

    pub fn vaciar(&mut self) {
        self.n = 0;
    }

    pub fn len(&self) -> usize {
        self.n
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn tamanos_como_en_c() {
        assert_eq!(TAM_PETICION, 176);
        assert_eq!(TAM_RESPUESTA, 176);
    }

    #[test]
    fn peticion_hello_byte_a_byte() {
        let p = Peticion { op: OP_HELLO, salida_max: 65536, ..Default::default() };
        let mut b = [0u8; TAM_PETICION];
        p.codificar(&mut b);
        assert_eq!(&b[0..4], b"IGLK");
        assert_eq!(u32::from_le_bytes(b[4..8].try_into().unwrap()), 1);
        assert_eq!(u64::from_le_bytes(b[40..48].try_into().unwrap()), 65536);
    }

    #[test]
    fn metodo_valida_limites() {
        assert!(Peticion::metodo(3, &[], 3, 0, 0).is_ok());
        assert_eq!(Peticion::metodo(3, &[0; 17], 0, 0, 0), Err(K_IO_RETURN_BAD_ARGUMENT));
        assert_eq!(Peticion::metodo(3, &[], 17, 0, 0), Err(K_IO_RETURN_BAD_ARGUMENT));
        assert_eq!(Peticion::metodo(3, &[], 0, ESTRUCTURA_MAX + 1, 0), Err(K_IO_RETURN_BAD_ARGUMENT));
        let p = Peticion::metodo(0x100, &[7, 8], 5, 12, 0).unwrap();
        assert_eq!((p.n_entrada, p.n_salida, p.tam_estructura, p.entrada[1]), (2, 5, 12, 8));
    }

    #[test]
    fn respuesta_ida_y_vuelta() {
        let mut r = Respuesta { resultado: -5, n_salida: 3, tam_estructura: 4, cliente: 9, clave: 10, bloque_desp: 8192, bloque_tam: 4096, ..Default::default() };
        r.salida[2] = 42;
        let mut b = [0u8; TAM_RESPUESTA];
        r.codificar(&mut b);
        let mut con_estructura = b.to_vec();
        con_estructura.extend_from_slice(&[1, 2, 3, 4]);
        assert_eq!(Respuesta::decodificar(&con_estructura), Some(r));
        // La longitud recibida debe cuadrar con la estructura anunciada.
        assert_eq!(Respuesta::decodificar(&b), None);
        assert_eq!(Respuesta::decodificar(&b[..100]), None);
    }

    fn registro(version: u32, region: u64, info: u32) -> Vec<u8> {
        let mut b = vec![0u8; TAM_REGISTRO + info as usize];
        b[0..4].copy_from_slice(&MAGIA_REGISTRO.to_le_bytes());
        b[4..8].copy_from_slice(&version.to_le_bytes());
        b[8..16].copy_from_slice(&region.to_le_bytes());
        b[36..40].copy_from_slice(&info.to_le_bytes());
        b
    }

    #[test]
    fn registro_valido_y_errores() {
        let r = leer_registro(&registro(3, 1 << 30, 64)).unwrap();
        assert_eq!((r.tam_region, r.tam_info), (1 << 30, 64));
        assert_eq!(leer_registro(&registro(2, 1 << 30, 64)), Err(ErrorRegistro::OtraVersion(2)));
        assert_eq!(leer_registro(&registro(3, 3 << 20, 64)), Err(ErrorRegistro::Region(3 << 20)));
        assert_eq!(leer_registro(&registro(3, 8 << 30, 64)), Err(ErrorRegistro::Region(8 << 30)));
        let mut corto = registro(3, 1 << 30, 64);
        corto.pop();
        assert_eq!(leer_registro(&corto), Err(ErrorRegistro::NoEsRegistro));
        assert_eq!(leer_registro(&registro(3, 1 << 30, 0)), Err(ErrorRegistro::NoEsRegistro));
    }

    #[test]
    fn el_registro_real_de_gpu_host() {
        // Cabecera tomada de un `kHello` real a gpu-host en Linux x86_64 con lavapipe (13272 bytes en total).
        let mut b = vec![0u8; 13272];
        let cab = [
            0x49, 0x47, 0x44, 0x56, 0x03, 0, 0, 0, 0, 0, 0, 0x40, 0, 0, 0, 0, 0x87, 0xba, 0xff, 0x9f, 0xbb, 0xb7, 0xa0, 0x35, 0, 0x08, 0x04, 0x04, 0,
            0, 0, 0, 0x2d, 0, 0, 0, 0x98, 0x2d, 0, 0, 0x10, 0x06, 0, 0,
        ];
        b[..cab.len()].copy_from_slice(&cab);
        let r = leer_registro(&b).unwrap();
        assert_eq!(r.tam_region, 1 << 30);
        assert_eq!(r.funciones, 0x35a0_b7bb_9fff_ba87);
        assert_eq!(r.tomadas, 0x0404_0800);
        assert_eq!(r.funciones_ext, 0x2d);
        assert_eq!((r.tam_info, r.tam_video), (0x2d98, 0x610));
    }

    #[test]
    fn iogpu_como_el_kext() {
        let mut out = [0xffu8; TAM_IOGPU_INFO];
        assert_eq!(respuesta_iogpu(2, 0, 0, 0, 0x218, 1 << 30, &mut out), Ok(0x218));
        assert!(out.iter().all(|&x| x == 0));
        assert_eq!(respuesta_iogpu(0, 0, 0, 0, 0x40, 1 << 30, &mut out), Ok(0x40));
        assert_eq!(u64::from_le_bytes(out[0x20..0x28].try_into().unwrap()), 1 << 30);
        assert_eq!(u64::from_le_bytes(out[0x10..0x18].try_into().unwrap()), 0);
        assert_eq!(respuesta_iogpu(0, 0, 0, 0, 0x41, 1 << 30, &mut out), Err(K_IO_RETURN_UNSUPPORTED));
        assert_eq!(respuesta_iogpu(4, 0, 0, 0, 0x20, 1 << 30, &mut out), Err(K_IO_RETURN_UNSUPPORTED));
        assert_eq!(respuesta_iogpu(2, 1, 0, 0, 0x218, 1 << 30, &mut out), Err(K_IO_RETURN_UNSUPPORTED));
    }

    #[test]
    fn tipos_de_cliente() {
        assert_eq!(tipo_cliente(0x5247_4658), TipoCliente::Rgfx);
        assert_eq!(tipo_cliente(0x5247_5345), TipoCliente::Eventos);
        assert_eq!(tipo_cliente(5), TipoCliente::Iogpu);
        assert_eq!(tipo_cliente(1 | (3 << 16)), TipoCliente::Iogpu);
        assert_eq!(tipo_cliente(4), TipoCliente::Otro);
    }

    #[test]
    fn bloques_y_rangos() {
        assert!(bloque_valido(4 << 20, 4096, 1 << 30));
        assert!(!bloque_valido(0, 0, 1 << 30));
        assert!(!bloque_valido(1 << 30, 4096, 1 << 30));
        assert!(!bloque_valido(100, 4096, 1 << 30));
        assert!(!bloque_valido(u64::MAX - 4095, 4096, 1 << 30));
        let mut t: Bloques<2> = Bloques::nueva();
        assert!(t.poner(4096, 8192));
        assert!(t.poner(4096, 4096));
        assert!(t.poner(0, 4096));
        assert!(!t.poner(8192, 4096));
        assert_eq!(t.quitar(4096), Some(4096));
        assert_eq!(t.quitar(4096), None);
        assert_eq!(t.len(), 1);
    }

    #[test]
    fn direcciones_unix() {
        let mut p = [0u8; 108];
        assert_eq!(direccion_unix(b"/tmp/x.sock", &mut p), Some(13));
        assert_eq!(&p[..11], b"/tmp/x.sock");
        assert_eq!(direccion_unix(b"@limac-rgfx", &mut p), Some(13));
        assert_eq!(p[0], 0);
        assert_eq!(&p[1..11], b"limac-rgfx");
        assert_eq!(direccion_unix(b"", &mut p), None);
        assert_eq!(direccion_unix(&[b'a'; 108], &mut p), None);
    }
    #[test]
    fn filtro_de_programas() {
        assert!(programa_permitido(b"", b"/x/WindowServer"));
        assert!(programa_permitido(b"metal-prueba:Calculator", b"/opt/r/System/Applications/Calculator.app/Contents/MacOS/Calculator"));
        assert!(programa_permitido(b"a, metal-prueba", b"metal-prueba"));
        assert!(!programa_permitido(b"metal-prueba", b"/System/Library/WindowServer"));
        assert!(!programa_permitido(b"metal-prueba", b"/dir/"));
        assert!(!programa_permitido(b"metal", b"/x/metal-prueba"));
    }
}
