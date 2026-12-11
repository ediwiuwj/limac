//! Heaps y recursos: la cuenta de cada MTLHeap y de qué recurso sale de cuál, fences, MTLEvent/MTLSharedEvent y
//! residency sets.
//!
//! La memoria de cada recurso es suya en el servidor (un buffer es su archivo en /dev/shm, una textura su imagen de
//! Vulkan): un heap no reparte memoria de verdad, lleva la cuenta (usedSize, maxAvailableSizeWithAlignment:, el
//! desplazamiento de cada recurso) para que los programas que la miran vean lo que esperan. Los command buffers se
//! ejecutan en orden y de uno en uno, así que un fence no tiene nada que esperar; un evento sí: las esperas de un
//! command buffer se miran antes de enviarlo y sus señales se ponen al acabar.

use std::ffi::c_void;
use std::fs::OpenOptions;
use std::os::unix::io::AsRawFd;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::clases::{self, crear, estado, nueva_clase, nueva_clase_hija, retener, retener_en_cb, soltar, Buffer, Clase, Cola, CommandBuffer, ConEtiqueta, Heap, Metodo};
use crate::memoria_logica as ml;
use crate::objc::{self, Bool, Class, Id, Imp, Sel};
use crate::render::{self, clases_render, Textura};
use crate::registro;

extern "C" {
    fn _Block_copy(b: *const c_void) -> *mut c_void;
    fn _Block_release(b: *const c_void);
    fn dispatch_async_f(cola: Id, ctx: *mut c_void, f: extern "C" fn(*mut c_void));
    fn dispatch_get_global_queue(prioridad: isize, flags: usize) -> Id;
    fn mmap(addr: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> i32;
    fn getpid() -> i32;
}

const PROT_RW: i32 = 3; // PROT_READ | PROT_WRITE
const MAP_SHARED: i32 = 1;
static SEQ_EVENTO: AtomicU64 = AtomicU64::new(1);

struct Clases {
    valla: Clase,
    evento: Clase,
    evento_compartido: Clase,
    handle_evento: Clase,
    conjunto: Clase,
}
static CLASES: OnceLock<Clases> = OnceLock::new();

/// MTLHeapTypePlacement: el programa dice dónde va cada recurso.
const HEAP_COLOCACION: u64 = 2;

/// Lo que ocupan los buffers y texturas vivos (currentAllocatedSize del dispositivo).
static ASIGNADO: AtomicU64 = AtomicU64::new(0);

pub(crate) fn contar(n: u64) {
    ASIGNADO.fetch_add(n, Ordering::Relaxed);
}
pub(crate) fn descontar(n: u64) {
    let mut v = ASIGNADO.load(Ordering::Relaxed);
    while let Err(actual) = ASIGNADO.compare_exchange_weak(v, v.saturating_sub(n), Ordering::Relaxed, Ordering::Relaxed) {
        v = actual;
    }
}

/// Un recurso que sale de un heap: retiene el heap y se descuenta de él al soltarse.
pub struct EnHeap {
    pub heap: Id,
    pub off: u64,
    pub tam: u64,
    /// makeAliasable: su sitio ya cuenta como libre
    pub aliasable: bool,
}

impl Drop for EnHeap {
    fn drop(&mut self) {
        if !self.aliasable {
            if let Some(h) = estado::<Heap>(self.heap) {
                h.cuenta.lock().unwrap_or_else(|e| e.into_inner()).liberar(self.tam);
            }
        }
        soltar(self.heap);
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TamAlin {
    pub tam: u64,
    pub alin: u64,
}

fn tam_textura(desc: Id) -> (u64, u64) {
    if desc.is_null() {
        return (0, ml::ALIN_TEXTURA);
    }
    // SAFETY: desc es un MTLTextureDescriptor.
    let (tipo, formato, ancho, alto, prof, niveles, capas, muestras): (u64, u64, u64, u64, u64, u64, u64, u64) = unsafe {
        (
            objc::m0(desc, "textureType"),
            objc::m0(desc, "pixelFormat"),
            objc::m0(desc, "width"),
            objc::m0(desc, "height"),
            objc::m0(desc, "depth"),
            objc::m0(desc, "mipmapLevelCount"),
            objc::m0(desc, "arrayLength"),
            objc::m0(desc, "sampleCount"),
        )
    };
    ml::textura_en_heap(render::bytes_por_pixel(formato), tipo, ancho, alto, prof, niveles, capas, muestras)
}

// ------------------------------------------------------------------ dispositivo

extern "C-unwind" fn dev_tam_buffer(_this: Id, _cmd: Sel, largo: u64, _opciones: u64) -> TamAlin {
    let (tam, alin) = ml::buffer_en_heap(largo);
    TamAlin { tam, alin }
}
extern "C-unwind" fn dev_tam_textura(_this: Id, _cmd: Sel, desc: Id) -> TamAlin {
    let (tam, alin) = tam_textura(desc);
    TamAlin { tam, alin }
}
extern "C-unwind" fn dev_asignado(_this: Id, _cmd: Sel) -> u64 {
    ASIGNADO.load(Ordering::Relaxed)
}

// ------------------------------------------------------------------ heap

/// Apunta en el heap un recurso de `tam` bytes; da su desplazamiento.
fn reservar(heap: Id, tam: u64, alin: u64, en: Option<u64>) -> Option<u64> {
    let h = estado::<Heap>(heap)?;
    let en = if h.tipo == HEAP_COLOCACION { Some(en.unwrap_or(0)) } else { None };
    let mut c = h.cuenta.lock().unwrap_or_else(|e| e.into_inner());
    let off = c.reservar(tam, alin, en);
    if c.excedido() {
        // en Metal sería nil; aquí la memoria es del recurso, así que se da igual y se apunta
        registro(&format!("heap de {} bytes: se piden {} y ya hay {} ocupados", c.tam, tam, c.usado - tam));
    }
    Some(off)
}

fn devolver(heap: Id, tam: u64) {
    if let Some(h) = estado::<Heap>(heap) {
        h.cuenta.lock().unwrap_or_else(|e| e.into_inner()).liberar(tam);
    }
}

fn heap_buffer_en(this: Id, largo: u64, opciones: u64, en: Option<u64>) -> Id {
    let (tam, alin) = ml::buffer_en_heap(largo);
    let Some(off) = reservar(this, tam, alin, en) else { return std::ptr::null_mut() };
    match clases::nuevo_buffer(largo as usize, opciones, None) {
        Ok(b) => {
            if let Some(bu) = estado::<Buffer>(b) {
                bu.en_heap = Some(EnHeap { heap: retener(this), off, tam, aliasable: false });
            }
            b
        }
        Err(e) => {
            registro(&format!("buffer de heap: {e}"));
            devolver(this, tam);
            std::ptr::null_mut()
        }
    }
}
extern "C-unwind" fn heap_buffer(this: Id, _cmd: Sel, largo: u64, opciones: u64) -> Id {
    heap_buffer_en(this, largo, opciones, None)
}
extern "C-unwind" fn heap_buffer_off(this: Id, _cmd: Sel, largo: u64, opciones: u64, off: u64) -> Id {
    heap_buffer_en(this, largo, opciones, Some(off))
}

fn heap_textura_en(this: Id, desc: Id, en: Option<u64>) -> Id {
    let (tam, alin) = tam_textura(desc);
    let Some(off) = reservar(this, tam, alin, en) else { return std::ptr::null_mut() };
    let t = render::nueva_textura(desc, std::ptr::null_mut(), 0);
    match estado::<Textura>(t) {
        Some(tx) => {
            tx.en_heap = Some(EnHeap { heap: retener(this), off, tam, aliasable: false });
            t
        }
        None => {
            devolver(this, tam);
            t
        }
    }
}
extern "C-unwind" fn heap_textura(this: Id, _cmd: Sel, desc: Id) -> Id {
    heap_textura_en(this, desc, None)
}
extern "C-unwind" fn heap_textura_off(this: Id, _cmd: Sel, desc: Id, off: u64) -> Id {
    heap_textura_en(this, desc, Some(off))
}

fn cuenta<R>(this: Id, f: impl FnOnce(&ml::Cuenta) -> R) -> Option<R> {
    let h = estado::<Heap>(this)?;
    let c = h.cuenta.lock().unwrap_or_else(|e| e.into_inner());
    Some(f(&c))
}
extern "C-unwind" fn heap_usado(this: Id, _cmd: Sel) -> u64 {
    cuenta(this, |c| c.usado).unwrap_or(0)
}
extern "C-unwind" fn heap_asignado(this: Id, _cmd: Sel) -> u64 {
    estado::<Heap>(this).map(|h| h.tam).unwrap_or(0)
}
extern "C-unwind" fn heap_disponible(this: Id, _cmd: Sel, alin: u64) -> u64 {
    cuenta(this, |c| c.disponible(alin)).unwrap_or(0)
}

// ------------------------------------------------------------------ recursos (buffers y texturas)

fn en_heap(o: Id) -> Option<&'static mut Option<EnHeap>> {
    if let Some(b) = estado::<Buffer>(o) {
        return Some(&mut b.en_heap);
    }
    estado::<Textura>(o).map(|t| &mut t.en_heap)
}
extern "C-unwind" fn rec_heap(this: Id, _cmd: Sel) -> Id {
    en_heap(this).and_then(|h| h.as_ref().map(|h| h.heap)).unwrap_or(std::ptr::null_mut())
}
extern "C-unwind" fn rec_heap_off(this: Id, _cmd: Sel) -> u64 {
    en_heap(this).and_then(|h| h.as_ref().map(|h| h.off)).unwrap_or(0)
}
extern "C-unwind" fn rec_hacer_alias(this: Id, _cmd: Sel) {
    if let Some(Some(h)) = en_heap(this) {
        if !h.aliasable {
            h.aliasable = true;
            devolver(h.heap, h.tam);
        }
    }
}
extern "C-unwind" fn rec_es_alias(this: Id, _cmd: Sel) -> Bool {
    en_heap(this).and_then(|h| h.as_ref().map(|h| h.aliasable as Bool)).unwrap_or(0)
}

// ------------------------------------------------------------------ fences

pub struct Valla {
    etiqueta: Id,
}
impl ConEtiqueta for Valla {
    fn etiqueta(&mut self) -> &mut Id {
        &mut self.etiqueta
    }
}
impl Drop for Valla {
    fn drop(&mut self) {
        soltar(self.etiqueta);
    }
}

extern "C-unwind" fn dev_valla(_this: Id, _cmd: Sel) -> Id {
    let Some(c) = CLASES.get() else { return std::ptr::null_mut() };
    crear(&c.valla, Valla { etiqueta: std::ptr::null_mut() })
}
/// updateFence:/waitForFence: — el orden de ejecución ya lo garantiza; el fence vive lo que el command buffer.
extern "C-unwind" fn enc_valla(this: Id, _cmd: Sel, f: Id) {
    retener_en_cb(this, f);
}
extern "C-unwind" fn enc_valla_etapas(this: Id, _cmd: Sel, f: Id, _etapas: u64) {
    retener_en_cb(this, f);
}

// ------------------------------------------------------------------ eventos

struct Oyente {
    oyente: Id,
    bloque: *mut c_void,
}

struct MemCompartida {
    ruta: String,
    ptr: *mut AtomicU64,
}
// SAFETY: `ptr` apunta a una página mapeada con MAP_SHARED cuyo acceso es únicamente atómico (`AtomicU64`).
unsafe impl Send for MemCompartida {}
unsafe impl Sync for MemCompartida {}

impl MemCompartida {
    fn crear(valor_inicial: u64) -> Option<Self> {
        let pid = unsafe { getpid() };
        let seq = SEQ_EVENTO.fetch_add(1, Ordering::Relaxed);
        let ruta = format!("/private/tmp/tahoe-ev-{pid}-{seq}.shm");
        let f = OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&ruta).ok()?;
        f.set_len(4096).ok()?;
        let p = unsafe { mmap(std::ptr::null_mut(), 4096, PROT_RW, MAP_SHARED, f.as_raw_fd(), 0) };
        if p.is_null() || p as isize == -1 {
            return None;
        }
        let ptr = p.cast::<AtomicU64>();
        // SAFETY: página recién mapeada de 4096 bytes alineada a página.
        unsafe { (*ptr).store(valor_inicial, Ordering::SeqCst) };
        Some(Self { ruta, ptr })
    }

    fn abrir(ruta: &str) -> Option<Self> {
        let f = OpenOptions::new().read(true).write(true).open(ruta).ok()?;
        let p = unsafe { mmap(std::ptr::null_mut(), 4096, PROT_RW, MAP_SHARED, f.as_raw_fd(), 0) };
        if p.is_null() || p as isize == -1 {
            return None;
        }
        Some(Self { ruta: ruta.to_string(), ptr: p.cast::<AtomicU64>() })
    }

    fn leer(&self) -> u64 {
        // SAFETY: página válida mientras viva `MemCompartida`.
        unsafe { (*self.ptr).load(Ordering::SeqCst) }
    }

    fn subir(&self, v: u64) {
        // SAFETY: página válida mientras viva `MemCompartida`.
        unsafe {
            (*self.ptr).fetch_max(v, Ordering::SeqCst);
        }
    }
}

impl Drop for MemCompartida {
    fn drop(&mut self) {
        // SAFETY: dirección mapeada por `mmap` de 4096 bytes.
        unsafe {
            munmap(self.ptr.cast(), 4096);
        }
    }
}

pub struct HandleEvento {
    ruta: String,
    etiqueta: Id,
}
impl Drop for HandleEvento {
    fn drop(&mut self) {
        soltar(self.etiqueta);
    }
}

pub struct Evento {
    estado: Mutex<ml::Evento<Oyente>>,
    cv: Condvar,
    compartido: Mutex<Option<MemCompartida>>,
    vigilando: AtomicBool,
    etiqueta: Id,
}
impl ConEtiqueta for Evento {
    fn etiqueta(&mut self) -> &mut Id {
        &mut self.etiqueta
    }
}
impl Drop for Evento {
    fn drop(&mut self) {
        let mut e = self.estado.lock().unwrap_or_else(|e| e.into_inner());
        for (_, o) in e.senalar(u64::MAX) {
            // los oyentes de un evento que se va no oirán nada
            // SAFETY: bloque copiado con _Block_copy.
            unsafe { _Block_release(o.bloque) };
            soltar(o.oyente);
        }
        drop(e);
        soltar(self.etiqueta);
    }
}

impl Evento {
    fn valor_compartido(&self) -> Option<u64> {
        self.compartido.lock().unwrap_or_else(|e| e.into_inner()).as_ref().map(MemCompartida::leer)
    }
    fn subir_compartido(&self, v: u64) {
        if let Some(m) = self.compartido.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            m.subir(v);
        }
    }
}

fn nuevo_evento(compartido: bool) -> Id {
    let Some(c) = CLASES.get() else { return std::ptr::null_mut() };
    let clase = if compartido { &c.evento_compartido } else { &c.evento };
    crear(clase, Evento { estado: Mutex::new(ml::Evento::default()), cv: Condvar::new(), compartido: Mutex::new(None), vigilando: AtomicBool::new(false), etiqueta: std::ptr::null_mut() })
}
extern "C-unwind" fn dev_evento(_this: Id, _cmd: Sel) -> Id {
    nuevo_evento(false)
}
extern "C-unwind" fn dev_evento_compartido(_this: Id, _cmd: Sel) -> Id {
    nuevo_evento(true)
}
extern "C-unwind" fn dev_evento_con_handle(_this: Id, _cmd: Sel, h: Id) -> Id {
    let Some(c) = CLASES.get() else { return std::ptr::null_mut() };
    let Some(he) = estado::<HandleEvento>(h) else {
        registro("newSharedEventWithHandle: handle desconocido (nil)");
        return std::ptr::null_mut();
    };
    let Some(mem) = MemCompartida::abrir(&he.ruta) else {
        registro(&format!("newSharedEventWithHandle: no se pudo abrir {}", he.ruta));
        return std::ptr::null_mut();
    };
    let mut ml_ev = ml::Evento::default();
    ml_ev.valor = mem.leer();
    crear(&c.evento_compartido, Evento { estado: Mutex::new(ml_ev), cv: Condvar::new(), compartido: Mutex::new(Some(mem)), vigilando: AtomicBool::new(false), etiqueta: retener(he.etiqueta) })
}

struct Aviso {
    evento: Id,
    oyente: Id,
    bloque: *mut c_void,
    valor: u64,
}

extern "C" fn avisar_en_cola(ctx: *mut c_void) {
    // SAFETY: caja hecha en `avisar`.
    let a = unsafe { Box::from_raw(ctx.cast::<Aviso>()) };
    // SAFETY: bloque `void (^)(id<MTLSharedEvent>, uint64_t)` copiado con _Block_copy.
    unsafe {
        let invoke: extern "C-unwind" fn(*mut c_void, Id, u64) = std::mem::transmute(*(a.bloque.cast::<u8>().add(16) as *const *const c_void));
        invoke(a.bloque, a.evento, a.valor);
        _Block_release(a.bloque);
    }
    soltar(a.evento);
    soltar(a.oyente);
}

/// Llama al bloque de un oyente en la cola del MTLSharedEventListener (o una global si no tiene).
fn avisar(evento: Id, o: Oyente, valor: u64) {
    // SAFETY: o.oyente es un MTLSharedEventListener.
    let mut cola: Id = unsafe { objc::m0(o.oyente, "dispatchQueue") };
    if cola.is_null() {
        // SAFETY: función de libdispatch sin precondiciones.
        cola = unsafe { dispatch_get_global_queue(0, 0) };
    }
    let a = Box::new(Aviso { evento: retener(evento), oyente: o.oyente, bloque: o.bloque, valor });
    // SAFETY: cola de dispatch válida; la caja la suelta avisar_en_cola.
    unsafe { dispatch_async_f(cola, Box::into_raw(a).cast(), avisar_en_cola) };
}

/// Pone el valor de un evento y avisa a quien le toque.
pub(crate) fn poner_valor(ev: Id, v: u64) {
    let Some(e) = estado::<Evento>(ev) else { return };
    e.subir_compartido(v);
    let actual = e.valor_compartido().map(|x| x.max(v)).unwrap_or(v);
    let listos = {
        let mut g = e.estado.lock().unwrap_or_else(|e| e.into_inner());
        let l = g.senalar(actual);
        e.cv.notify_all();
        l
    };
    for (_, o) in listos {
        avisar(ev, o, actual);
    }
}

fn esperar_valor(ev: Id, v: u64, hasta: Duration) -> bool {
    let Some(e) = estado::<Evento>(ev) else { return true };
    let fin = Instant::now() + hasta;
    let mut g = e.estado.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(cv) = e.valor_compartido() {
            if cv > g.valor {
                g.valor = cv;
            }
        }
        if g.valor >= v {
            return true;
        }
        let ahora = Instant::now();
        if ahora >= fin {
            return false;
        }
        let paso = if e.valor_compartido().is_some() { (fin - ahora).min(Duration::from_millis(5)) } else { fin - ahora };
        g = e.cv.wait_timeout(g, paso).unwrap_or_else(|e| e.into_inner()).0;
    }
}

extern "C-unwind" fn ev_valor(this: Id, _cmd: Sel) -> u64 {
    let Some(e) = estado::<Evento>(this) else { return 0 };
    let mut g = e.estado.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(cv) = e.valor_compartido() {
        if cv > g.valor {
            g.valor = cv;
        }
    }
    g.valor
}
extern "C-unwind" fn ev_poner_valor(this: Id, _cmd: Sel, v: u64) {
    poner_valor(this, v);
}
extern "C-unwind" fn ev_escuchar(this: Id, _cmd: Sel, oyente: Id, valor: u64, bloque: *mut c_void) {
    let Some(e) = estado::<Evento>(this) else { return };
    if oyente.is_null() || bloque.is_null() {
        return;
    }
    // SAFETY: bloque de notifyListener:atValue:block:.
    let o = Oyente { oyente: retener(oyente), bloque: unsafe { _Block_copy(bloque) } };
    let (ya, actual, es_comp) = {
        let mut g = e.estado.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cv) = e.valor_compartido() {
            if cv > g.valor {
                g.valor = cv;
            }
        }
        (g.escuchar(valor, o), g.valor, e.valor_compartido().is_some())
    };
    if let Some(o) = ya {
        avisar(this, o, actual);
    } else if es_comp && !e.vigilando.swap(true, Ordering::SeqCst) {
        let ev_ret = retener(this) as usize;
        std::thread::spawn(move || {
            let ev = ev_ret as Id;
            loop {
                std::thread::sleep(Duration::from_millis(5));
                let Some(e) = estado::<Evento>(ev) else { break };
                let Some(cv) = e.valor_compartido() else { break };
                let (listos, actual, quedan) = {
                    let mut g = e.estado.lock().unwrap_or_else(|e| e.into_inner());
                    let actual = cv.max(g.valor);
                    let l = g.senalar(actual);
                    (l, actual, g.pendientes() > 0)
                };
                for (_, o) in listos {
                    avisar(ev, o, actual);
                }
                if !quedan {
                    e.vigilando.store(false, Ordering::SeqCst);
                    break;
                }
            }
            soltar(ev);
        });
    }
}
extern "C-unwind" fn ev_esperar(this: Id, _cmd: Sel, v: u64, ms: u64) -> Bool {
    esperar_valor(this, v, Duration::from_millis(ms)) as Bool
}
extern "C-unwind" fn ev_handle(this: Id, _cmd: Sel) -> Id {
    let Some(c) = CLASES.get() else { return std::ptr::null_mut() };
    let Some(e) = estado::<Evento>(this) else { return std::ptr::null_mut() };
    let actual = e.estado.lock().unwrap_or_else(|e| e.into_inner()).valor;
    let ruta = {
        let mut cm = e.compartido.lock().unwrap_or_else(|e| e.into_inner());
        if cm.is_none() {
            *cm = MemCompartida::crear(actual);
        }
        match cm.as_ref() {
            Some(m) => m.ruta.clone(),
            None => return std::ptr::null_mut(),
        }
    };
    crear(&c.handle_evento, HandleEvento { ruta, etiqueta: retener(e.etiqueta) })
}

extern "C-unwind" fn handle_etiqueta(this: Id, _cmd: Sel) -> Id {
    estado::<HandleEvento>(this).map(|h| h.etiqueta).unwrap_or(std::ptr::null_mut())
}
extern "C-unwind" fn handle_secure_coding(_this: Id, _cmd: Sel) -> Bool {
    1
}
extern "C-unwind" fn handle_encode(this: Id, _cmd: Sel, coder: Id) {
    let Some(h) = estado::<HandleEvento>(this) else { return };
    // SAFETY: coder es un NSCoder válido.
    unsafe {
        objc::m2::<Id, Id, ()>(coder, "encodeObject:forKey:", objc::nsstring(&h.ruta), objc::nsstring("tahoe.ev.ruta"));
        if !h.etiqueta.is_null() {
            objc::m2::<Id, Id, ()>(coder, "encodeObject:forKey:", h.etiqueta, objc::nsstring("tahoe.ev.label"));
        }
    }
}
extern "C-unwind" fn handle_init_coder(this: Id, _cmd: Sel, coder: Id) -> Id {
    let Some(c) = CLASES.get() else { return std::ptr::null_mut() };
    // SAFETY: coder es un NSCoder válido.
    let (ruta, etiqueta) = unsafe {
        let nsstr: Id = objc::clase("NSString");
        let r: Id = objc::m2(coder, "decodeObjectOfClass:forKey:", nsstr, objc::nsstring("tahoe.ev.ruta"));
        let l: Id = objc::m2(coder, "decodeObjectOfClass:forKey:", nsstr, objc::nsstring("tahoe.ev.label"));
        (if r.is_null() { String::new() } else { objc::texto(r) }, retener(l))
    };
    soltar(this);
    if ruta.is_empty() {
        soltar(etiqueta);
        return std::ptr::null_mut();
    }
    crear(&c.handle_evento, HandleEvento { ruta, etiqueta })
}

/// Antes de enviar un command buffer: sus esperas (con tope, porque el que señala puede ser un command buffer que aún
/// no se ha enviado en este mismo hilo) y los buffers de sus residency sets al día.
pub(crate) fn antes_de_ejecutar(cola: Id, esperas: &[(Id, u64)], conjuntos: &[Id]) {
    let tope = std::env::var("TAHOE_METAL_ESPERA_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(1000u64);
    for &(ev, v) in esperas {
        if !esperar_valor(ev, v, Duration::from_millis(tope)) {
            registro(&format!("encodeWaitForEvent: el evento no llegó a {v} en {tope} ms; sigue"));
        }
    }
    let de_cola = estado::<Cola>(cola).map(|c| c.conjuntos.as_slice()).unwrap_or(&[]);
    for &cj in de_cola.iter().chain(conjuntos) {
        if let Some(c) = estado::<Conjunto>(cj) {
            for &r in &c.hechas {
                if let Some(b) = estado::<Buffer>(r) {
                    clases::sincronizar_buffer(b);
                }
            }
        }
    }
}

/// Al acabar un command buffer: sus señales.
pub(crate) fn senalar(senales: &[(Id, u64)]) {
    for &(ev, v) in senales {
        poner_valor(ev, v);
    }
}

extern "C-unwind" fn cb_senal(this: Id, _cmd: Sel, ev: Id, v: u64) {
    if let (Some(c), false) = (estado::<CommandBuffer>(this), ev.is_null()) {
        c.senales.push((retener(ev), v));
    }
}
extern "C-unwind" fn cb_espera(this: Id, _cmd: Sel, ev: Id, v: u64) {
    if let (Some(c), false) = (estado::<CommandBuffer>(this), ev.is_null()) {
        c.esperas.push((retener(ev), v));
    }
}

// ------------------------------------------------------------------ residency sets

pub struct Conjunto {
    /// lo que tiene ahora (addAllocation: y removeAllocation:), retenido
    todas: Vec<Id>,
    /// lo que tenía en el último commit, retenido
    hechas: Vec<Id>,
    etiqueta: Id,
}
impl Drop for Conjunto {
    fn drop(&mut self) {
        for o in self.todas.drain(..).chain(self.hechas.drain(..)) {
            soltar(o);
        }
        soltar(self.etiqueta);
    }
}

extern "C-unwind" fn dev_conjunto(_this: Id, _cmd: Sel, desc: Id, error: *mut Id) -> Id {
    clases::limpiar_error(error);
    let Some(c) = CLASES.get() else { return std::ptr::null_mut() };
    let (etiqueta, capacidad): (Id, u64) = if desc.is_null() {
        (std::ptr::null_mut(), 0)
    } else {
        // SAFETY: desc es un MTLResidencySetDescriptor.
        unsafe { (objc::m0(objc::m0::<Id>(desc, "label"), "copy"), objc::m0(desc, "initialCapacity")) }
    };
    crear(&c.conjunto, Conjunto { todas: Vec::with_capacity(capacidad.min(4096) as usize), hechas: Vec::new(), etiqueta })
}

fn cj_poner(this: Id, r: Id) {
    let Some(c) = estado::<Conjunto>(this) else { return };
    if !r.is_null() && !c.todas.contains(&r) {
        c.todas.push(retener(r));
    }
}
fn cj_quitar(this: Id, r: Id) {
    let Some(c) = estado::<Conjunto>(this) else { return };
    if let Some(k) = c.todas.iter().position(|&x| x == r) {
        soltar(c.todas.remove(k));
    }
}
extern "C-unwind" fn cj_add(this: Id, _cmd: Sel, r: Id) {
    cj_poner(this, r);
}
extern "C-unwind" fn cj_add_varias(this: Id, _cmd: Sel, rs: *const Id, n: u64) {
    for k in 0..n as usize {
        // SAFETY: Metal da n recursos.
        cj_poner(this, unsafe { *rs.add(k) });
    }
}
extern "C-unwind" fn cj_remove(this: Id, _cmd: Sel, r: Id) {
    cj_quitar(this, r);
}
extern "C-unwind" fn cj_remove_varias(this: Id, _cmd: Sel, rs: *const Id, n: u64) {
    for k in 0..n as usize {
        // SAFETY: Metal da n recursos.
        cj_quitar(this, unsafe { *rs.add(k) });
    }
}
extern "C-unwind" fn cj_remove_todas(this: Id, _cmd: Sel) {
    if let Some(c) = estado::<Conjunto>(this) {
        for o in c.todas.drain(..) {
            soltar(o);
        }
    }
}
extern "C-unwind" fn cj_contiene(this: Id, _cmd: Sel, r: Id) -> Bool {
    estado::<Conjunto>(this).map(|c| c.todas.contains(&r) as Bool).unwrap_or(0)
}
extern "C-unwind" fn cj_cuantas(this: Id, _cmd: Sel) -> u64 {
    estado::<Conjunto>(this).map(|c| c.todas.len() as u64).unwrap_or(0)
}
extern "C-unwind" fn cj_todas(this: Id, _cmd: Sel) -> Id {
    let v: &[Id] = estado::<Conjunto>(this).map(|c| c.todas.as_slice()).unwrap_or(&[]);
    // SAFETY: +[NSArray arrayWithObjects:count:] con v.len() objetos.
    unsafe { objc::m2(objc::clase("NSArray") as Id, "arrayWithObjects:count:", v.as_ptr(), v.len() as u64) }
}
extern "C-unwind" fn cj_tam(this: Id, _cmd: Sel) -> u64 {
    let Some(c) = estado::<Conjunto>(this) else { return 0 };
    c.hechas
        .iter()
        // SAFETY: cada uno es un MTLAllocation (buffer, textura o heap).
        .map(|&r| unsafe { objc::m0::<u64>(r, if estado::<Heap>(r).is_some() { "size" } else { "allocatedSize" }) })
        .sum()
}
extern "C-unwind" fn cj_commit(this: Id, _cmd: Sel) {
    let Some(c) = estado::<Conjunto>(this) else { return };
    let nuevas: Vec<Id> = c.todas.iter().map(|&o| retener(o)).collect();
    for o in std::mem::replace(&mut c.hechas, nuevas) {
        soltar(o);
    }
}
extern "C-unwind" fn cj_etiqueta(this: Id, _cmd: Sel) -> Id {
    estado::<Conjunto>(this).map(|c| c.etiqueta).unwrap_or(std::ptr::null_mut())
}

fn poner_conjunto(lista: &mut Vec<Id>, cj: Id) {
    if !cj.is_null() && !lista.contains(&cj) {
        lista.push(retener(cj));
    }
}
fn quitar_conjunto(lista: &mut Vec<Id>, cj: Id) {
    if let Some(k) = lista.iter().position(|&x| x == cj) {
        soltar(lista.remove(k));
    }
}
fn de_a_varios(rs: *const Id, n: u64) -> Vec<Id> {
    // SAFETY: Metal da n objetos.
    (0..n as usize).map(|k| unsafe { *rs.add(k) }).collect()
}
extern "C-unwind" fn cola_add(this: Id, _cmd: Sel, cj: Id) {
    if let Some(c) = estado::<Cola>(this) {
        poner_conjunto(&mut c.conjuntos, cj);
    }
}
extern "C-unwind" fn cola_add_varios(this: Id, _cmd: Sel, cjs: *const Id, n: u64) {
    if let Some(c) = estado::<Cola>(this) {
        for cj in de_a_varios(cjs, n) {
            poner_conjunto(&mut c.conjuntos, cj);
        }
    }
}
extern "C-unwind" fn cola_remove(this: Id, _cmd: Sel, cj: Id) {
    if let Some(c) = estado::<Cola>(this) {
        quitar_conjunto(&mut c.conjuntos, cj);
    }
}
extern "C-unwind" fn cola_remove_varios(this: Id, _cmd: Sel, cjs: *const Id, n: u64) {
    if let Some(c) = estado::<Cola>(this) {
        for cj in de_a_varios(cjs, n) {
            quitar_conjunto(&mut c.conjuntos, cj);
        }
    }
}
extern "C-unwind" fn cb_usar(this: Id, _cmd: Sel, cj: Id) {
    if let Some(c) = estado::<CommandBuffer>(this) {
        poner_conjunto(&mut c.conjuntos, cj);
    }
}
extern "C-unwind" fn cb_usar_varios(this: Id, _cmd: Sel, cjs: *const Id, n: u64) {
    if let Some(c) = estado::<CommandBuffer>(this) {
        for cj in de_a_varios(cjs, n) {
            poner_conjunto(&mut c.conjuntos, cj);
        }
    }
}

// ------------------------------------------------------------------ registro

pub fn registrar(dispositivo: Class) {
    if CLASES.get().is_some() {
        return;
    }
    let valla: Vec<Metodo> = vec![
        ("label", clases::etiqueta::<Valla> as Imp, "@@:"),
        ("setLabel:", clases::poner_etiqueta::<Valla> as Imp, "v@:@"),
        ("device", clases::dispositivo as Imp, "@@:"),
    ];
    let evento: Vec<Metodo> = vec![
        ("label", clases::etiqueta::<Evento> as Imp, "@@:"),
        ("setLabel:", clases::poner_etiqueta::<Evento> as Imp, "v@:@"),
        ("device", clases::dispositivo as Imp, "@@:"),
    ];
    let mut compartido = evento.clone();
    compartido.extend([
        ("signaledValue", ev_valor as Imp, "Q@:"),
        ("setSignaledValue:", ev_poner_valor as Imp, "v@:Q"),
        ("notifyListener:atValue:block:", ev_escuchar as Imp, "v@:@Q@?"),
        ("waitUntilSignaledValue:timeoutMS:", ev_esperar as Imp, "c@:QQ"),
        ("newSharedEventHandle", ev_handle as Imp, "@@:"),
    ] as [Metodo; 5]);
    let conjunto: Vec<Metodo> = vec![
        ("addAllocation:", cj_add as Imp, "v@:@"),
        ("addAllocations:count:", cj_add_varias as Imp, "v@:^@Q"),
        ("removeAllocation:", cj_remove as Imp, "v@:@"),
        ("removeAllocations:count:", cj_remove_varias as Imp, "v@:^@Q"),
        ("removeAllAllocations", cj_remove_todas as Imp, "v@:"),
        ("containsAllocation:", cj_contiene as Imp, "c@:@"),
        ("allAllocations", cj_todas as Imp, "@@:"),
        ("allocationCount", cj_cuantas as Imp, "Q@:"),
        ("allocatedSize", cj_tam as Imp, "Q@:"),
        ("commit", cj_commit as Imp, "v@:"),
        ("requestResidency", clases::nada as Imp, "v@:"),
        ("endResidency", clases::nada as Imp, "v@:"),
        ("label", cj_etiqueta as Imp, "@@:"),
        ("device", clases::dispositivo as Imp, "@@:"),
    ];
    let handle: Vec<Metodo> = vec![
        ("label", handle_etiqueta as Imp, "@@:"),
        ("encodeWithCoder:", handle_encode as Imp, "v@:@"),
        ("initWithCoder:", handle_init_coder as Imp, "@@:@"),
    ];
    let handle_evento = nueva_clase_hija("MTLSharedEventHandle", "TahoeMTLSharedEventHandle", &["NSSecureCoding", "NSCoding"], &handle);
    // SAFETY: object_getClass sobre una Class da su metaclase, donde van los métodos de clase (+supportsSecureCoding).
    unsafe {
        let meta = objc::object_getClass(handle_evento.cls);
        if !meta.is_null() {
            objc::metodo(meta, "supportsSecureCoding", handle_secure_coding as Imp, "c@:");
        }
    }
    let _ = CLASES.set(Clases {
        valla: nueva_clase("TahoeMTLFence", &["MTLFence"], &valla),
        evento: nueva_clase("TahoeMTLEvent", &["MTLEvent"], &evento),
        evento_compartido: nueva_clase("TahoeMTLSharedEvent", &["MTLSharedEvent", "MTLEvent"], &compartido),
        handle_evento,
        conjunto: nueva_clase("TahoeMTLResidencySet", &["MTLResidencySet"], &conjunto),
    });
    let cl = clases::clases();
    let cr = clases_render();
    for (c, n, imp, tipos) in [
        (dispositivo, "heapBufferSizeAndAlignWithLength:options:", dev_tam_buffer as Imp, "{MTLSizeAndAlign=QQ}@:QQ"),
        (dispositivo, "heapTextureSizeAndAlignWithDescriptor:", dev_tam_textura as Imp, "{MTLSizeAndAlign=QQ}@:@"),
        (dispositivo, "currentAllocatedSize", dev_asignado as Imp, "Q@:"),
        (dispositivo, "newFence", dev_valla as Imp, "@@:"),
        (dispositivo, "newEvent", dev_evento as Imp, "@@:"),
        (dispositivo, "newSharedEvent", dev_evento_compartido as Imp, "@@:"),
        (dispositivo, "newSharedEventWithHandle:", dev_evento_con_handle as Imp, "@@:@"),
        (dispositivo, "newResidencySetWithDescriptor:error:", dev_conjunto as Imp, "@@:@^@"),
        (cl.heap.cls, "newBufferWithLength:options:", heap_buffer as Imp, "@@:QQ"),
        (cl.heap.cls, "newBufferWithLength:options:offset:", heap_buffer_off as Imp, "@@:QQQ"),
        (cl.heap.cls, "newTextureWithDescriptor:", heap_textura as Imp, "@@:@"),
        (cl.heap.cls, "newTextureWithDescriptor:offset:", heap_textura_off as Imp, "@@:@Q"),
        (cl.heap.cls, "usedSize", heap_usado as Imp, "Q@:"),
        (cl.heap.cls, "currentAllocatedSize", heap_asignado as Imp, "Q@:"),
        (cl.heap.cls, "maxAvailableSizeWithAlignment:", heap_disponible as Imp, "Q@:Q"),
        (cl.buffer.cls, "heap", rec_heap as Imp, "@@:"),
        (cl.buffer.cls, "heapOffset", rec_heap_off as Imp, "Q@:"),
        (cl.buffer.cls, "makeAliasable", rec_hacer_alias as Imp, "v@:"),
        (cl.buffer.cls, "isAliasable", rec_es_alias as Imp, "c@:"),
        (cr.textura.cls, "heap", rec_heap as Imp, "@@:"),
        (cr.textura.cls, "heapOffset", rec_heap_off as Imp, "Q@:"),
        (cr.textura.cls, "makeAliasable", rec_hacer_alias as Imp, "v@:"),
        (cr.textura.cls, "isAliasable", rec_es_alias as Imp, "c@:"),
        // (en cómputo los pone argumentos.rs)
        (cl.blit.cls, "updateFence:", enc_valla as Imp, "v@:@"),
        (cl.blit.cls, "waitForFence:", enc_valla as Imp, "v@:@"),
        (cr.encoder.cls, "updateFence:afterStages:", enc_valla_etapas as Imp, "v@:@Q"),
        (cr.encoder.cls, "waitForFence:beforeStages:", enc_valla_etapas as Imp, "v@:@Q"),
        (cl.cb.cls, "encodeSignalEvent:value:", cb_senal as Imp, "v@:@Q"),
        (cl.cb.cls, "encodeWaitForEvent:value:", cb_espera as Imp, "v@:@Q"),
        (cl.cb.cls, "useResidencySet:", cb_usar as Imp, "v@:@"),
        (cl.cb.cls, "useResidencySets:count:", cb_usar_varios as Imp, "v@:^@Q"),
        (cl.cola.cls, "addResidencySet:", cola_add as Imp, "v@:@"),
        (cl.cola.cls, "addResidencySets:count:", cola_add_varios as Imp, "v@:^@Q"),
        (cl.cola.cls, "removeResidencySet:", cola_remove as Imp, "v@:@"),
        (cl.cola.cls, "removeResidencySets:count:", cola_remove_varios as Imp, "v@:^@Q"),
    ] {
        objc::metodo(c, n, imp, tipos);
    }
}
