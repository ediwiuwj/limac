//! Las clases de Metal del driver (MTLCommandQueue, MTLBuffer, MTLLibrary, MTLFunction, MTLComputePipelineState,
//! MTLCommandBuffer y los encoders), creadas en tiempo de ejecución con el runtime de Objective-C. Cada objeto guarda su
//! estado de Rust en una variable de instancia (`_tahoe`, un puntero a una caja) que se suelta en dealloc.
//!
//! El trabajo de verdad lo hace el servidor de GPU de Linux (canal.rs): los buffers son memoria compartida en /dev/shm
//! que él importa sin copias, las bibliotecas y pipelines se traducen allí (AIR → SPIR-V) y cada command buffer se manda
//! entero en commit.

use std::any::Any;
use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicPtr, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::ThreadId;

use crate::canal::{self, protocolo};
use crate::objc::{self, Class, Id, Imp, Sel};
use crate::registro;
use protocolo::{clase, orden, tipo, Escritor, Lector};

#[link(name = "objc")]
extern "C" {
    fn class_addIvar(cls: Class, name: *const c_char, size: usize, alignment: u8, types: *const c_char) -> objc::Bool;
    fn class_getInstanceVariable(cls: Class, name: *const c_char) -> *mut c_void;
    fn ivar_getOffset(ivar: *mut c_void) -> isize;
}

extern "C" {
    fn mmap(addr: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, off: i64) -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> c_int;
    fn _Block_copy(b: *const c_void) -> *mut c_void;
    fn _Block_release(b: *const c_void);
    fn dispatch_data_create_map(data: Id, buffer: *mut *const c_void, size: *mut usize) -> Id;
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MTLSize {
    pub w: u64,
    pub h: u64,
    pub d: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NSRange {
    pub loc: u64,
    pub len: u64,
}

/// Una clase creada aquí y dónde guarda su estado.
pub struct Clase {
    pub cls: Class,
    off: isize,
}

// SAFETY: las clases del runtime de Objective-C son globales e inmutables una vez registradas.
unsafe impl Send for Clase {}
unsafe impl Sync for Clase {}

pub struct Clases {
    pub cola: Clase,
    pub buffer: Clase,
    pub heap: Clase,
    pub biblioteca: Clase,
    pub funcion: Clase,
    pub pipeline: Clase,
    pub cb: Clase,
    pub computo: Clase,
    pub blit: Clase,
}

static CLASES: OnceLock<Clases> = OnceLock::new();
/// Todas las clases creadas aquí (para encontrar el estado de un objeto por su clase).
static TODAS: std::sync::Mutex<Vec<(usize, isize)>> = std::sync::Mutex::new(Vec::new());

fn desplazamiento(cls: Class) -> Option<isize> {
    TODAS.lock().ok()?.iter().find(|(c, _)| *c == cls as usize).map(|x| x.1)
}
/// El MTLDevice del proceso (sin retener: vive lo que el proceso).
pub static DISPOSITIVO: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
static IDS: AtomicU32 = AtomicU32::new(1);

pub(crate) fn nuevo_id() -> u32 {
    IDS.fetch_add(1, Ordering::Relaxed)
}

pub fn clases() -> &'static Clases {
    CLASES.get().expect("clases sin registrar")
}

pub type Metodo = (&'static str, Imp, &'static str);

/// Crea y registra una clase hija de NSObject con esos protocolos y métodos (más dealloc y el registro de lo que no
/// tiene).
pub fn nueva_clase(nombre: &str, protocolos: &[&str], metodos: &[Metodo]) -> Clase {
    nueva_clase_hija("NSObject", nombre, protocolos, metodos)
}

/// Crea y registra una clase hija de `madre` (o NSObject si no existe) con esos protocolos y métodos.
pub fn nueva_clase_hija(madre: &str, nombre: &str, protocolos: &[&str], metodos: &[Metodo]) -> Clase {
    let c = std::ffi::CString::new(nombre).unwrap();
    // SAFETY: clase nueva con `madre` (o NSObject) de superclase; los métodos llevan sus firmas.
    unsafe {
        let m = objc::clase(madre);
        let sup = if m.is_null() { objc::clase("NSObject") } else { m };
        let cls = objc::objc_allocateClassPair(sup, c.as_ptr(), 0);
        class_addIvar(cls, c"_tahoe".as_ptr(), 8, 3, c"^v".as_ptr());
        for p in protocolos {
            let pc = std::ffi::CString::new(*p).unwrap();
            let pr = objc::objc_getProtocol(pc.as_ptr());
            if !pr.is_null() {
                objc::class_addProtocol(cls, pr);
            }
        }
        for (s, imp, t) in metodos {
            objc::metodo(cls, s, *imp, t);
        }
        objc::metodo(cls, "dealloc", dealloc as *const c_void, "v@:");
        objc::metodo(cls, "methodSignatureForSelector:", firma as *const c_void, "@@::");
        objc::metodo(cls, "forwardInvocation:", reenviar as *const c_void, "v@:@");
        objc::objc_registerClassPair(cls);
        let off = ivar_getOffset(class_getInstanceVariable(cls, c"_tahoe".as_ptr()));
        if let Ok(mut t) = TODAS.lock() {
            t.push((cls as usize, off));
        }
        Clase { cls, off }
    }
}

/// Objeto nuevo (+1, como los new*) con su estado.
pub fn crear<T: Any>(c: &Clase, estado: T) -> Id {
    let caja: Box<Box<dyn Any>> = Box::new(Box::new(estado));
    // SAFETY: alloc/init de NSObject; el ivar _tahoe es de 8 bytes en `off`.
    unsafe {
        let o: Id = objc::m0(objc::m0::<Id>(c.cls, "alloc"), "init");
        *(o.cast::<u8>().offset(c.off) as *mut *mut Box<dyn Any>) = Box::into_raw(caja);
        o
    }
}

/// El estado de Rust de un objeto de estas clases (None si es de otra clase o ya se soltó).
pub fn estado<T: Any>(o: Id) -> Option<&'static mut T> {
    if o.is_null() {
        return None;
    }
    // SAFETY: si la clase es una de las nuestras, el ivar está en su desplazamiento.
    unsafe {
        let off = desplazamiento(objc::object_getClass(o))?;
        let p = *(o.cast::<u8>().offset(off) as *mut *mut Box<dyn Any>);
        if p.is_null() {
            return None;
        }
        (*p).downcast_mut::<T>()
    }
}

extern "C-unwind" fn dealloc(this: Id, cmd: Sel) {
    // SAFETY: objeto de una de nuestras clases; super dealloc es el de NSObject.
    unsafe {
        if let Some(off) = desplazamiento(objc::object_getClass(this)) {
            let pp = this.cast::<u8>().offset(off) as *mut *mut Box<dyn Any>;
            if !(*pp).is_null() {
                drop(Box::from_raw(*pp));
                *pp = std::ptr::null_mut();
            }
        }
        objc::super0::<()>(this, objc::clase("NSObject"), cmd);
    }
}

extern "C-unwind" fn firma(this: Id, cmd: Sel, s: Sel) -> Id {
    // SAFETY: NSObject implementa methodSignatureForSelector:.
    unsafe {
        let r: Id = objc::super1(this, objc::clase("NSObject"), cmd, s);
        if !r.is_null() {
            return r;
        }
        objc::m1(objc::clase("NSMethodSignature"), "signatureWithObjCTypes:", c"@@:".as_ptr())
    }
}

extern "C-unwind" fn reenviar(this: Id, _cmd: Sel, inv: Id) {
    // SAFETY: inv es un NSInvocation.
    let s: Sel = unsafe { objc::m0(inv, "selector") };
    registro(&format!("sin implementar: -[{} {}]", objc::nombre_clase(objc::clase_de(this)), objc::nombre_sel(s)));
}

pub(crate) fn retener(o: Id) -> Id {
    if o.is_null() {
        return o;
    }
    // SAFETY: objeto de Objective-C.
    unsafe { objc::m0(o, "retain") }
}

pub(crate) fn soltar(o: Id) {
    if !o.is_null() {
        // SAFETY: objeto retenido antes.
        unsafe { objc::m0::<()>(o, "release") }
    }
}

/// NSError con un mensaje, en un parámetro de salida `NSError**` (si lo hay).
pub(crate) fn limpiar_error(salida: *mut Id) {
    if !salida.is_null() {
        // SAFETY: parámetro NSError** de salida.
        unsafe { *salida = std::ptr::null_mut() };
    }
}

pub(crate) fn poner_error(salida: *mut Id, msg: &str) {
    registro(&format!("error: {msg}"));
    if salida.is_null() {
        return;
    }
    // SAFETY: NSError/NSDictionary de Foundation; salida apunta a un Id.
    unsafe {
        let info: Id = objc::m2(objc::clase("NSDictionary"), "dictionaryWithObject:forKey:", objc::nsstring(msg), objc::nsstring("NSLocalizedDescription"));
        let e: Id = objc::m3(objc::clase("NSError"), "errorWithDomain:code:userInfo:", objc::nsstring("TahoeMetal"), 1i64, info);
        *salida = e;
    }
}

pub(crate) fn pedir(t: u32, cuerpo: &[u8]) -> Result<Vec<u8>, String> {
    let g = canal::gpu_ya().ok_or("sin servidor de GPU")?;
    let mut c = g.canal.lock().map_err(|_| "canal envenenado")?;
    c.pedir(t, cuerpo).map_err(|e| e.to_string())
}

pub(crate) fn liberar_en_servidor(cl: u32, id: u32) {
    let mut e = Escritor::default();
    e.u32(cl).u32(id);
    let _ = pedir(tipo::LIBERAR, &e.0);
}

pub(crate) extern "C-unwind" fn dispositivo(_this: Id, _cmd: Sel) -> Id {
    DISPOSITIVO.load(Ordering::Relaxed)
}

/// label y setLabel: comunes (el estado lleva `etiqueta`).
pub(crate) trait ConEtiqueta {
    fn etiqueta(&mut self) -> &mut Id;
}
macro_rules! etiqueta_de {
    ($t:ty) => {
        impl ConEtiqueta for $t {
            fn etiqueta(&mut self) -> &mut Id {
                &mut self.etiqueta
            }
        }
    };
}

pub(crate) extern "C-unwind" fn etiqueta<T: ConEtiqueta + Any>(this: Id, _cmd: Sel) -> Id {
    estado::<T>(this).map(|e| *e.etiqueta()).unwrap_or(std::ptr::null_mut())
}

pub(crate) extern "C-unwind" fn poner_etiqueta<T: ConEtiqueta + Any>(this: Id, _cmd: Sel, l: Id) {
    if let Some(e) = estado::<T>(this) {
        let viejo = *e.etiqueta();
        // SAFETY: copia de un NSString.
        *e.etiqueta() = if l.is_null() { l } else { unsafe { objc::m0(l, "copy") } };
        soltar(viejo);
    }
}

pub(crate) extern "C-unwind" fn nada(_this: Id, _cmd: Sel) {}
pub(crate) extern "C-unwind" fn nada1(_this: Id, _cmd: Sel, _a: Id) {}
pub(crate) extern "C-unwind" fn nada_u(_this: Id, _cmd: Sel, _x: u64) {}

// ------------------------------------------------------------------ cola

pub struct Cola {
    prio: u64,
    bg_prio: u64,
    etiqueta: Id,
    /// addResidencySet(s): (retenidos)
    pub(crate) conjuntos: Vec<Id>,
}
etiqueta_de!(Cola);

impl Drop for Cola {
    fn drop(&mut self) {
        for o in self.conjuntos.drain(..) {
            soltar(o);
        }
        soltar(self.etiqueta);
    }
}

pub fn nueva_cola() -> Id {
    crear(&clases().cola, Cola { prio: 2, bg_prio: 2, etiqueta: std::ptr::null_mut(), conjuntos: Vec::new() })
}

extern "C-unwind" fn cola_get_prio(this: Id, _cmd: Sel) -> u64 {
    estado::<Cola>(this).map(|c| c.prio).unwrap_or(2)
}
extern "C-unwind" fn cola_set_prio(this: Id, _cmd: Sel, p: u64) -> objc::Bool {
    if let Some(c) = estado::<Cola>(this) {
        c.prio = p;
    }
    1
}
extern "C-unwind" fn cola_set_prio_off(this: Id, _cmd: Sel, p: u64, _off: u16) -> objc::Bool {
    if let Some(c) = estado::<Cola>(this) {
        c.prio = p;
    }
    1
}
extern "C-unwind" fn cola_get_bg_prio(this: Id, _cmd: Sel) -> u64 {
    estado::<Cola>(this).map(|c| c.bg_prio).unwrap_or(2)
}
extern "C-unwind" fn cola_set_bg_prio(this: Id, _cmd: Sel, p: u64) -> objc::Bool {
    if let Some(c) = estado::<Cola>(this) {
        c.bg_prio = p;
    }
    1
}
extern "C-unwind" fn cola_set_bg_prio_off(this: Id, _cmd: Sel, p: u64, _off: u16) -> objc::Bool {
    if let Some(c) = estado::<Cola>(this) {
        c.bg_prio = p;
    }
    1
}

extern "C-unwind" fn cola_command_buffer(this: Id, _cmd: Sel) -> Id {
    let cb = crear(&clases().cb, CommandBuffer { cola: retener(this), ordenes: Escritor::default(), retenidos: Vec::new(), escritos: Vec::new(), al_acabar: Vec::new(), al_programar: Vec::new(), handlers_listos: None, estado: 0, error: std::ptr::null_mut(), etiqueta: std::ptr::null_mut(), diccionario: std::ptr::null_mut(), senales: Vec::new(), esperas: Vec::new(), conjuntos: Vec::new() });
    // command buffer autoliberado, como en Metal
    // SAFETY: objeto recién creado.
    unsafe { objc::m0(cb, "autorelease") }
}

// ------------------------------------------------------------------ buffer

pub struct Buffer {
    pub id: u32,
    pub ptr: *mut u8,
    pub len: usize,
    proyectado: usize,
    opciones: u64,
    purgeable: u64,
    externo: Option<(*mut c_void, *mut c_void)>,
    etiqueta: Id,
    /// el heap del que sale (o nada), con su sitio en él; al soltarse el buffer, se descuenta del heap
    pub(crate) en_heap: Option<crate::memoria::EnHeap>,
}
etiqueta_de!(Buffer);

impl Drop for Buffer {
    fn drop(&mut self) {
        crate::memoria::descontar(self.proyectado as u64);
        liberar_en_servidor(clase::BUFFER, self.id);
        // SAFETY: proyección hecha en nuevo_buffer.
        unsafe { munmap(self.ptr.cast(), self.proyectado) };
        if let Some((orig, dealloc)) = self.externo.take() {
            if !dealloc.is_null() {
                // SAFETY: bloque deallocator `void (^)(void *, NSUInteger)` copiado con _Block_copy.
                unsafe {
                    let invoke: extern "C-unwind" fn(*mut c_void, *mut c_void, usize) =
                        std::mem::transmute(*(dealloc.cast::<u8>().add(16) as *const *const c_void));
                    invoke(dealloc, orig, self.len);
                    _Block_release(dealloc);
                }
            }
        }
        soltar(self.etiqueta);
    }
}

pub(crate) fn sincronizar_buffer(b: &Buffer) {
    if let Some((orig, _)) = b.externo {
        if !orig.is_null() && b.len > 0 {
            // SAFETY: memoria proporcionada por newBufferWithBytesNoCopy: válida hasta dealloc.
            unsafe { std::ptr::copy_nonoverlapping(orig.cast::<u8>(), b.ptr, b.len) };
        }
    }
}

/// MTLBuffer: memoria compartida con el servidor de GPU (archivo en /dev/shm, que se borra en cuanto él lo abre).
pub fn nuevo_buffer(len: usize, opciones: u64, datos: Option<&[u8]>) -> Result<Id, String> {
    let id = nuevo_id();
    let proyectado = len.next_multiple_of(4096).max(4096);
    let ruta = format!("/dev/shm/tahoe-mtl-{}-{id}", std::process::id());
    let f = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&ruta).map_err(|e| format!("{ruta}: {e}"))?;
    f.set_len(proyectado as u64).map_err(|e| e.to_string())?;
    use std::os::fd::AsRawFd;
    // SAFETY: proyección compartida de un archivo propio (macOS: PROT_READ|PROT_WRITE = 3, MAP_SHARED = 1).
    let p = unsafe { mmap(std::ptr::null_mut(), proyectado, 3, 1, f.as_raw_fd(), 0) };
    drop(f);
    if p.is_null() || p as isize == -1 {
        let _ = std::fs::remove_file(&ruta);
        return Err("mmap del buffer".into());
    }
    let ptr = p.cast::<u8>();
    if let Some(d) = datos {
        // SAFETY: proyección de al menos len bytes.
        unsafe { std::ptr::copy_nonoverlapping(d.as_ptr(), ptr, d.len().min(len)) };
    }
    let mut e = Escritor::default();
    e.u32(id).u64(proyectado as u64).texto(&ruta);
    let r = pedir(tipo::BUFFER, &e.0);
    let _ = std::fs::remove_file(&ruta);
    if let Err(er) = r {
        // SAFETY: proyección de arriba.
        unsafe { munmap(p, proyectado) };
        return Err(er);
    }
    crate::memoria::contar(proyectado as u64);
    Ok(crear(&clases().buffer, Buffer { id, ptr, len, proyectado, opciones, purgeable: 2, externo: None, etiqueta: std::ptr::null_mut(), en_heap: None }))
}

pub fn nuevo_buffer_sin_copia(orig: *mut c_void, len: usize, opciones: u64, dealloc: *mut c_void) -> Result<Id, String> {
    let datos = if orig.is_null() || len == 0 {
        None
    } else {
        // SAFETY: Metal garantiza len bytes en orig.
        Some(unsafe { std::slice::from_raw_parts(orig.cast::<u8>(), len) })
    };
    let obj = nuevo_buffer(len, opciones, datos)?;
    if let Some(b) = estado::<Buffer>(obj) {
        let copia_bloque = if dealloc.is_null() {
            std::ptr::null_mut()
        } else {
            // SAFETY: bloque deallocator pasado por el llamante.
            unsafe { _Block_copy(dealloc) }
        };
        b.externo = Some((orig, copia_bloque));
    }
    Ok(obj)
}

extern "C-unwind" fn buffer_contents(this: Id, _cmd: Sel) -> *mut u8 {
    estado::<Buffer>(this).map(|b| b.ptr).unwrap_or(std::ptr::null_mut())
}
extern "C-unwind" fn buffer_length(this: Id, _cmd: Sel) -> u64 {
    estado::<Buffer>(this).map(|b| b.len as u64).unwrap_or(0)
}
extern "C-unwind" fn buffer_allocated(this: Id, _cmd: Sel) -> u64 {
    estado::<Buffer>(this).map(|b| b.proyectado as u64).unwrap_or(0)
}
/// Dirección de GPU: `número << 32` (desplazamiento 0), lo que entiende el servidor en un argument buffer (ver
/// `argumentos`); el programa le suma desplazamientos.
extern "C-unwind" fn buffer_gpu_address(this: Id, _cmd: Sel) -> u64 {
    estado::<Buffer>(this).map(|b| (b.id as u64) << 32).unwrap_or(0)
}
extern "C-unwind" fn buffer_opciones(this: Id, _cmd: Sel) -> u64 {
    estado::<Buffer>(this).map(|b| b.opciones).unwrap_or(0)
}
extern "C-unwind" fn buffer_storage(this: Id, _cmd: Sel) -> u64 {
    estado::<Buffer>(this).map(|b| (b.opciones >> 4) & 0xf).unwrap_or(0)
}
extern "C-unwind" fn buffer_cache(this: Id, _cmd: Sel) -> u64 {
    estado::<Buffer>(this).map(|b| b.opciones & 0xf).unwrap_or(0)
}
extern "C-unwind" fn buffer_hazard(this: Id, _cmd: Sel) -> u64 {
    estado::<Buffer>(this).map(|b| (b.opciones >> 8) & 0x3).unwrap_or(0)
}
extern "C-unwind" fn buffer_purgeable(this: Id, _cmd: Sel, state: u64) -> u64 {
    let Some(b) = estado::<Buffer>(this) else { return 2 };
    let prev = b.purgeable;
    if state != 1 {
        b.purgeable = if state == 4 { 4 } else { state.max(2) };
    }
    prev
}
extern "C-unwind" fn buffer_modificado(_this: Id, _cmd: Sel, _r: NSRange) {}

// ------------------------------------------------------------------ heap

pub struct Heap {
    pub(crate) tam: u64,
    storage: u64,
    cache: u64,
    hazard: u64,
    pub(crate) tipo: u64,
    purgeable: u64,
    etiqueta: Id,
    /// lo ocupado (los recursos pueden soltarse en otro hilo)
    pub(crate) cuenta: std::sync::Mutex<crate::memoria_logica::Cuenta>,
}
etiqueta_de!(Heap);

impl Drop for Heap {
    fn drop(&mut self) {
        soltar(self.etiqueta);
    }
}

pub fn nuevo_heap(desc: Id) -> Id {
    if desc.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: desc es un MTLHeapDescriptor.
    let (tam, storage, cache, hazard, tipo): (u64, u64, u64, u64, u64) = unsafe {
        (
            objc::m0(desc, "size"),
            objc::m0(desc, "storageMode"),
            objc::m0(desc, "cpuCacheMode"),
            objc::m0(desc, "hazardTrackingMode"),
            objc::m0(desc, "type"),
        )
    };
    let tam = tam.max(4096);
    crear(&clases().heap, Heap { tam, storage, cache, hazard, tipo, purgeable: 2, etiqueta: std::ptr::null_mut(), cuenta: std::sync::Mutex::new(crate::memoria_logica::Cuenta::nueva(tam)) })
}

extern "C-unwind" fn heap_size(this: Id, _cmd: Sel) -> u64 {
    estado::<Heap>(this).map(|h| h.tam).unwrap_or(0)
}
extern "C-unwind" fn heap_storage(this: Id, _cmd: Sel) -> u64 {
    estado::<Heap>(this).map(|h| h.storage).unwrap_or(0)
}
extern "C-unwind" fn heap_cache(this: Id, _cmd: Sel) -> u64 {
    estado::<Heap>(this).map(|h| h.cache).unwrap_or(0)
}
extern "C-unwind" fn heap_hazard(this: Id, _cmd: Sel) -> u64 {
    estado::<Heap>(this).map(|h| h.hazard).unwrap_or(0)
}
extern "C-unwind" fn heap_opciones(this: Id, _cmd: Sel) -> u64 {
    estado::<Heap>(this)
        .map(|h| (h.cache & 0xf) | ((h.storage & 0xf) << 4) | ((h.hazard & 0x3) << 8))
        .unwrap_or(0)
}
extern "C-unwind" fn heap_tipo(this: Id, _cmd: Sel) -> u64 {
    estado::<Heap>(this).map(|h| h.tipo).unwrap_or(0)
}
extern "C-unwind" fn heap_purgeable(this: Id, _cmd: Sel, state: u64) -> u64 {
    let Some(h) = estado::<Heap>(this) else { return 2 };
    let prev = h.purgeable;
    if state != 1 {
        h.purgeable = if state == 4 { 4 } else { state.max(2) };
    }
    prev
}
extern "C-unwind" fn heap_protection_options(_this: Id, _cmd: Sel) -> u64 {
    0
}

// ------------------------------------------------------------------ biblioteca y funciones

pub struct Biblioteca {
    pub(crate) id: u32,
    nombres: Vec<String>,
    etiqueta: Id,
}
etiqueta_de!(Biblioteca);

impl Drop for Biblioteca {
    fn drop(&mut self) {
        liberar_en_servidor(clase::BIBLIOTECA, self.id);
        soltar(self.etiqueta);
    }
}

pub fn nueva_biblioteca(datos: &[u8], error: *mut Id) -> Id {
    limpiar_error(error);
    let id = nuevo_id();
    let mut e = Escritor::default();
    e.u32(id).bytes(datos);
    match pedir(tipo::BIBLIOTECA, &e.0) {
        Ok(r) => {
            let mut l = Lector::new(&r);
            let n = l.u32().unwrap_or(0);
            let nombres = (0..n).filter_map(|_| l.texto().ok()).collect();
            crear(&clases().biblioteca, Biblioteca { id, nombres, etiqueta: std::ptr::null_mut() })
        }
        Err(er) => {
            poner_error(error, &format!("biblioteca: {er}"));
            std::ptr::null_mut()
        }
    }
}

/// Argumento de un nodo stitched: `(clase, a, b, c)`:
/// - `0`: `MTLFunctionStitchingInputNode` (`a = argumentIndex`)
/// - `1`: `MTLFunctionStitchingFunctionNode` (`a = node_idx`)
/// - `2`: `MTLFunctionStitchingInputBufferAddress` (`a = bindIndex`, `b = byteOffset`, `c = dereference`)
/// - `3`: `MTLFunctionStitchingInputTexture` (`a = bindIndex`)
/// - `4`: `MTLFunctionStitchingInputSampler` (`a = bindIndex`)
/// - `5`: `MTLFunctionStitchingBuiltinThreadPositionInGrid`
type ArgStitched = (u32, u32, u32, u32);
/// Nodo en orden topológico: `(tipo_nodo, nombre, args)` donde `tipo_nodo`: 0 = FunctionNode, 1 = EarlyReturnNode.
type NodoStitchedSer = (u32, String, Vec<ArgStitched>);

unsafe fn visitar_nodo_stitched(
    nodo: Id,
    visitados: &mut std::collections::HashMap<usize, u32>,
    nodos: &mut Vec<NodoStitchedSer>,
) -> Option<ArgStitched> {
    if nodo.is_null() {
        return None;
    }
    let cls = std::ffi::CStr::from_ptr(objc::class_getName(objc::object_getClass(nodo))).to_string_lossy();
    if cls.contains("InputBufferAddress") {
        let bind: u64 = objc::m0(nodo, "bindIndex");
        let off: u64 = objc::m0(nodo, "byteOffset");
        let deref: i8 = objc::m0(nodo, "dereference");
        return Some((2, bind as u32, off as u32, (deref != 0) as u32));
    }
    if cls.contains("InputTexture") {
        let bind: u64 = objc::m0(nodo, "bindIndex");
        return Some((3, bind as u32, 0, 0));
    }
    if cls.contains("InputSampler") {
        let bind: u64 = objc::m0(nodo, "bindIndex");
        return Some((4, bind as u32, 0, 0));
    }
    if cls.contains("BuiltinThreadPositionInGrid") {
        return Some((5, 0, 0, 0));
    }
    if objc::m1::<Sel, i8>(nodo, "respondsToSelector:", objc::sel("argumentIndex")) != 0 {
        let idx: u64 = objc::m0(nodo, "argumentIndex");
        return Some((0, idx as u32, 0, 0));
    }
    let clave = nodo as usize;
    if let Some(&idx) = visitados.get(&clave) {
        return Some((1, idx, 0, 0));
    }
    if objc::m1::<Sel, i8>(nodo, "respondsToSelector:", objc::sel("controlDependencies")) != 0 {
        let deps: Id = objc::m0(nodo, "controlDependencies");
        if !deps.is_null() {
            let nd: u64 = objc::m0(deps, "count");
            for i in 0..nd {
                let d: Id = objc::m1(deps, "objectAtIndex:", i);
                let _ = visitar_nodo_stitched(d, visitados, nodos);
            }
        }
    }
    if cls.contains("EarlyReturnNode") {
        let cond: Id = objc::m0(nodo, "condition");
        let mut args = Vec::new();
        if let Some(c) = visitar_nodo_stitched(cond, visitados, nodos) {
            args.push(c);
        }
        let idx = nodos.len() as u32;
        nodos.push((1, String::new(), args));
        visitados.insert(clave, idx);
        return Some((1, idx, 0, 0));
    }
    let mut args = Vec::new();
    if objc::m1::<Sel, i8>(nodo, "respondsToSelector:", objc::sel("arguments")) != 0 {
        let arr: Id = objc::m0(nodo, "arguments");
        if !arr.is_null() {
            let na: u64 = objc::m0(arr, "count");
            for i in 0..na {
                let a: Id = objc::m1(arr, "objectAtIndex:", i);
                if let Some(par) = visitar_nodo_stitched(a, visitados, nodos) {
                    args.push(par);
                }
            }
        }
    }
    let nombre = if objc::m1::<Sel, i8>(nodo, "respondsToSelector:", objc::sel("name")) != 0 {
        objc::texto(objc::m0(nodo, "name"))
    } else {
        cls.into_owned()
    };
    let idx = nodos.len() as u32;
    nodos.push((0, nombre, args));
    visitados.insert(clave, idx);
    Some((1, idx, 0, 0))
}

pub fn nueva_biblioteca_stitched(desc: Id, error: *mut Id) -> Id {
    limpiar_error(error);
    if desc.is_null() {
        poner_error(error, "MTLStitchedLibraryDescriptor nulo");
        return std::ptr::null_mut();
    }
    let id = nuevo_id();
    let mut e = Escritor::default();
    e.u32(id);
    // SAFETY: desc es un MTLStitchedLibraryDescriptor de Metal.
    unsafe {
        let funcs: Id = objc::m0(desc, "functions");
        let nf: u64 = if funcs.is_null() { 0 } else { objc::m0(funcs, "count") };
        let mut lista_funcs = Vec::new();
        for i in 0..nf {
            let f: Id = objc::m1(funcs, "objectAtIndex:", i);
            if let Some(fs) = estado::<Funcion>(f) {
                let bib = estado::<Biblioteca>(fs.biblioteca).map(|b| b.id).unwrap_or(0);
                let visible = if fs.alias.is_empty() { fs.nombre.clone() } else { fs.alias.clone() };
                lista_funcs.push((bib, fs.nombre.clone(), visible, fs.constantes.clone()));
            }
        }
        e.u32(lista_funcs.len() as u32);
        for (bib, nombre, visible, constantes) in lista_funcs {
            e.u32(bib).texto(&nombre).texto(&visible);
            if constantes.is_empty() {
                e.u32(0);
            } else {
                e.0.extend_from_slice(&constantes);
            }
        }
        let grafos: Id = objc::m0(desc, "functionGraphs");
        let ng: u64 = if grafos.is_null() { 0 } else { objc::m0(grafos, "count") };
        e.u32(ng as u32);
        for i in 0..ng {
            let g: Id = objc::m1(grafos, "objectAtIndex:", i);
            let fn_name = objc::texto(objc::m0(g, "functionName"));
            let out_node: Id = objc::m0(g, "outputNode");
            let es_kernel: u32 = if out_node.is_null() { 1 } else { 0 };
            let mut visitados = std::collections::HashMap::new();
            let mut nodos = Vec::new();
            if !out_node.is_null() {
                let _ = visitar_nodo_stitched(out_node, &mut visitados, &mut nodos);
            } else {
                let gnodes: Id = objc::m0(g, "nodes");
                let gnn: u64 = if gnodes.is_null() { 0 } else { objc::m0(gnodes, "count") };
                for j in 0..gnn {
                    let gn: Id = objc::m1(gnodes, "objectAtIndex:", j);
                    let _ = visitar_nodo_stitched(gn, &mut visitados, &mut nodos);
                }
            }
            e.texto(&fn_name).u32(es_kernel).u32(nodos.len() as u32);
            for (tipo_nodo, cname, args) in nodos {
                e.u32(tipo_nodo).texto(&cname).u32(args.len() as u32);
                for (clase, a, b, c) in args {
                    e.u32(clase).u32(a).u32(b).u32(c);
                }
            }
        }
    }
    match pedir(tipo::BIBLIOTECA_STITCHED, &e.0) {
        Ok(r) => {
            let mut l = Lector::new(&r);
            let n = l.u32().unwrap_or(0);
            let nombres = (0..n).filter_map(|_| l.texto().ok()).collect();
            crear(&clases().biblioteca, Biblioteca { id, nombres, etiqueta: std::ptr::null_mut() })
        }
        Err(er) => {
            poner_error(error, &format!("biblioteca stitched: {er}"));
            std::ptr::null_mut()
        }
    }
}

/// Bytes de un dispatch_data_t.
///
/// # Safety
/// `d` debe ser un dispatch_data_t.
pub unsafe fn bytes_de_dispatch_data(d: Id) -> Vec<u8> {
    let mut p: *const c_void = std::ptr::null();
    let mut n = 0usize;
    let m = dispatch_data_create_map(d, &mut p, &mut n);
    let v = if p.is_null() { Vec::new() } else { std::slice::from_raw_parts(p.cast::<u8>(), n).to_vec() };
    soltar(m);
    v
}

pub struct Funcion {
    pub(crate) biblioteca: Id,
    pub(crate) nombre: String,
    /// nombre con el que la llaman otros shaders si es una función enlazada (specializedName del
    /// MTLFunctionDescriptor; vacío: el propio nombre)
    pub(crate) alias: String,
    /// function constants dadas (newFunctionWithName:constantValues:error:): ya serializadas para el servidor
    pub(crate) constantes: Vec<u8>,
    /// hash determinista de 32 bytes para `-[MTLFunction bitCodeHash]` (usado por Metal stitching/CoreImage)
    pub(crate) hash: [u8; 32],
    etiqueta: Id,
}
etiqueta_de!(Funcion);

/// Calcula un hash determinista de 32 bytes para `bitCodeHash` a partir de la biblioteca, nombre, alias y constantes.
pub(crate) fn calcular_hash(biblioteca: Id, nombre: &str, alias: &str, constantes: &[u8]) -> [u8; 32] {
    let bib_id = estado::<Biblioteca>(biblioteca).map(|b| b.id).unwrap_or(0);
    let mut out = [0u8; 32];
    for (k, chunk) in out.chunks_exact_mut(8).enumerate() {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325u64.wrapping_add((k as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let mut mezclar = |bytes: &[u8]| {
            for &b in bytes {
                h ^= b as u64;
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
            h ^= 0xff;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        };
        mezclar(&bib_id.to_le_bytes());
        mezclar(nombre.as_bytes());
        mezclar(alias.as_bytes());
        mezclar(constantes);
        chunk.copy_from_slice(&h.to_le_bytes());
    }
    out
}

impl Drop for Funcion {
    fn drop(&mut self) {
        soltar(self.biblioteca);
        soltar(self.etiqueta);
    }
}

extern "C-unwind" fn biblioteca_funcion(this: Id, _cmd: Sel, nombre: Id) -> Id {
    let n = objc::texto(nombre);
    let Some(b) = estado::<Biblioteca>(this) else { return std::ptr::null_mut() };
    if !b.nombres.iter().any(|x| *x == n) {
        registro(&format!("newFunctionWithName:{n}: no está en la biblioteca"));
        return std::ptr::null_mut();
    }
    let hash = calcular_hash(this, &n, "", &[]);
    crear(&clases().funcion, Funcion { biblioteca: retener(this), nombre: n, alias: String::new(), constantes: Vec::new(), hash, etiqueta: std::ptr::null_mut() })
}

extern "C-unwind" fn biblioteca_nombres(this: Id, _cmd: Sel) -> Id {
    let Some(b) = estado::<Biblioteca>(this) else { return std::ptr::null_mut() };
    let v: Vec<Id> = b.nombres.iter().map(|n| objc::nsstring(n)).collect();
    // SAFETY: NSArray de Foundation.
    unsafe { objc::m2(objc::clase("NSArray"), "arrayWithObjects:count:", v.as_ptr(), v.len() as u64) }
}

extern "C-unwind" fn funcion_nombre(this: Id, _cmd: Sel) -> Id {
    estado::<Funcion>(this).map(|f| objc::nsstring(&f.nombre)).unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn funcion_bitcode_hash(this: Id, _cmd: Sel) -> *const [u8; 32] {
    static CERO: [u8; 32] = [0; 32];
    estado::<Funcion>(this).map(|f| &f.hash as *const [u8; 32]).unwrap_or(&CERO)
}

/// MTLFunctionTypeKernel (por ahora solo cómputo)
extern "C-unwind" fn funcion_tipo(_this: Id, _cmd: Sel) -> u64 {
    3
}

// ------------------------------------------------------------------ pipeline de cómputo

pub struct Pipeline {
    id: u32,
    ancho: u64,
    max_hilos: u64,
    /// linkedFunctions en su orden (biblioteca, nombre): la k tiene el número k+1 en una tabla de funciones visibles
    pub(crate) visibles: Vec<(u32, String)>,
    etiqueta: Id,
}
etiqueta_de!(Pipeline);

impl Drop for Pipeline {
    fn drop(&mut self) {
        liberar_en_servidor(clase::PIPELINE, self.id);
        soltar(self.etiqueta);
    }
}

pub fn nuevo_pipeline(funcion: Id, error: *mut Id) -> Id {
    nuevo_pipeline_enlazado(funcion, &[], error)
}

/// Biblioteca y nombre visible de una función de este dispositivo.
pub(crate) fn nombre_funcion(f: Id) -> Option<(u32, String)> {
    let fs = estado::<Funcion>(f)?;
    let nom = if fs.alias.is_empty() { fs.nombre.clone() } else { fs.alias.clone() };
    Some((estado::<Biblioteca>(fs.biblioteca).map(|b| b.id).unwrap_or(0), nom))
}

/// Pipeline de cómputo con sus linkedFunctions (en el orden de las tablas de funciones visibles).
pub fn nuevo_pipeline_enlazado(funcion: Id, enlazadas: &[Id], error: *mut Id) -> Id {
    limpiar_error(error);
    let Some(f) = estado::<Funcion>(funcion) else {
        let desc = if funcion.is_null() {
            "nil".to_string()
        } else {
            // SAFETY: objeto ObjC.
            unsafe { std::ffi::CStr::from_ptr(objc::class_getName(objc::object_getClass(funcion))).to_string_lossy().into_owned() }
        };
        poner_error(error, &format!("la función no es de este dispositivo ({desc})"));
        return std::ptr::null_mut();
    };
    let Some(b) = estado::<Biblioteca>(f.biblioteca) else { return std::ptr::null_mut() };
    let id = nuevo_id();
    let mut e = Escritor::default();
    e.u32(id).u32(b.id).texto(&f.nombre);
    if f.constantes.is_empty() {
        e.u32(0);
    } else {
        e.0.extend_from_slice(&f.constantes);
    }
    let mut visibles = Vec::new();
    e.u32(enlazadas.len() as u32);
    for &g in enlazadas {
        match estado::<Funcion>(g) {
            Some(gs) => {
                let bib = estado::<Biblioteca>(gs.biblioteca).map(|b| b.id).unwrap_or(0);
                let visible = if gs.alias.is_empty() { &gs.nombre } else { &gs.alias };
                e.u32(bib).texto(&gs.nombre).texto(visible);
                if gs.constantes.is_empty() {
                    e.u32(0);
                } else {
                    e.0.extend_from_slice(&gs.constantes);
                }
                visibles.push((bib, visible.clone()));
            }
            None => {
                e.u32(0).texto("").texto("").u32(0);
                visibles.push((0, String::new()));
            }
        }
    }
    match pedir(tipo::PIPELINE_COMPUTO, &e.0) {
        Ok(r) => {
            let mut l = Lector::new(&r);
            let ancho = l.u32().unwrap_or(32) as u64;
            let max_hilos = l.u32().unwrap_or(256) as u64;
            crear(&clases().pipeline, Pipeline { id, ancho, max_hilos, visibles, etiqueta: std::ptr::null_mut() })
        }
        Err(er) => {
            poner_error(error, &format!("pipeline de {}: {er}", f.nombre));
            std::ptr::null_mut()
        }
    }
}

extern "C-unwind" fn pipeline_ancho(this: Id, _cmd: Sel) -> u64 {
    estado::<Pipeline>(this).map(|p| p.ancho).unwrap_or(32)
}
extern "C-unwind" fn pipeline_max(this: Id, _cmd: Sel) -> u64 {
    estado::<Pipeline>(this).map(|p| p.max_hilos).unwrap_or(256)
}
pub(crate) extern "C-unwind" fn cero(_this: Id, _cmd: Sel) -> u64 {
    0
}

// ------------------------------------------------------------------ command buffer

struct TrabajoAcabar {
    cb: usize,
    bloques: Vec<usize>,
    listo: Arc<(Mutex<bool>, Condvar)>,
}

struct ColaAcabar {
    pendientes: Mutex<VecDeque<TrabajoAcabar>>,
    cv: Condvar,
    hilo_id: Mutex<Option<ThreadId>>,
}

fn cola_acabar() -> &'static Arc<ColaAcabar> {
    static COLA: OnceLock<Arc<ColaAcabar>> = OnceLock::new();
    COLA.get_or_init(|| {
        let cola = Arc::new(ColaAcabar {
            pendientes: Mutex::new(VecDeque::new()),
            cv: Condvar::new(),
            hilo_id: Mutex::new(None),
        });
        let c = Arc::clone(&cola);
        let _ = std::thread::Builder::new().name("tahoe-metal-completed".into()).spawn(move || {
            *c.hilo_id.lock().unwrap() = Some(std::thread::current().id());
            loop {
                let trabajo = {
                    let mut q = c.pendientes.lock().unwrap();
                    while q.is_empty() {
                        q = c.cv.wait(q).unwrap();
                    }
                    q.pop_front().unwrap()
                };
                // SAFETY: bloques copiados con _Block_copy y cb retenido en cb_commit.
                unsafe {
                    let pool = objc::objc_autoreleasePoolPush();
                    for b in trabajo.bloques {
                        llamar_bloque(b as *mut c_void, trabajo.cb as Id);
                        _Block_release(b as *mut c_void);
                    }
                    objc::objc_autoreleasePoolPop(pool);
                }
                {
                    let mut hecho = trabajo.listo.0.lock().unwrap();
                    *hecho = true;
                    trabajo.listo.1.notify_all();
                }
                soltar(trabajo.cb as Id);
            }
        });
        cola
    })
}

pub struct CommandBuffer {
    cola: Id,
    ordenes: Escritor,
    retenidos: Vec<Id>,
    escritos: Vec<Id>,
    al_acabar: Vec<*mut c_void>,
    al_programar: Vec<*mut c_void>,
    /// Señal de que los completed handlers despachados en la cola serie ya terminaron.
    handlers_listos: Option<Arc<(Mutex<bool>, Condvar)>>,
    /// MTLCommandBufferStatus: 0 sin encolar, 1 encolado, 2 enviado, 3 programado, 4 terminado, 5 error
    estado: u64,
    error: Id,
    etiqueta: Id,
    /// `userDictionary`: diccionario propio del command buffer, creado al pedirlo. MPS (MPSCore) guarda ahí un
    /// NSMutableArray por command buffer y lo suelta al recibirlo; si devolviéramos nil, el array se liberaría al
    /// momento y MPS escribiría en memoria ya liberada (WindowServer caía con `-[__NSMallocBlock__ addObject:]`).
    diccionario: Id,
    /// encodeSignalEvent:value: y encodeWaitForEvent:value: (eventos retenidos)
    pub(crate) senales: Vec<(Id, u64)>,
    pub(crate) esperas: Vec<(Id, u64)>,
    /// useResidencySet(s): (retenidos)
    pub(crate) conjuntos: Vec<Id>,
}
etiqueta_de!(CommandBuffer);

impl Drop for CommandBuffer {
    fn drop(&mut self) {
        for b in self.al_acabar.drain(..).chain(self.al_programar.drain(..)) {
            // SAFETY: bloques copiados con _Block_copy.
            unsafe { _Block_release(b) };
        }
        for o in self.retenidos.drain(..).chain(self.senales.drain(..).map(|s| s.0)).chain(self.esperas.drain(..).map(|s| s.0)).chain(self.conjuntos.drain(..)) {
            soltar(o);
        }
        soltar(self.cola);
        soltar(self.error);
        soltar(self.etiqueta);
        soltar(self.diccionario);
    }
}

extern "C-unwind" fn cb_diccionario(this: Id, _cmd: Sel) -> Id {
    let Some(c) = estado::<CommandBuffer>(this) else { return std::ptr::null_mut() };
    if c.diccionario.is_null() {
        // SAFETY: NSMutableDictionary existe con Foundation; `new` devuelve un objeto retenido (+1) que guardamos.
        c.diccionario = unsafe { objc::m0(objc::clase("NSMutableDictionary"), "new") };
    }
    c.diccionario
}

/// externFunctionNames: las funciones declaradas y no definidas en la biblioteca; las de macOS no tienen (las funciones
/// visibles externas llegan por MTLLinkedFunctions al crear el pipeline).
extern "C-unwind" fn biblioteca_externas(_this: Id, _cmd: Sel) -> Id {
    // SAFETY: NSArray de Foundation.
    unsafe { objc::m0(objc::clase("NSArray"), "array") }
}

/// Llama a un bloque `void (^)(id<MTLCommandBuffer>)`.
///
/// # Safety
/// `b` debe ser un bloque con esa firma.
unsafe fn llamar_bloque(b: *mut c_void, arg: Id) {
    let invoke: extern "C-unwind" fn(*mut c_void, Id) = std::mem::transmute(*(b.cast::<u8>().add(16) as *const *const c_void));
    invoke(b, arg);
}

extern "C-unwind" fn cb_handler_acabar(this: Id, _cmd: Sel, b: *mut c_void) {
    if let Some(c) = estado::<CommandBuffer>(this) {
        // SAFETY: b es un bloque.
        c.al_acabar.push(unsafe { _Block_copy(b) });
    }
}
extern "C-unwind" fn cb_handler_programar(this: Id, _cmd: Sel, b: *mut c_void) {
    if let Some(c) = estado::<CommandBuffer>(this) {
        // SAFETY: b es un bloque.
        c.al_programar.push(unsafe { _Block_copy(b) });
    }
}

extern "C-unwind" fn cb_commit(this: Id, _cmd: Sel) {
    let Some(c) = estado::<CommandBuffer>(this) else { return };
    c.estado = 2;
    let programar: Vec<*mut c_void> = std::mem::take(&mut c.al_programar);
    for b in programar {
        // SAFETY: bloques de addScheduledHandler:.
        unsafe {
            llamar_bloque(b, this);
            _Block_release(b);
        }
    }
    crate::memoria::antes_de_ejecutar(c.cola, &c.esperas, &c.conjuntos);
    let mut e = Escritor::default();
    e.bytes(&c.ordenes.0);
    let r = pedir(tipo::COMANDOS, &e.0).and_then(|r| {
        let mut l = Lector::new(&r);
        match l.u32() {
            Ok(0) => Ok(()),
            _ => Err(l.texto().unwrap_or_default()),
        }
    });
    let Some(c) = estado::<CommandBuffer>(this) else { return };
    // las señales van aunque haya fallado (en Metal la GPU sigue con el resto)
    crate::memoria::senalar(&c.senales);
    match r {
        Ok(()) => {
            for obj in std::mem::take(&mut c.escritos) {
                if let Some(b) = estado::<Buffer>(obj) {
                    if let Some((orig, _)) = b.externo {
                        if !orig.is_null() && b.len > 0 {
                            // SAFETY: memoria externa viva mientras el buffer esté retenido en el command buffer.
                            unsafe { std::ptr::copy_nonoverlapping(b.ptr, orig.cast::<u8>(), b.len) };
                        }
                    }
                }
            }
            c.estado = 4;
        }
        Err(er) => {
            registro(&format!("command buffer: {er}"));
            c.estado = 5;
            let mut err: Id = std::ptr::null_mut();
            poner_error(&mut err, &er);
            c.error = retener(err);
        }
    }
    let acabar: Vec<*mut c_void> = std::mem::take(&mut c.al_acabar);
    if !acabar.is_empty() {
        let listo = Arc::new((Mutex::new(false), Condvar::new()));
        c.handlers_listos = Some(Arc::clone(&listo));
        let cb_ret = retener(this) as usize;
        let bloques: Vec<usize> = acabar.into_iter().map(|b| b as usize).collect();
        let cola = cola_acabar();
        {
            let mut q = cola.pendientes.lock().unwrap();
            q.push_back(TrabajoAcabar { cb: cb_ret, bloques, listo });
        }
        cola.cv.notify_one();
    }
}

extern "C-unwind" fn cb_esperar_acabar(this: Id, _cmd: Sel) {
    let Some(listo) = estado::<CommandBuffer>(this).and_then(|c| c.handlers_listos.clone()) else { return };
    if *cola_acabar().hilo_id.lock().unwrap() == Some(std::thread::current().id()) {
        return;
    }
    let mut hecho = listo.0.lock().unwrap();
    while !*hecho {
        hecho = listo.1.wait(hecho).unwrap();
    }
}

extern "C-unwind" fn cb_estado(this: Id, _cmd: Sel) -> u64 {
    estado::<CommandBuffer>(this).map(|c| c.estado).unwrap_or(0)
}
extern "C-unwind" fn cb_error(this: Id, _cmd: Sel) -> Id {
    estado::<CommandBuffer>(this).map(|c| c.error).unwrap_or(std::ptr::null_mut())
}
extern "C-unwind" fn cb_cola(this: Id, _cmd: Sel) -> Id {
    estado::<CommandBuffer>(this).map(|c| c.cola).unwrap_or(std::ptr::null_mut())
}
extern "C-unwind" fn cb_enqueue(this: Id, _cmd: Sel) {
    if let Some(c) = estado::<CommandBuffer>(this) {
        if c.estado == 0 {
            c.estado = 1;
        }
    }
}
extern "C-unwind" fn cb_tiempo(_this: Id, _cmd: Sel) -> f64 {
    0.0
}

pub struct Encoder {
    pub(crate) cb: Id,
    pub(crate) etiqueta: Id,
    /// MTLCullMode y MTLWinding del encoder (van juntos al servidor en orden::CULL)
    pub(crate) cull: u32,
    pub(crate) sentido: u32,
    /// último buffer enlazado en cada (etapa, índice) para setVertex/FragmentBufferOffset:atIndex:
    pub(crate) buffers: [[u32; 32]; 2],
}

impl Encoder {
    pub(crate) fn nuevo(cb: Id) -> Encoder {
        Encoder { cb: retener(cb), etiqueta: std::ptr::null_mut(), cull: 0, sentido: 0, buffers: [[0; 32]; 2] }
    }
}
etiqueta_de!(Encoder);

impl Drop for Encoder {
    fn drop(&mut self) {
        soltar(self.cb);
        soltar(self.etiqueta);
    }
}

pub(crate) fn ordenes(enc: Id) -> Option<&'static mut Escritor> {
    let e = estado::<Encoder>(enc)?;
    Some(&mut estado::<CommandBuffer>(e.cb)?.ordenes)
}

pub(crate) fn retener_cb_obj(cb: Id, obj: Id) {
    if obj.is_null() {
        return;
    }
    if let Some(c) = estado::<CommandBuffer>(cb) {
        c.retenidos.push(retener(obj));
    }
}

pub(crate) fn retener_en_cb(enc: Id, obj: Id) {
    if obj.is_null() {
        return;
    }
    if let Some(e) = estado::<Encoder>(enc) {
        retener_cb_obj(e.cb, obj);
    }
}

pub(crate) fn marcar_escrito_en_cb(enc: Id, obj: Id) {
    if obj.is_null() {
        return;
    }
    if let Some(e) = estado::<Encoder>(enc) {
        if let Some(c) = estado::<CommandBuffer>(e.cb) {
            c.escritos.push(obj);
        }
    }
}

extern "C-unwind" fn cb_retenidas(_this: Id, _cmd: Sel) -> objc::Bool {
    1
}

extern "C-unwind" fn cb_computo(this: Id, _cmd: Sel) -> Id {
    let e = crear(&clases().computo, Encoder::nuevo(this));
    // SAFETY: objeto recién creado.
    unsafe { objc::m0(e, "autorelease") }
}
extern "C-unwind" fn cb_computo_tipo(this: Id, cmd: Sel, _tipo: u64) -> Id {
    cb_computo(this, cmd)
}
extern "C-unwind" fn cb_blit(this: Id, _cmd: Sel) -> Id {
    let e = crear(&clases().blit, Encoder::nuevo(this));
    // SAFETY: objeto recién creado.
    unsafe { objc::m0(e, "autorelease") }
}

extern "C-unwind" fn enc_fin(this: Id, _cmd: Sel) {
    if let Some(o) = ordenes(this) {
        o.u32(orden::FIN);
    }
}

extern "C-unwind" fn comp_pipeline(this: Id, _cmd: Sel, p: Id) {
    retener_en_cb(this, p);
    if let (Some(o), Some(pl)) = (ordenes(this), estado::<Pipeline>(p)) {
        o.u32(orden::PIPELINE).u32(pl.id);
    }
}
extern "C-unwind" fn comp_buffer(this: Id, _cmd: Sel, b: Id, off: u64, idx: u64) {
    retener_en_cb(this, b);
    if let (Some(o), Some(bu)) = (ordenes(this), estado::<Buffer>(b)) {
        sincronizar_buffer(bu);
        o.u32(orden::BUFFER).u32(idx as u32).u32(bu.id).u64(off);
    }
}
extern "C-unwind" fn comp_bytes(this: Id, _cmd: Sel, p: *const u8, len: u64, idx: u64) {
    if let Some(o) = ordenes(this) {
        // SAFETY: Metal garantiza len bytes en p.
        let d = unsafe { std::slice::from_raw_parts(p, len as usize) };
        o.u32(orden::BYTES).u32(idx as u32).bytes(d);
    }
}
extern "C-unwind" fn comp_memoria(this: Id, _cmd: Sel, len: u64, idx: u64) {
    if let Some(o) = ordenes(this) {
        o.u32(orden::MEMORIA_GRUPO).u32(idx as u32).u32(len as u32);
    }
}
fn despacho(this: Id, op: u32, a: MTLSize, b: MTLSize) {
    if let Some(o) = ordenes(this) {
        o.u32(op);
        for x in [a.w, a.h, a.d, b.w, b.h, b.d] {
            o.u32(x as u32);
        }
    }
}
extern "C-unwind" fn comp_grupos(this: Id, _cmd: Sel, g: MTLSize, t: MTLSize) {
    despacho(this, orden::GRUPOS, g, t);
}
extern "C-unwind" fn comp_hilos(this: Id, _cmd: Sel, g: MTLSize, t: MTLSize) {
    despacho(this, orden::HILOS, g, t);
}
extern "C-unwind" fn blit_copiar(this: Id, _cmd: Sel, a: Id, ao: u64, b: Id, bo: u64, n: u64) {
    retener_en_cb(this, a);
    retener_en_cb(this, b);
    if let (Some(o), Some(ba), Some(bb)) = (ordenes(this), estado::<Buffer>(a), estado::<Buffer>(b)) {
        sincronizar_buffer(ba);
        o.u32(orden::COPIA_BUFFER).u32(ba.id).u64(ao).u32(bb.id).u64(bo).u64(n);
    }
}

// ------------------------------------------------------------------ registro de clases

pub fn registrar() {
    if CLASES.get().is_some() {
        return;
    }
    let comunes = |v: &mut Vec<Metodo>| {
        v.push(("device", dispositivo as Imp, "@@:"));
    };
    macro_rules! etiquetas {
        ($v:expr, $t:ty) => {
            $v.push(("label", etiqueta::<$t> as Imp, "@@:"));
            $v.push(("setLabel:", poner_etiqueta::<$t> as Imp, "v@:@"));
        };
    }
    let mut cola: Vec<Metodo> = vec![
        ("commandBuffer", cola_command_buffer as Imp, "@@:"),
        ("commandBufferWithUnretainedReferences", cola_command_buffer as Imp, "@@:"),
        ("insertDebugCaptureBoundary", nada as Imp, "v@:"),
        ("setCompletionQueue:", nada1 as Imp, "v@:@"),
        ("setSubmissionQueue:", nada1 as Imp, "v@:@"),
        ("getGPUPriority", cola_get_prio as Imp, "Q@:"),
        ("setGPUPriority:", cola_set_prio as Imp, "c@:Q"),
        ("setGPUPriority:offset:", cola_set_prio_off as Imp, "c@:QS"),
        ("getBackgroundGPUPriority", cola_get_bg_prio as Imp, "Q@:"),
        ("setBackgroundGPUPriority:", cola_set_bg_prio as Imp, "c@:Q"),
        ("setBackgroundGPUPriority:offset:", cola_set_bg_prio_off as Imp, "c@:QS"),
    ];
    comunes(&mut cola);
    etiquetas!(cola, Cola);
    let mut buffer: Vec<Metodo> = vec![
        ("contents", buffer_contents as Imp, "^v@:"),
        ("length", buffer_length as Imp, "Q@:"),
        ("allocatedSize", buffer_allocated as Imp, "Q@:"),
        ("gpuAddress", buffer_gpu_address as Imp, "Q@:"),
        ("resourceOptions", buffer_opciones as Imp, "Q@:"),
        ("storageMode", buffer_storage as Imp, "Q@:"),
        ("cpuCacheMode", buffer_cache as Imp, "Q@:"),
        ("hazardTrackingMode", buffer_hazard as Imp, "Q@:"),
        ("setPurgeableState:", buffer_purgeable as Imp, "Q@:Q"),
        ("didModifyRange:", buffer_modificado as Imp, "v@:{_NSRange=QQ}"),
        ("setResponsibleProcess:", nada_u as Imp, "v@:i"),
    ];
    comunes(&mut buffer);
    etiquetas!(buffer, Buffer);
    let mut heap: Vec<Metodo> = vec![
        ("size", heap_size as Imp, "Q@:"),
        ("storageMode", heap_storage as Imp, "Q@:"),
        ("cpuCacheMode", heap_cache as Imp, "Q@:"),
        ("hazardTrackingMode", heap_hazard as Imp, "Q@:"),
        ("resourceOptions", heap_opciones as Imp, "Q@:"),
        ("protectionOptions", heap_protection_options as Imp, "Q@:"),
        ("type", heap_tipo as Imp, "Q@:"),
        ("setPurgeableState:", heap_purgeable as Imp, "Q@:Q"),
    ];
    comunes(&mut heap);
    etiquetas!(heap, Heap);
    let mut biblioteca: Vec<Metodo> = vec![
        ("newFunctionWithName:", biblioteca_funcion as Imp, "@@:@"),
        ("functionNames", biblioteca_nombres as Imp, "@@:"),
        ("externFunctionNames", biblioteca_externas as Imp, "@@:"),
    ];
    comunes(&mut biblioteca);
    etiquetas!(biblioteca, Biblioteca);
    let mut funcion: Vec<Metodo> = vec![
        ("name", funcion_nombre as Imp, "@@:"),
        ("functionType", funcion_tipo as Imp, "Q@:"),
        ("bitCodeHash", funcion_bitcode_hash as Imp, "r^{?=[32C]}@:"),
    ];
    comunes(&mut funcion);
    etiquetas!(funcion, Funcion);
    let mut pipeline: Vec<Metodo> = vec![
        ("threadExecutionWidth", pipeline_ancho as Imp, "Q@:"),
        ("maxTotalThreadsPerThreadgroup", pipeline_max as Imp, "Q@:"),
        ("staticThreadgroupMemoryLength", cero as Imp, "Q@:"),
    ];
    comunes(&mut pipeline);
    etiquetas!(pipeline, Pipeline);
    let mut cb: Vec<Metodo> = vec![
        ("computeCommandEncoder", cb_computo as Imp, "@@:"),
        ("computeCommandEncoderWithDispatchType:", cb_computo_tipo as Imp, "@@:Q"),
        ("blitCommandEncoder", cb_blit as Imp, "@@:"),
        ("commit", cb_commit as Imp, "v@:"),
        ("commitAndWaitUntilSubmitted", cb_commit as Imp, "v@:"),
        ("setProtectionOptions:", nada_u as Imp, "v@:Q"),
        ("protectionOptions", cero as Imp, "Q@:"),
        ("enqueue", cb_enqueue as Imp, "v@:"),
        ("waitUntilCompleted", cb_esperar_acabar as Imp, "v@:"),
        ("waitUntilScheduled", nada as Imp, "v@:"),
        ("addCompletedHandler:", cb_handler_acabar as Imp, "v@:@?"),
        ("userDictionary", cb_diccionario as Imp, "@@:"),
        ("addScheduledHandler:", cb_handler_programar as Imp, "v@:@?"),
        ("status", cb_estado as Imp, "Q@:"),
        ("error", cb_error as Imp, "@@:"),
        ("commandQueue", cb_cola as Imp, "@@:"),
        ("retainedReferences", cb_retenidas as Imp, "c@:"),
        ("GPUStartTime", cb_tiempo as Imp, "d@:"),
        ("GPUEndTime", cb_tiempo as Imp, "d@:"),
        ("kernelStartTime", cb_tiempo as Imp, "d@:"),
        ("kernelEndTime", cb_tiempo as Imp, "d@:"),
        ("pushDebugGroup:", nada1 as Imp, "v@:@"),
        ("popDebugGroup", nada as Imp, "v@:"),
    ];
    comunes(&mut cb);
    etiquetas!(cb, CommandBuffer);
    let mut computo: Vec<Metodo> = vec![
        ("setComputePipelineState:", comp_pipeline as Imp, "v@:@"),
        ("setBuffer:offset:atIndex:", comp_buffer as Imp, "v@:@QQ"),
        ("setBytes:length:atIndex:", comp_bytes as Imp, "v@:^vQQ"),
        ("setThreadgroupMemoryLength:atIndex:", comp_memoria as Imp, "v@:QQ"),
        ("dispatchThreadgroups:threadsPerThreadgroup:", comp_grupos as Imp, "v@:{MTLSize=QQQ}{MTLSize=QQQ}"),
        ("dispatchThreads:threadsPerThreadgroup:", comp_hilos as Imp, "v@:{MTLSize=QQQ}{MTLSize=QQQ}"),
        ("endEncoding", enc_fin as Imp, "v@:"),
        ("globalTraceObjectID", cero as Imp, "Q@:"),
        ("pushDebugGroup:", nada1 as Imp, "v@:@"),
        ("popDebugGroup", nada as Imp, "v@:"),
        ("insertDebugSignpost:", nada1 as Imp, "v@:@"),
    ];
    comunes(&mut computo);
    etiquetas!(computo, Encoder);
    let mut blit: Vec<Metodo> = vec![
        ("copyFromBuffer:sourceOffset:toBuffer:destinationOffset:size:", blit_copiar as Imp, "v@:@Q@QQ"),
        ("synchronizeResource:", nada1 as Imp, "v@:@"),
        ("endEncoding", enc_fin as Imp, "v@:"),
        ("pushDebugGroup:", nada1 as Imp, "v@:@"),
        ("popDebugGroup", nada as Imp, "v@:"),
    ];
    comunes(&mut blit);
    etiquetas!(blit, Encoder);
    let c = Clases {
        cola: nueva_clase("TahoeMTLCommandQueue", &["MTLCommandQueue"], &cola),
        buffer: nueva_clase("TahoeMTLBuffer", &["MTLBuffer"], &buffer),
        heap: nueva_clase("TahoeMTLHeap", &["MTLHeap"], &heap),
        biblioteca: nueva_clase("TahoeMTLLibrary", &["MTLLibrary"], &biblioteca),
        funcion: nueva_clase("TahoeMTLFunction", &["MTLFunction"], &funcion),
        pipeline: nueva_clase("TahoeMTLComputePipelineState", &["MTLComputePipelineState"], &pipeline),
        cb: nueva_clase("TahoeMTLCommandBuffer", &["MTLCommandBuffer"], &cb),
        computo: nueva_clase("TahoeMTLComputeCommandEncoder", &["MTLComputeCommandEncoder"], &computo),
        blit: nueva_clase("TahoeMTLBlitCommandEncoder", &["MTLBlitCommandEncoder"], &blit),
    };
    let _ = CLASES.set(c);
}
