// SPDX-License-Identifier: GPL-3.0-or-later
//! E/S del acelerador `RgfxAccelerator` (rama Metal): el cliente de cada proceso en `gpu-host`.
//!
//! Traducción a Rust de la parte «con anfitrión» de `kernel/gpu.cpp` de iDroid (<https://github.com/tiann/iDroid>,
//! commit 433de58, Copyright (C) 2026 the iDroid authors, GPL-3.0-or-later), adaptada a LiMac:
//!
//! - el anfitrión es `gpu-host` (en `rgfx/host`, Linux x86_64 con Vulkan) y su socket `SOCK_SEQPACKET` se nombra con
//!   `TAHOE_RGFX` (`@nombre` para el espacio abstracto);
//! - cada proceso de macOS tiene un único cliente en el anfitrión; cada llamada en vuelo usa una conexión propia de
//!   ese cliente (`kOpen` la primera, `kAttach` las demás), así que `WaitCompletions` puede bloquearse sin frenar
//!   las demás llamadas;
//! - la región compartida (memfd del anfitrión, recibida por `SCM_RIGHTS`) se mapea por bloques dentro de una
//!   «ventana» reservada en el proceso, en `ventana + desplazamiento`, tal como lo hace iKernel: el bundle de Metal
//!   escribe ahí sus búferes y anillos sin copias.
//!
//! Este módulo no toma `IO_LOCK`: `iokit_ffi` lo llama sin él para que una espera larga no bloquee IOKit.
#![deny(unsafe_op_in_unsafe_fn)]

use core::ffi::{CStr, c_char, c_int, c_void};
use core::ptr;
use core::slice;
use core::sync::atomic::{AtomicBool, AtomicI32, Ordering};

use super::iokit::{K_IO_RETURN_BAD_ARGUMENT, K_IO_RETURN_NO_MEMORY, K_IO_RETURN_UNSUPPORTED};
use super::rgfx::{
    Bloques, ESCALARES, ESTRUCTURA_MAX, ErrorRegistro, OP_ATTACH, OP_EXPORTAR_EVENTO, OP_HELLO, OP_IMPORTAR_EVENTO,
    OP_OPEN, OP_PUERTO_EVENTO, OP_SOLTAR_EVENTO, Peticion, Registro, Respuesta, SEL_ABRIR_CONTEXTO,
    SEL_ESPERAR_FINALIZADOS, SEL_LIBERAR, TAM_PETICION, TAM_RESPUESTA, bloque_valido, direccion_unix, leer_registro,
    programa_permitido,
};
use super::runtime_ffi::{Cerrojo, FD_INTERNAL_BASE, __errno_location, getpid, logf_};

const K_IO_RETURN_NOT_OPEN: i32 = (0xe000_0000u32 | 0x2cd) as i32;
const K_IO_RETURN_NOT_READY: i32 = (0xe000_0000u32 | 0x2d8) as i32;
const K_IO_RETURN_ABORTED: i32 = (0xe000_0000u32 | 0x2eb) as i32;

const AF_UNIX: c_int = 1;
const SOCK_SEQPACKET: c_int = 5;
const SOCK_CLOEXEC: c_int = 0o2_000_000;
const MSG_NOSIGNAL: c_int = 0x4000;
const MSG_TRUNC: c_int = 0x20;
const MSG_CMSG_CLOEXEC: c_int = 0x4000_0000;
const SOL_SOCKET: c_int = 1;
const SCM_RIGHTS: c_int = 1;
const SHUT_RDWR: c_int = 2;
const F_DUPFD_CLOEXEC: c_int = 1030;
const EINTR: c_int = 4;
const PROT_NONE: c_int = 0;
const PROT_RW: c_int = 3;
const MAP_SHARED: c_int = 1;
const MAP_PRIVATE: c_int = 2;
const MAP_FIXED: c_int = 0x10;
const MAP_ANONYMOUS: c_int = 0x20;
const MAP_NORESERVE: c_int = 0x4000;
const MAP_FAILED: *mut u8 = !0usize as *mut u8;

#[repr(C)]
struct Iovec {
    base: *mut c_void,
    len: usize,
}

#[repr(C)]
struct Msghdr {
    name: *mut c_void,
    namelen: u32,
    iov: *mut Iovec,
    iovlen: usize,
    control: *mut c_void,
    controllen: usize,
    flags: c_int,
}

#[repr(C)]
struct Cmsghdr {
    len: usize,
    level: c_int,
    tipo: c_int,
}

#[repr(C)]
struct SockaddrUn {
    familia: u16,
    ruta: [u8; 108],
}

/// `CMSG_SPACE(sizeof(int))` en Linux x86_64.
const CONTROL: usize = 24;

extern "C" {
    fn socket(dominio: c_int, tipo: c_int, proto: c_int) -> c_int;
    fn connect(fd: c_int, dir: *const c_void, len: u32) -> c_int;
    fn sendmsg(fd: c_int, msg: *const c_void, flags: c_int) -> isize;
    fn recvmsg(fd: c_int, msg: *mut c_void, flags: c_int) -> isize;
    fn shutdown(fd: c_int, como: c_int) -> c_int;
    fn close(fd: c_int) -> c_int;
    fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
    fn mmap(addr: *mut u8, len: usize, prot: c_int, flags: c_int, fd: c_int, off: i64) -> *mut u8;
    fn munmap(addr: *mut c_void, len: usize) -> c_int;
    fn malloc(size: usize) -> *mut c_void;
    fn free(p: *mut c_void);
    fn getenv(name: *const c_char) -> *const c_char;
}

const MAX_LIBRES: usize = 8;
const MAX_OCUPADAS: usize = 64;
const MAX_BLOQUES: usize = 4096;

struct Estado {
    /// Proceso dueño de este estado (un hijo de `fork` empieza de cero).
    pid: c_int,
    registro: Option<Registro>,
    cliente: u64,
    clave: u64,
    region_fd: c_int,
    ventana: u64,
    abiertos: u32,
    /// Sube al terminar el cliente: una conexión de un cliente anterior no se reutiliza.
    generacion: u32,
    libres: [c_int; MAX_LIBRES],
    nlibres: usize,
    ocupadas: [c_int; MAX_OCUPADAS],
    nocupadas: usize,
    bloques: Bloques<MAX_BLOQUES>,
}

impl Estado {
    const fn nuevo() -> Self {
        Self {
            pid: 0,
            registro: None,
            cliente: 0,
            clave: 0,
            region_fd: -1,
            ventana: 0,
            abiertos: 0,
            generacion: 0,
            libres: [-1; MAX_LIBRES],
            nlibres: 0,
            ocupadas: [-1; MAX_OCUPADAS],
            nocupadas: 0,
            bloques: Bloques::nueva(),
        }
    }

    fn quitar_ocupada(&mut self, fd: c_int) {
        if let Some(i) = self.ocupadas[..self.nocupadas].iter().position(|&x| x == fd) {
            self.nocupadas -= 1;
            self.ocupadas[i] = self.ocupadas[self.nocupadas];
        }
    }

    /// El fin del cliente aquí: sus conexiones cerradas (su cierre en el anfitrión), las llamadas en vuelo soltadas.
    fn terminar_cliente(&mut self) {
        for &fd in &self.libres[..self.nlibres] {
            // SAFETY: descriptor propio.
            unsafe { close(fd) };
        }
        self.nlibres = 0;
        for &fd in &self.ocupadas[..self.nocupadas] {
            // SAFETY: descriptor propio; la llamada en vuelo lo cierra al volver.
            unsafe { shutdown(fd, SHUT_RDWR) };
        }
        if self.region_fd >= 0 {
            // SAFETY: descriptor propio.
            unsafe { close(self.region_fd) };
        }
        self.region_fd = -1;
        self.cliente = 0;
        self.clave = 0;
        self.bloques.vaciar();
        self.generacion = self.generacion.wrapping_add(1);
    }

    fn soltar_ventana(&mut self) {
        if self.ventana != 0 {
            if let Some(r) = self.registro {
                // SAFETY: la ventana es una reserva propia de `tam_region` bytes.
                unsafe { munmap(self.ventana as usize as *mut c_void, r.tam_region as usize) };
            }
        }
        self.ventana = 0;
    }

    /// Un hijo de `fork` (o un estado heredado) no usa nada del padre.
    fn propio(&mut self) {
        // SAFETY: `getpid` no tiene precondiciones.
        let pid = unsafe { getpid() };
        if self.pid == pid {
            return;
        }
        let registro = self.registro;
        if self.pid != 0 {
            for &fd in self.libres[..self.nlibres].iter().chain(&self.ocupadas[..self.nocupadas]) {
                // SAFETY: copias heredadas del padre; cerrarlas aquí no cierra las del padre.
                unsafe { close(fd) };
            }
            if self.region_fd >= 0 {
                // SAFETY: copia heredada.
                unsafe { close(self.region_fd) };
            }
            self.soltar_ventana();
        }
        *self = Estado::nuevo();
        self.registro = registro;
        self.pid = pid;
    }
}

// SAFETY: `Estado` solo contiene enteros; se accede bajo `RGFX`.
unsafe impl Send for Estado {}

static RGFX: Cerrojo<Estado> = Cerrojo::nuevo(Estado::nuevo());

fn errno() -> c_int {
    // SAFETY: puntero válido al errno del hilo.
    unsafe { *__errno_location() }
}

/// La ruta del socket de `gpu-host` (`TAHOE_RGFX`), si la rama Metal está activa en este proceso.
pub(crate) fn ruta_anfitrion() -> Option<&'static [u8]> {
    // SAFETY: literal C estático.
    let p = unsafe { getenv(c"TAHOE_RGFX".as_ptr()) };
    if p.is_null() {
        return None;
    }
    // SAFETY: `getenv` devuelve una cadena C válida mientras el entorno no cambie.
    let b = unsafe { CStr::from_ptr(p) }.to_bytes();
    if b.is_empty() { None } else { Some(b) }
}

extern "C" {
    fn exe_host_path(pid: c_int, out: *mut c_char, cap: usize) -> c_int;
}

/// Pid para el que se calculó `ACTIVO_VALOR` (se recalcula tras `fork`/`exec`).
static ACTIVO_PID: AtomicI32 = AtomicI32::new(0);
static ACTIVO_VALOR: AtomicBool = AtomicBool::new(false);

/// `true` si este proceso usa el bundle de reims-vgpu: `TAHOE_RGFX` nombra el socket de `gpu-host` y el programa
/// está en `TAHOE_RGFX_PROGRAMAS` (o esa lista falta). Los demás siguen con `TahoeMetal`.
pub(crate) fn activo() -> bool {
    if ruta_anfitrion().is_none() {
        return false;
    }
    // SAFETY: `getpid` no tiene precondiciones.
    let pid = unsafe { getpid() };
    if ACTIVO_PID.load(Ordering::Acquire) == pid {
        return ACTIVO_VALOR.load(Ordering::Acquire);
    }
    // SAFETY: literal C estático.
    let p = unsafe { getenv(c"TAHOE_RGFX_PROGRAMAS".as_ptr()) };
    let v = if p.is_null() {
        true
    } else {
        // SAFETY: cadena C válida del entorno.
        let lista = unsafe { CStr::from_ptr(p) }.to_bytes();
        let mut ruta = [0u8; 1024];
        // SAFETY: `ruta` tiene 1024 bytes escribibles.
        let ok = unsafe { exe_host_path(pid, ruta.as_mut_ptr().cast(), ruta.len()) } == 0;
        let n = ruta.iter().position(|&c| c == 0).unwrap_or(0);
        ok && programa_permitido(lista, &ruta[..n])
    };
    ACTIVO_VALOR.store(v, Ordering::Release);
    ACTIVO_PID.store(pid, Ordering::Release);
    if v {
        // SAFETY: formato literal.
        unsafe { logf_(c"    rgfx: <%d> Metal por reims-graphics.bundle y gpu-host\n".as_ptr(), pid) };
    }
    v
}

/// Mueve `fd` al rango interno de tahoe-run (los programas de macOS no lo ven) y cierra el original.
fn alto(fd: c_int) -> c_int {
    if fd < 0 || fd >= FD_INTERNAL_BASE {
        return fd;
    }
    // SAFETY: `fcntl(F_DUPFD_CLOEXEC)` no dereferencia punteros.
    let h = unsafe { fcntl(fd, F_DUPFD_CLOEXEC, FD_INTERNAL_BASE) };
    if h < 0 {
        return fd;
    }
    // SAFETY: descriptor propio recién duplicado.
    unsafe { close(fd) };
    h
}

fn marcar() -> c_int {
    let Some(ruta) = ruta_anfitrion() else { return -1 };
    let mut dir = SockaddrUn { familia: AF_UNIX as u16, ruta: [0; 108] };
    let Some(len) = direccion_unix(ruta, &mut dir.ruta) else { return -1 };
    // SAFETY: `socket` no dereferencia punteros.
    let fd = alto(unsafe { socket(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0) });
    if fd < 0 {
        return -1;
    }
    // SAFETY: `dir` es una `sockaddr_un` válida de `len` bytes.
    if unsafe { connect(fd, (&dir as *const SockaddrUn).cast(), len as u32) } != 0 {
        // SAFETY: descriptor propio.
        unsafe { close(fd) };
        return -1;
    }
    fd
}

/// Búfer de recepción: pequeño en la pila o de 64 KiB en el montón.
struct Recibo {
    p: *mut u8,
    cap: usize,
    propio: bool,
}

impl Drop for Recibo {
    fn drop(&mut self) {
        if self.propio && !self.p.is_null() {
            // SAFETY: `p` vino de `malloc`.
            unsafe { free(self.p.cast()) };
        }
    }
}

/// Una petición y su respuesta en `fd`. Devuelve la respuesta y la estructura de salida (dentro de `buf`), y el
/// descriptor que la respuesta traiga en `*pasado`.
fn intercambiar<'b>(
    fd: c_int,
    pet: &Peticion,
    estructura: &[u8],
    buf: &'b mut [u8],
    pasado: Option<&mut c_int>,
) -> Option<(Respuesta, &'b [u8])> {
    let mut cab = [0u8; TAM_PETICION];
    pet.codificar(&mut cab);
    let mut iov = [
        Iovec { base: cab.as_mut_ptr().cast(), len: TAM_PETICION },
        Iovec { base: estructura.as_ptr() as *mut c_void, len: estructura.len() },
    ];
    let msg = Msghdr {
        name: ptr::null_mut(),
        namelen: 0,
        iov: iov.as_mut_ptr(),
        iovlen: if estructura.is_empty() { 1 } else { 2 },
        control: ptr::null_mut(),
        controllen: 0,
        flags: 0,
    };
    let n = loop {
        // SAFETY: `msg` apunta a búferes vivos durante la llamada.
        let n = unsafe { sendmsg(fd, (&msg as *const Msghdr).cast(), MSG_NOSIGNAL) };
        if n >= 0 || errno() != EINTR {
            break n;
        }
    };
    if n != (TAM_PETICION + estructura.len()) as isize {
        return None;
    }
    let mut entrada = Iovec { base: buf.as_mut_ptr().cast(), len: buf.len() };
    let mut control = [0u64; CONTROL / 8];
    let mut resp = Msghdr {
        name: ptr::null_mut(),
        namelen: 0,
        iov: &mut entrada,
        iovlen: 1,
        control: control.as_mut_ptr().cast(),
        controllen: CONTROL,
        flags: 0,
    };
    let n = loop {
        // SAFETY: `resp` apunta a búferes vivos durante la llamada.
        let n = unsafe { recvmsg(fd, (&mut resp as *mut Msghdr).cast(), MSG_CMSG_CLOEXEC) };
        if n >= 0 || errno() != EINTR {
            break n;
        }
    };
    if n < 0 {
        return None;
    }
    let mut recibido: c_int = -1;
    if resp.controllen >= core::mem::size_of::<Cmsghdr>() + 4 {
        // SAFETY: `control` tiene `CONTROL` bytes alineados a 8 y `controllen` bytes válidos.
        let cm = unsafe { &*(control.as_ptr() as *const Cmsghdr) };
        if cm.level == SOL_SOCKET && cm.tipo == SCM_RIGHTS && cm.len >= core::mem::size_of::<Cmsghdr>() + 4 {
            let bytes: [u8; 8] = control[2].to_le_bytes();
            recibido = alto(i32::from_le_bytes(bytes[..4].try_into().unwrap()));
        }
    }
    let n = n as usize;
    let r = if resp.flags & MSG_TRUNC == 0 { Respuesta::decodificar(&buf[..n]) } else { None };
    match (r, pasado) {
        (Some(_), Some(p)) => *p = recibido,
        (_, _) if recibido >= 0 => {
            // SAFETY: descriptor recibido y no entregado a nadie.
            unsafe { close(recibido) };
        }
        _ => {}
    }
    let r = r?;
    Some((r, &buf[TAM_RESPUESTA..n]))
}

fn recibo(salida_max: u64, grande: bool, pila: &mut [u8; TAM_RESPUESTA + 256]) -> Option<Recibo> {
    if !grande && salida_max <= 256 {
        return Some(Recibo { p: pila.as_mut_ptr(), cap: pila.len(), propio: false });
    }
    let cap = TAM_RESPUESTA + ESTRUCTURA_MAX;
    // SAFETY: reserva propia; se libera en `Drop`.
    let p = unsafe { malloc(cap) }.cast::<u8>();
    if p.is_null() { None } else { Some(Recibo { p, cap, propio: true }) }
}

/// Lee (una vez por proceso, en realidad una vez por `fork` heredado) el registro del dispositivo con `kHello`.
pub(crate) fn registro() -> Result<Registro, i32> {
    {
        let mut st = RGFX.bloquear();
        st.propio();
        if let Some(r) = st.registro {
            return Ok(r);
        }
    }
    let fd = marcar();
    if fd < 0 {
        // SAFETY: formato literal.
        unsafe { logf_(c"    rgfx: <%d> gpu-host no responde en TAHOE_RGFX (errno %d)\n".as_ptr(), getpid(), errno()) };
        return Err(K_IO_RETURN_NOT_READY);
    }
    let pet = Peticion { op: OP_HELLO, salida_max: ESTRUCTURA_MAX as u64, ..Default::default() };
    // `kHello` responde con registro + información del dispositivo (~13 KiB), más que `ESTRUCTURA_MAX` no.
    let cap = TAM_RESPUESTA + (2 << 20);
    // SAFETY: reserva propia, liberada abajo.
    let p = unsafe { malloc(cap) }.cast::<u8>();
    if p.is_null() {
        // SAFETY: descriptor propio.
        unsafe { close(fd) };
        return Err(K_IO_RETURN_NO_MEMORY);
    }
    // SAFETY: `p` tiene `cap` bytes propios.
    let buf = unsafe { slice::from_raw_parts_mut(p, cap) };
    let res = match intercambiar(fd, &pet, &[], buf, None) {
        Some((r, bytes)) if r.resultado == 0 => leer_registro(bytes).map_err(|e| {
            match e {
                // SAFETY: formato literal.
                ErrorRegistro::OtraVersion(v) => unsafe { logf_(c"    rgfx: gpu-host habla la versión %u del protocolo, este núcleo la 3\n".as_ptr(), v) },
                // SAFETY: formato literal.
                _ => unsafe { logf_(c"    rgfx: gpu-host no devolvió un registro de dispositivo válido\n".as_ptr()) },
            }
            K_IO_RETURN_UNSUPPORTED
        }),
        Some((r, _)) => Err(r.resultado),
        None => Err(K_IO_RETURN_NOT_READY),
    };
    // SAFETY: `p` vino de `malloc`; `fd` es propio.
    unsafe {
        free(p.cast());
        close(fd);
    }
    let r = res?;
    let mut st = RGFX.bloquear();
    st.propio();
    st.registro = Some(r);
    Ok(r)
}

/// `IOServiceOpen` de un cliente `'RGFX'`.
pub(crate) fn abrir_rgfx() -> i32 {
    if let Err(e) = registro() {
        return e;
    }
    let mut st = RGFX.bloquear();
    st.propio();
    st.abiertos += 1;
    0
}

/// `IOServiceClose` de un cliente `'RGFX'`: el último de este proceso termina su cliente en el anfitrión.
pub(crate) fn cerrar_rgfx() {
    let mut st = RGFX.bloquear();
    st.propio();
    if st.abiertos > 0 {
        st.abiertos -= 1;
    }
    if st.abiertos > 0 {
        return;
    }
    st.terminar_cliente();
    st.soltar_ventana();
}

/// Una operación que no es un método (`kEventPort`, export, import, unname). El cliente `'RGFX'`
/// de este proceso ya está abierto: el bundle pide el puerto después de crear el dispositivo.
fn pedir_op(op: u32, entrada: &[u64], n_salida: usize, salida: &mut [u64]) -> i32 {
    let pet = match Peticion::operacion(op, entrada, n_salida) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let mut generacion = 0u32;
    let fd = match tomar_conexion(&mut generacion) {
        Ok(fd) => fd,
        Err(e) => return e,
    };
    let mut buf = [0u8; TAM_RESPUESTA];
    let respuesta = intercambiar(fd, &pet, &[], &mut buf, None);
    devolver_conexion(fd, generacion, respuesta.is_some());
    let Some((r, _)) = respuesta else {
        return K_IO_RETURN_ABORTED;
    };
    if r.resultado != 0 {
        return r.resultado;
    }
    for (o, v) in salida.iter_mut().zip(r.salida.iter()).take(n_salida) {
        *o = *v;
    }
    0
}

/// Un nombre nuevo de puerto de evento compartido (`kEventPort`). El anfitrión lo guarda hasta
/// [`soltar_puerto_evento`].
pub(crate) fn abrir_puerto_evento() -> Result<u64, i32> {
    let mut salida = [0u64; 1];
    let r = pedir_op(OP_PUERTO_EVENTO, &[], 1, &mut salida);
    if r != 0 {
        return Err(r);
    }
    if salida[0] == 0 {
        return Err(K_IO_RETURN_NO_MEMORY);
    }
    Ok(salida[0])
}

/// Export del puerto `nombre` (`kEventExport`): el estado que contestó el dispositivo.
pub(crate) fn exportar_evento(nombre: u64, contexto: u64, evento: u64, cola: u64) -> Result<u64, i32> {
    let mut salida = [0u64; 1];
    let r = pedir_op(OP_EXPORTAR_EVENTO, &[nombre, contexto, evento, cola], 1, &mut salida);
    if r != 0 { Err(r) } else { Ok(salida[0]) }
}

/// Import del puerto `nombre` (`kEventImport`): el estado y el valor señalizado.
pub(crate) fn importar_evento(nombre: u64, contexto: u64, evento: u64, cola: u64) -> Result<(u64, u64), i32> {
    let mut salida = [0u64; 2];
    let r = pedir_op(OP_IMPORTAR_EVENTO, &[nombre, contexto, evento, cola], 2, &mut salida);
    if r != 0 { Err(r) } else { Ok((salida[0], salida[1])) }
}

/// Ningún proceso retiene el puerto: el anfitrión suelta el nombre (`kEventUnname`). Va por una conexión propia, porque
/// no es de ningún cliente y quien suelta el último derecho puede no tener uno abierto.
pub(crate) fn soltar_puerto_evento(nombre: u64) {
    let Ok(pet) = Peticion::operacion(OP_SOLTAR_EVENTO, &[nombre], 0) else { return };
    let fd = marcar();
    let mut buf = [0u8; TAM_RESPUESTA];
    if fd < 0 || intercambiar(fd, &pet, &[], &mut buf, None).is_none() {
        // SAFETY: formato literal.
        unsafe { logf_(c"    rgfx: <%d> no pude soltar el puerto de evento %lu en gpu-host\n".as_ptr(), getpid(), nombre) };
    }
    if fd >= 0 {
        // SAFETY: descriptor propio.
        unsafe { close(fd) };
    }
}

/// Una conexión del cliente de este proceso para una llamada (el cliente se abre en la primera). Como en iKernel,
/// marcar y abrir se hace bajo el candado: es rápido (socket local) y evita abrir dos clientes a la vez.
fn tomar_conexion(generacion: &mut u32) -> Result<c_int, i32> {
    let mut st = RGFX.bloquear();
    st.propio();
    if st.abiertos == 0 {
        return Err(K_IO_RETURN_NOT_OPEN);
    }
    *generacion = st.generacion;
    if st.nocupadas == MAX_OCUPADAS {
        return Err(K_IO_RETURN_NOT_READY);
    }
    if st.nlibres > 0 {
        st.nlibres -= 1;
        let fd = st.libres[st.nlibres];
        let i = st.nocupadas;
        st.ocupadas[i] = fd;
        st.nocupadas += 1;
        return Ok(fd);
    }
    // Una conexión nueva: `kOpen` si el proceso aún no tiene cliente, `kAttach` si ya.
    let fd = marcar();
    if fd < 0 {
        // SAFETY: formato literal.
        unsafe { logf_(c"    rgfx: <%d> gpu-host se fue (errno %d)\n".as_ptr(), getpid(), errno()) };
        return Err(K_IO_RETURN_NOT_READY);
    }
    let pet = Peticion {
        op: if st.cliente != 0 { OP_ATTACH } else { OP_OPEN },
        cliente: st.cliente,
        clave: st.clave,
        ..Default::default()
    };
    let mut pila = [0u8; TAM_RESPUESTA + 256];
    let mut region: c_int = -1;
    let resp = intercambiar(fd, &pet, &[], &mut pila, Some(&mut region)).map(|(r, _)| r);
    let ok = match resp {
        Some(r) if r.resultado == 0 && (st.cliente != 0 || region >= 0) => {
            if st.cliente == 0 {
                st.cliente = r.cliente;
                st.clave = r.clave;
            }
            true
        }
        _ => false,
    };
    if !ok {
        // SAFETY: descriptores propios.
        unsafe {
            if region >= 0 {
                close(region);
            }
            close(fd);
        }
        return Err(K_IO_RETURN_NOT_READY);
    }
    if st.region_fd < 0 && region >= 0 {
        st.region_fd = region;
    } else if region >= 0 {
        // SAFETY: descriptor propio (la región ya está abierta).
        unsafe { close(region) };
    }
    let i = st.nocupadas;
    st.ocupadas[i] = fd;
    st.nocupadas += 1;
    Ok(fd)
}

fn devolver_conexion(fd: c_int, generacion: u32, buena: bool) {
    let mut st = RGFX.bloquear();
    st.quitar_ocupada(fd);
    if buena && generacion == st.generacion && st.nlibres < MAX_LIBRES {
        let i = st.nlibres;
        st.libres[i] = fd;
        st.nlibres += 1;
    } else {
        // SAFETY: descriptor propio.
        unsafe { close(fd) };
    }
}

/// Una llamada del cliente `'RGFX'`: la reenvía tal cual al anfitrión y aplica sus efectos en este proceso
/// (la ventana al abrir el contexto, los bloques de la región que el anfitrión entrega o se liberan).
///
/// `salida` recibe `n_salida` escalares; `destino` recibe la estructura de salida (como mucho `salida_max` bytes).
pub(crate) fn llamar(
    selector: u32,
    entrada: &[u64],
    estructura: &[u8],
    salida_max: u64,
    salida: &mut [u64; ESCALARES],
    n_salida: usize,
    destino: &mut dyn FnMut(&[u8]) -> Result<(), i32>,
) -> i32 {
    let pet = match Peticion::metodo(selector, entrada, n_salida, estructura.len(), salida_max) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let registro = match registro() {
        Ok(r) => r,
        Err(e) => return e,
    };
    if selector == SEL_LIBERAR && entrada.len() == 1 {
        // El bloque sale del proceso antes de que el anfitrión sepa que se liberó.
        let mut st = RGFX.bloquear();
        if let Some(tam) = st.bloques.quitar(entrada[0]) {
            if st.ventana != 0 {
                // SAFETY: el bloque está dentro de la ventana propia; se vuelve a dejar sin acceso.
                unsafe {
                    mmap(
                        (st.ventana + entrada[0]) as usize as *mut u8,
                        tam as usize,
                        PROT_NONE,
                        MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE | MAP_FIXED,
                        -1,
                        0,
                    )
                };
            }
        }
    }
    let mut generacion = 0u32;
    let fd = match tomar_conexion(&mut generacion) {
        Ok(fd) => fd,
        Err(e) => return e,
    };
    let mut pila = [0u8; TAM_RESPUESTA + 256];
    let Some(rec) = recibo(salida_max, false, &mut pila) else {
        devolver_conexion(fd, generacion, true);
        return K_IO_RETURN_NO_MEMORY;
    };
    // SAFETY: `rec.p` tiene `rec.cap` bytes propios durante esta función.
    let buf = unsafe { slice::from_raw_parts_mut(rec.p, rec.cap) };
    let respuesta = intercambiar(fd, &pet, estructura, buf, None);
    devolver_conexion(fd, generacion, respuesta.is_some());
    let Some((r, bytes)) = respuesta else {
        // El cliente terminó bajo la llamada (su cierre aquí, o el fin del anfitrión).
        return if selector == SEL_ESPERAR_FINALIZADOS { K_IO_RETURN_NOT_OPEN } else { K_IO_RETURN_ABORTED };
    };
    for (o, v) in salida.iter_mut().zip(r.salida.iter()).take(n_salida) {
        *o = *v;
    }
    let n = bytes.len().min(salida_max as usize);
    if r.resultado != 0 {
        return r.resultado;
    }
    if n > 0 {
        if let Err(e) = destino(&bytes[..n]) {
            return e;
        }
    }
    if selector != SEL_ABRIR_CONTEXTO && r.bloque_tam == 0 {
        return 0;
    }
    let mut st = RGFX.bloquear();
    if generacion != st.generacion {
        return K_IO_RETURN_NOT_OPEN;
    }
    if selector == SEL_ABRIR_CONTEXTO {
        // La ventana: `tam_region` bytes de direcciones de este proceso, sin nada mapeado aún.
        if st.ventana == 0 {
            // SAFETY: reserva anónima sin acceso; no toca memoria existente.
            let v = unsafe {
                mmap(ptr::null_mut(), registro.tam_region as usize, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0)
            };
            if v == MAP_FAILED {
                return K_IO_RETURN_NO_MEMORY;
            }
            st.ventana = v as usize as u64;
        }
        if n_salida > 4 {
            salida[3] = st.ventana;
            salida[4] = registro.tam_region;
        }
    }
    if r.bloque_tam != 0 {
        if st.ventana == 0 || st.region_fd < 0 || !bloque_valido(r.bloque_desp, r.bloque_tam, registro.tam_region) {
            // SAFETY: formato literal.
            unsafe { logf_(c"    rgfx: bloque de la región fuera de la ventana (0x%llx, %llu bytes)\n".as_ptr(), r.bloque_desp, r.bloque_tam) };
            return K_IO_RETURN_BAD_ARGUMENT;
        }
        // SAFETY: el bloque cae dentro de la ventana reservada (comprobado arriba) y `region_fd` es la región.
        let m = unsafe {
            mmap(
                (st.ventana + r.bloque_desp) as usize as *mut u8,
                r.bloque_tam as usize,
                PROT_RW,
                MAP_SHARED | MAP_FIXED,
                st.region_fd,
                r.bloque_desp as i64,
            )
        };
        if m == MAP_FAILED {
            // SAFETY: formato literal.
            unsafe { logf_(c"    rgfx: no se pudo mapear el bloque 0x%llx (errno %d)\n".as_ptr(), r.bloque_desp, errno()) };
            return K_IO_RETURN_NO_MEMORY;
        }
        if !st.bloques.poner(r.bloque_desp, r.bloque_tam) {
            // SAFETY: formato literal.
            unsafe { logf_(c"    rgfx: tabla de bloques llena; el bloque 0x%llx no se desmapeará al liberarlo\n".as_ptr(), r.bloque_desp) };
        }
    }
    0
}

/// Tras `fork`, en el hijo (un único hilo vivo): el candado puede haber quedado tomado por otro hilo del padre.
pub(crate) fn tras_fork_hijo() {
    // SAFETY: se llama justo después de `fork` en el hijo, con un único hilo vivo.
    unsafe { RGFX.reiniciar_tras_fork() };
    RGFX.bloquear().propio();
}

#[cfg(test)]
mod pruebas {
    //! Prueba contra un `gpu-host` real (Linux, Vulkan): solo corre si `RGFX_PRUEBA_SOCK` nombra su socket.
    //! `rgfx/probar-host.sh` la lanza con lavapipe.
    use super::*;
    use crate::rgfx::{OP_METHOD, SEL_ABRIR_CONTEXTO};
    use std::vec;

    fn conectar(ruta: &str) -> c_int {
        let mut dir = SockaddrUn { familia: AF_UNIX as u16, ruta: [0; 108] };
        let len = direccion_unix(ruta.as_bytes(), &mut dir.ruta).unwrap();
        // SAFETY: llamadas de libc con búferes propios.
        unsafe {
            let fd = socket(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0);
            assert!(fd >= 0);
            assert_eq!(connect(fd, (&dir as *const SockaddrUn).cast(), len as u32), 0);
            fd
        }
    }

    #[test]
    fn contra_gpu_host() {
        let Ok(ruta) = std::env::var("RGFX_PRUEBA_SOCK") else { return };
        let mut buf = vec![0u8; TAM_RESPUESTA + (2 << 20)];

        let fd = conectar(&ruta);
        let hola = Peticion { op: OP_HELLO, salida_max: ESTRUCTURA_MAX as u64, ..Default::default() };
        let (r, bytes) = intercambiar(fd, &hola, &[], &mut buf, None).expect("kHello");
        assert_eq!(r.resultado, 0);
        let reg = leer_registro(bytes).expect("registro");
        // SAFETY: descriptor propio.
        unsafe { close(fd) };

        // El cliente: `kOpen` trae la región por SCM_RIGHTS; una segunda conexión se une con `kAttach`.
        let a = conectar(&ruta);
        let mut region = -1;
        let (r, _) = intercambiar(a, &Peticion { op: OP_OPEN, ..Default::default() }, &[], &mut buf, Some(&mut region)).expect("kOpen");
        assert_eq!(r.resultado, 0);
        assert!(region >= FD_INTERNAL_BASE, "la región llega y se mueve al rango interno");
        let b = conectar(&ruta);
        let unir = Peticion { op: OP_ATTACH, cliente: r.cliente, clave: r.clave, ..Default::default() };
        let (r2, _) = intercambiar(b, &unir, &[], &mut buf, None).expect("kAttach");
        assert_eq!(r2.resultado, 0);

        // Funciones (selector 3, tres salidas) por la segunda conexión.
        let p = Peticion::metodo(3, &[], 3, 0, 0).unwrap();
        let (r, _) = intercambiar(b, &p, &[], &mut buf, None).expect("features");
        assert_eq!(r.resultado, 0);
        assert_eq!(r.salida[2], 1, "mapa de selectores 1");

        // Información del dispositivo (0x10b) a su tamaño exacto.
        let p = Peticion::metodo(0x10b, &[], 0, 0, u64::from(reg.tam_info)).unwrap();
        let (r, info) = intercambiar(a, &p, &[], &mut buf, None).expect("device info");
        assert_eq!(r.resultado, 0);
        assert_eq!(info.len(), reg.tam_info as usize);

        // Abrir un contexto: el anfitrión entrega el primer bloque de la región; se mapea como lo hace `llamar`.
        let p = Peticion { op: OP_METHOD, ..Peticion::metodo(SEL_ABRIR_CONTEXTO, &[], 5, 0, 0).unwrap() };
        let (r, _) = intercambiar(a, &p, &[], &mut buf, None).expect("open context");
        assert_eq!(r.resultado, 0, "open context 0x{:x}", r.resultado);
        // SAFETY: reserva y mapeo propios dentro de la prueba.
        unsafe {
            let v = mmap(ptr::null_mut(), reg.tam_region as usize, PROT_NONE, MAP_PRIVATE | MAP_ANONYMOUS | MAP_NORESERVE, -1, 0);
            assert_ne!(v, MAP_FAILED);
            if r.bloque_tam != 0 {
                assert!(bloque_valido(r.bloque_desp, r.bloque_tam, reg.tam_region));
                let m = mmap(v.add(r.bloque_desp as usize), r.bloque_tam as usize, PROT_RW, MAP_SHARED | MAP_FIXED, region, r.bloque_desp as i64);
                assert_ne!(m, MAP_FAILED);
                // La memoria es la del anfitrión: se puede leer y escribir.
                let x = m.read_volatile();
                m.write_volatile(x);
            }
            std::println!(
                "gpu-host: región {} MiB, contexto {} (objetos 0x{:x}, GPU 0x{:x}), bloque 0x{:x}+{}",
                reg.tam_region >> 20, r.salida[0], r.salida[1], r.salida[2], r.bloque_desp, r.bloque_tam
            );
            // Un bloque de 64 KiB (selector 0x101: tamaño, alineación): llega mapeable y lo escrito aquí lo ve el
            // anfitrión por la misma memoria (es el truco de memoria compartida sin copias).
            let p = Peticion::metodo(0x101, &[65536, 4096], 1, 0, 0).unwrap();
            let (r, _) = intercambiar(a, &p, &[], &mut buf, None).expect("alloc");
            assert_eq!(r.resultado, 0, "alloc 0x{:x}", r.resultado);
            assert!(bloque_valido(r.bloque_desp, r.bloque_tam, reg.tam_region), "bloque 0x{:x}+{}", r.bloque_desp, r.bloque_tam);
            assert_eq!(r.salida[0], r.bloque_desp);
            let m = mmap(v.add(r.bloque_desp as usize), r.bloque_tam as usize, PROT_RW, MAP_SHARED | MAP_FIXED, region, r.bloque_desp as i64);
            assert_ne!(m, MAP_FAILED);
            m.write_volatile(0x5a);
            let otra = mmap(ptr::null_mut(), 4096, PROT_RW, MAP_SHARED, region, r.bloque_desp as i64);
            assert_eq!(otra.read_volatile(), 0x5a, "la misma página de la región");
            munmap(otra.cast(), 4096);
            std::println!("gpu-host: bloque 0x{:x}+{} mapeado y compartido", r.bloque_desp, r.bloque_tam);
            let p = Peticion::metodo(SEL_LIBERAR, &[r.bloque_desp], 0, 0, 0).unwrap();
            let (r, _) = intercambiar(a, &p, &[], &mut buf, None).expect("free");
            assert_eq!(r.resultado, 0);
            munmap(v.cast(), reg.tam_region as usize);
            close(region);
            close(a);
            close(b);
        }
    }
}
