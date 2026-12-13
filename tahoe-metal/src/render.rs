//! Texturas, samplers y render: MTLTexture (también sobre IOSurface), MTLSamplerState, MTLRenderPipelineState y
//! MTLRenderCommandEncoder, más las function constants (newFunctionWithName:constantValues:error:).
//!
//! Las function constants se guardan en un objeto de Metal (MTLFunctionConstantValuesInternal) que no deja leerlas:
//! sus tres métodos de dar valores se interceptan y los valores se apuntan aquí, por objeto, antes de seguir.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void};
use std::sync::{Mutex, OnceLock};

use crate::canal::{self, protocolo};
use crate::clases::{self, crear, estado, limpiar_error, nueva_clase, nuevo_id, poner_error, retener, soltar, Clase, CommandBuffer, ConEtiqueta, Encoder, Funcion, Metodo};
use crate::objc::{self, Bool, Class, Id, Imp, Sel};
use crate::registro;
use protocolo::{clase, orden, tipo, Escritor};

extern "C" {
    fn dlopen(p: *const c_char, modo: c_int) -> *mut c_void;
    fn dlsym(h: *mut c_void, s: *const c_char) -> *mut c_void;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MTLRegion {
    pub x: u64,
    pub y: u64,
    pub z: u64,
    pub w: u64,
    pub h: u64,
    pub d: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MTLClearColor {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MTLViewport {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub zn: f64,
    pub zf: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MTLScissorRect {
    pub x: u64,
    pub y: u64,
    pub w: u64,
    pub h: u64,
}

pub struct ClasesRender {
    pub textura: Clase,
    pub sampler: Clase,
    pub pipeline: Clase,
    pub encoder: Clase,
}

static CLASES: OnceLock<ClasesRender> = OnceLock::new();

pub(crate) fn clases_render() -> &'static ClasesRender {
    CLASES.get().expect("clases de render sin registrar")
}

macro_rules! con_etiqueta {
    ($t:ty) => {
        impl ConEtiqueta for $t {
            fn etiqueta(&mut self) -> &mut Id {
                &mut self.etiqueta
            }
        }
    };
}

fn pedir(t: u32, cuerpo: &[u8]) -> Result<Vec<u8>, String> {
    let g = canal::gpu_ya().ok_or("sin servidor de GPU")?;
    let mut c = g.canal.lock().map_err(|_| "canal envenenado")?;
    c.pedir(t, cuerpo).map_err(|e| e.to_string())
}

// ------------------------------------------------------------------ texturas

pub struct Textura {
    pub id: u32,
    tipo: u64,
    formato: u64,
    ancho: u64,
    alto: u64,
    prof: u64,
    niveles: u64,
    capas: u64,
    muestras: u64,
    uso: u64,
    almacen: u64,
    purgeable: u64,
    /// `MTLTextureSwizzleChannels` empaquetado little-endian `[r, g, b, a]` (por omisión `[2, 3, 4, 5]`).
    swizzle: u32,
    superficie: Id,
    plano: u64,
    /// textura padre si es una vista (`newTextureViewWithPixelFormat:...`), retenida
    padre: Id,
    etiqueta: Id,
    /// el heap del que sale (o nada), con su sitio en él
    pub(crate) en_heap: Option<crate::memoria::EnHeap>,
}
con_etiqueta!(Textura);

impl Drop for Textura {
    fn drop(&mut self) {
        if self.padre.is_null() {
            crate::memoria::descontar(tam_estimado(self));
        }
        clases::liberar_en_servidor(clase::TEXTURA, self.id);
        if !self.superficie.is_null() {
            // SAFETY: IOSurface retenida al crear la textura (CFRetain/CFRelease son retain/release).
            unsafe { objc::m0::<()>(self.superficie, "release") };
        }
        soltar(self.padre);
        soltar(self.etiqueta);
    }
}

/// Funciones de IOSurface.framework.
fn iosurface(nombre: &std::ffi::CStr) -> *mut c_void {
    // SAFETY: dlopen/dlsym de un framework del sistema.
    unsafe { dlsym(dlopen(c"/System/Library/Frameworks/IOSurface.framework/IOSurface".as_ptr(), 2), nombre.as_ptr()) }
}

const SWIZZLE_IDENTIDAD: u32 = u32::from_le_bytes([2, 3, 4, 5]);

fn componer_swizzle(padre: u32, hijo: u32) -> u32 {
    let p = padre.to_le_bytes();
    let h = hijo.to_le_bytes();
    let map = |c: u8| match c {
        0 => 0,
        1 => 1,
        2 => p[0],
        3 => p[1],
        4 => p[2],
        5 => p[3],
        _ => c,
    };
    u32::from_le_bytes([map(h[0]), map(h[1]), map(h[2]), map(h[3])])
}

pub(crate) fn nueva_textura(desc: Id, superficie: Id, plano: u64) -> Id {
    // SAFETY: desc es un MTLTextureDescriptor (propiedades del protocolo).
    let (tipo, formato, mut ancho, mut alto, prof, niveles, capas, muestras, uso, almacen, swizzle): (u64, u64, u64, u64, u64, u64, u64, u64, u64, u64, u32) = unsafe {
        let swz = if objc::m1::<Sel, objc::Bool>(desc, "respondsToSelector:", objc::sel("swizzle")) != 0 {
            objc::m0::<u32>(desc, "swizzle")
        } else {
            SWIZZLE_IDENTIDAD
        };
        (
            objc::m0(desc, "textureType"),
            objc::m0(desc, "pixelFormat"),
            objc::m0(desc, "width"),
            objc::m0(desc, "height"),
            objc::m0(desc, "depth"),
            objc::m0(desc, "mipmapLevelCount"),
            objc::m0(desc, "arrayLength"),
            objc::m0(desc, "sampleCount"),
            objc::m0(desc, "usage"),
            objc::m0(desc, "storageMode"),
            swz,
        )
    };
    let mut ruta = String::new();
    let mut bpr = 0u64;
    let mut off = 0u64;
    if !superficie.is_null() {
        // SAFETY: funciones de IOSurface con sus firmas.
        unsafe {
            let id: extern "C" fn(Id) -> u32 = std::mem::transmute(iosurface(c"IOSurfaceGetID"));
            let nplanos: extern "C" fn(Id) -> u64 = std::mem::transmute(iosurface(c"IOSurfaceGetPlaneCount"));
            let fila: extern "C" fn(Id) -> u64 = std::mem::transmute(iosurface(c"IOSurfaceGetBytesPerRow"));
            let w: extern "C" fn(Id) -> u64 = std::mem::transmute(iosurface(c"IOSurfaceGetWidth"));
            let h: extern "C" fn(Id) -> u64 = std::mem::transmute(iosurface(c"IOSurfaceGetHeight"));
            let plantilla = canal::gpu_ya().map(|g| g.ruta_superficies.clone()).unwrap_or_default();
            ruta = plantilla.replace("%u", &id(superficie).to_string());
            if nplanos(superficie) > 0 {
                let fila_p: extern "C" fn(Id, u64) -> u64 = std::mem::transmute(iosurface(c"IOSurfaceGetBytesPerRowOfPlane"));
                let w_p: extern "C" fn(Id, u64) -> u64 = std::mem::transmute(iosurface(c"IOSurfaceGetWidthOfPlane"));
                let h_p: extern "C" fn(Id, u64) -> u64 = std::mem::transmute(iosurface(c"IOSurfaceGetHeightOfPlane"));
                let base: extern "C" fn(Id) -> *const u8 = std::mem::transmute(iosurface(c"IOSurfaceGetBaseAddress"));
                let base_p: extern "C" fn(Id, u64) -> *const u8 = std::mem::transmute(iosurface(c"IOSurfaceGetBaseAddressOfPlane"));
                let bp_fila = fila_p(superficie, plano);
                bpr = if bp_fila > 0 { bp_fila } else { fila(superficie) };
                if ancho == 0 {
                    ancho = w_p(superficie, plano);
                }
                if alto == 0 {
                    alto = h_p(superficie, plano);
                }
                let b0 = base(superficie) as usize;
                let bp = base_p(superficie, plano) as usize;
                if b0 != 0 && bp >= b0 {
                    off = (bp - b0) as u64;
                }
            } else {
                bpr = fila(superficie);
                if ancho == 0 {
                    ancho = w(superficie);
                }
                if alto == 0 {
                    alto = h(superficie);
                }
            }
        }
    }
    let id = nuevo_id();
    let mut e = Escritor::default();
    e.u32(id).u32(tipo as u32).u32(formato as u32).u32(ancho as u32).u32(alto as u32).u32(prof.max(1) as u32).u32(niveles.max(1) as u32).u32(capas.max(1) as u32).u32(uso as u32).texto(&ruta).u64(bpr).u32(muestras.max(1) as u32).u64(off).u32(swizzle);
    if let Err(er) = pedir(tipo::TEXTURA, &e.0) {
        registro(&format!("textura {ancho}x{alto} formato {formato}: {er}"));
        return std::ptr::null_mut();
    }
    let superficie = retener(superficie);
    let t = Textura { id, tipo, formato, ancho, alto, prof: prof.max(1), niveles: niveles.max(1), capas: capas.max(1), muestras: muestras.max(1), uso, almacen, purgeable: 2, swizzle, superficie, plano, padre: std::ptr::null_mut(), etiqueta: std::ptr::null_mut(), en_heap: None };
    crate::memoria::contar(tam_estimado(&t));
    crear(&clases_render().textura, t)
}

fn nueva_textura_vista(this: Id, formato: u64, tipo: u64, niveles: clases::NSRange, capas: clases::NSRange, swizzle_rel: u32) -> Id {
    let Some(orig) = estado::<Textura>(this) else { return std::ptr::null_mut() };
    let (padre_id, orig_ancho, orig_alto, orig_prof, orig_muestras, orig_uso, orig_almacen, orig_sup, orig_plano, orig_swizzle) =
        (orig.id, orig.ancho, orig.alto, orig.prof, orig.muestras, orig.uso, orig.almacen, orig.superficie, orig.plano, orig.swizzle);
    let swizzle = componer_swizzle(orig_swizzle, swizzle_rel);
    let n0 = niveles.loc.min(orig.niveles.saturating_sub(1));
    let nv = niveles.len.max(1).min(orig.niveles.saturating_sub(n0)).max(1);
    let c0 = capas.loc.min(orig.capas.saturating_sub(1));
    let cp = capas.len.max(1).min(orig.capas.saturating_sub(c0)).max(1);
    let id = nuevo_id();
    let mut e = Escritor::default();
    e.u32(id).u32(padre_id).u32(tipo as u32).u32(formato as u32).u32(n0 as u32).u32(nv as u32).u32(c0 as u32).u32(cp as u32).u32(swizzle);
    if let Err(er) = pedir(tipo::TEXTURA_VISTA, &e.0) {
        registro(&format!("vista de textura {padre_id} formato {formato}: {er}"));
        return std::ptr::null_mut();
    }
    let t = Textura {
        id,
        tipo,
        formato,
        ancho: (orig_ancho >> n0).max(1),
        alto: (orig_alto >> n0).max(1),
        prof: (orig_prof >> n0).max(1),
        niveles: nv,
        capas: cp,
        muestras: orig_muestras,
        uso: orig_uso,
        almacen: orig_almacen,
        purgeable: 2,
        swizzle,
        superficie: retener(orig_sup),
        plano: orig_plano,
        padre: retener(this),
        etiqueta: std::ptr::null_mut(),
        en_heap: None,
    };
    crear(&clases_render().textura, t)
}

extern "C-unwind" fn tex_vista_fmt(this: Id, _cmd: Sel, formato: u64) -> Id {
    let Some(t) = estado::<Textura>(this) else { return std::ptr::null_mut() };
    let (tipo, nv, cp) = (t.tipo, t.niveles, t.capas);
    nueva_textura_vista(this, formato, tipo, clases::NSRange { loc: 0, len: nv }, clases::NSRange { loc: 0, len: cp }, SWIZZLE_IDENTIDAD)
}

extern "C-unwind" fn tex_vista_rango(this: Id, _cmd: Sel, formato: u64, tipo: u64, niveles: clases::NSRange, capas: clases::NSRange) -> Id {
    nueva_textura_vista(this, formato, tipo, niveles, capas, SWIZZLE_IDENTIDAD)
}

extern "C-unwind" fn tex_vista_swizzle(this: Id, _cmd: Sel, formato: u64, tipo: u64, niveles: clases::NSRange, capas: clases::NSRange, swizzle: u32) -> Id {
    nueva_textura_vista(this, formato, tipo, niveles, capas, swizzle)
}

extern "C-unwind" fn tex_swizzle(this: Id, _cmd: Sel) -> u32 {
    estado::<Textura>(this).map(|t| t.swizzle).unwrap_or(SWIZZLE_IDENTIDAD)
}

extern "C-unwind" fn tex_padre(this: Id, _cmd: Sel) -> Id {
    estado::<Textura>(this).map(|t| t.padre).unwrap_or(std::ptr::null_mut())
}

extern "C-unwind" fn dev_textura(_this: Id, _cmd: Sel, desc: Id) -> Id {
    nueva_textura(desc, std::ptr::null_mut(), 0)
}
extern "C-unwind" fn buf_textura(this: Id, _cmd: Sel, desc: Id, offset: u64, bpr: u64) -> Id {
    let tex = nueva_textura(desc, std::ptr::null_mut(), 0);
    if tex.is_null() {
        return tex;
    }
    if let (Some(bu), Some(tx)) = (estado::<clases::Buffer>(this), estado::<Textura>(tex)) {
        clases::sincronizar_buffer(bu);
        let off = offset as usize;
        let fila = bpr as usize;
        let tam = fila.saturating_mul(tx.alto as usize);
        if off < bu.len && tam > 0 {
            let disp = (bu.len - off).min(tam);
            // SAFETY: bu.ptr es válido hasta bu.len.
            let datos = unsafe { std::slice::from_raw_parts(bu.ptr.add(off), disp) };
            let mut e = Escritor::default();
            e.u32(tx.id).u32(0).u32(0).u32(0).u32(0).u32(0).u32(tx.ancho as u32).u32(tx.alto as u32).u32(1).u32(bpr as u32).bytes(datos);
            if let Err(er) = pedir(tipo::TEXTURA_SUBIR, &e.0) {
                registro(&format!("buffer->textura subir: {er}"));
            }
        }
    }
    tex
}
extern "C-unwind" fn dev_textura_superficie(_this: Id, _cmd: Sel, desc: Id, sup: Id, plano: u64) -> Id {
    nueva_textura(desc, sup, plano)
}

macro_rules! getter {
    ($n:ident, $campo:ident) => {
        extern "C-unwind" fn $n(this: Id, _cmd: Sel) -> u64 {
            estado::<Textura>(this).map(|t| t.$campo).unwrap_or(0)
        }
    };
}
getter!(tex_tipo, tipo);
getter!(tex_formato, formato);
getter!(tex_ancho, ancho);
getter!(tex_alto, alto);
getter!(tex_prof, prof);
getter!(tex_niveles, niveles);
getter!(tex_capas, capas);
getter!(tex_muestras, muestras);
getter!(tex_uso, uso);
getter!(tex_almacen, almacen);
getter!(tex_plano, plano);

extern "C-unwind" fn tex_superficie(this: Id, _cmd: Sel) -> Id {
    estado::<Textura>(this).map(|t| t.superficie).unwrap_or(std::ptr::null_mut())
}
extern "C-unwind" fn tex_nil(_this: Id, _cmd: Sel) -> Id {
    std::ptr::null_mut()
}
extern "C-unwind" fn tex_no(_this: Id, _cmd: Sel) -> Bool {
    0
}

pub(crate) fn bytes_por_pixel(formato: u64) -> u64 {
    match formato {
        1 | 10..=14 | 253 => 1,
        20..=34 | 40..=43 => 2,
        53..=94 | 252 | 255 => 4,
        103..=115 | 260 => 8,
        123..=125 => 16,
        _ => 4,
    }
}

extern "C-unwind" fn tex_allocated(this: Id, _cmd: Sel) -> u64 {
    estado::<Textura>(this).map(|t| t.en_heap.as_ref().map(|h| h.tam).unwrap_or_else(|| tam_estimado(t))).unwrap_or(0)
}

fn tam_estimado(t: &Textura) -> u64 {
    let base = t.ancho.max(1)
        .saturating_mul(t.alto.max(1))
        .saturating_mul(t.prof.max(1))
        .saturating_mul(t.capas.max(1))
        .saturating_mul(t.muestras.max(1))
        .saturating_mul(bytes_por_pixel(t.formato));
    let total = if t.niveles > 1 { base.saturating_add(base / 3) } else { base };
    total.next_multiple_of(4096).max(4096)
}

extern "C-unwind" fn tex_purgeable(this: Id, _cmd: Sel, state: u64) -> u64 {
    let Some(t) = estado::<Textura>(this) else { return 2 };
    let prev = t.purgeable;
    if state != 1 {
        t.purgeable = if state == 4 { 4 } else { state.max(2) };
    }
    prev
}

fn subir(this: Id, r: MTLRegion, nivel: u64, capa: u64, p: *const u8, bpr: u64, bpi: u64) {
    let Some(t) = estado::<Textura>(this) else { return };
    let tam = if r.d > 1 { bpi * r.d } else { bpr * r.h.max(1) } as usize;
    // SAFETY: Metal garantiza los bytes de la región en p.
    let datos = unsafe { std::slice::from_raw_parts(p, tam) };
    let mut e = Escritor::default();
    e.u32(t.id).u32(nivel as u32).u32(capa as u32).u32(r.x as u32).u32(r.y as u32).u32(r.z as u32).u32(r.w as u32).u32(r.h as u32).u32(r.d.max(1) as u32).u32(bpr as u32).bytes(datos);
    if let Err(er) = pedir(tipo::TEXTURA_SUBIR, &e.0) {
        registro(&format!("replaceRegion: {er}"));
    }
}
extern "C-unwind" fn tex_reemplazar(this: Id, _cmd: Sel, r: MTLRegion, nivel: u64, p: *const u8, bpr: u64) {
    subir(this, r, nivel, 0, p, bpr, bpr * r.h);
}
extern "C-unwind" fn tex_reemplazar_capa(this: Id, _cmd: Sel, r: MTLRegion, nivel: u64, capa: u64, p: *const u8, bpr: u64, bpi: u64) {
    subir(this, r, nivel, capa, p, bpr, bpi);
}
fn bajar(this: Id, p: *mut u8, bpr: u64, r: MTLRegion, nivel: u64, capa: u64) {
    let Some(t) = estado::<Textura>(this) else { return };
    let mut e = Escritor::default();
    e.u32(t.id).u32(nivel as u32).u32(capa as u32).u32(r.x as u32).u32(r.y as u32).u32(r.w as u32).u32(r.h as u32).u32(bpr as u32);
    match pedir(tipo::TEXTURA_BAJAR, &e.0) {
        Ok(v) => {
            let mut l = protocolo::Lector::new(&v);
            if let Ok(b) = l.bytes() {
                // SAFETY: el destino tiene bpr × alto bytes.
                unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len().min((bpr * r.h) as usize)) };
            }
        }
        Err(er) => registro(&format!("getBytes: {er}")),
    }
}
extern "C-unwind" fn tex_obtener(this: Id, _cmd: Sel, p: *mut u8, bpr: u64, r: MTLRegion, nivel: u64) {
    bajar(this, p, bpr, r, nivel, 0);
}
extern "C-unwind" fn tex_obtener_capa(this: Id, _cmd: Sel, p: *mut u8, bpr: u64, _bpi: u64, r: MTLRegion, nivel: u64, capa: u64) {
    bajar(this, p, bpr, r, nivel, capa);
}

// ------------------------------------------------------------------ samplers

pub struct Sampler {
    pub id: u32,
    etiqueta: Id,
}
con_etiqueta!(Sampler);

impl Drop for Sampler {
    fn drop(&mut self) {
        clases::liberar_en_servidor(clase::SAMPLER, self.id);
        soltar(self.etiqueta);
    }
}

extern "C-unwind" fn dev_sampler(_this: Id, _cmd: Sel, d: Id) -> Id {
    let id = nuevo_id();
    let mut e = Escritor::default();
    // SAFETY: d es un MTLSamplerDescriptor.
    unsafe {
        let u = |s: &str| -> u32 { objc::m0::<u64>(d, s) as u32 };
        e.u32(id).u32(u("minFilter")).u32(u("magFilter")).u32(u("mipFilter")).u32(u("sAddressMode")).u32(u("tAddressMode")).u32(u("rAddressMode"));
        e.u32(objc::m0::<Bool>(d, "normalizedCoordinates") as u32).u32(u("maxAnisotropy"));
        e.u32(objc::m0::<f32>(d, "lodMinClamp").to_bits()).u32(objc::m0::<f32>(d, "lodMaxClamp").to_bits());
        e.u32(u("compareFunction")).u32(u("borderColor"));
    }
    if let Err(er) = pedir(tipo::SAMPLER, &e.0) {
        registro(&format!("sampler: {er}"));
        return std::ptr::null_mut();
    }
    crear(&clases_render().sampler, Sampler { id, etiqueta: std::ptr::null_mut() })
}

// ------------------------------------------------------------------ function constants

/// Valores dados a cada MTLFunctionConstantValues (por la dirección del objeto): índice (u32::MAX: por nombre), nombre,
/// MTLDataType y bytes.
type Constantes = Vec<(u32, String, u32, Vec<u8>)>;
static CONSTANTES: Mutex<Option<HashMap<usize, Constantes>>> = Mutex::new(None);
static ORIGINALES: OnceLock<[usize; 6]> = OnceLock::new();

/// Bytes de un valor de MTLDataType.
fn tam_tipo(t: u64) -> usize {
    match t {
        3..=6 => 4 * (t - 2) as usize,
        16..=19 => 2 * (t - 15) as usize,
        29..=36 => 4 * ((t - 29) % 4 + 1) as usize,
        37..=44 => 2 * ((t - 37) % 4 + 1) as usize,
        45..=56 => ((t - 45) % 4 + 1) as usize,
        81..=88 => 8 * ((t - 81) % 4 + 1) as usize,
        _ => 4,
    }
}

fn apuntar(obj: Id, indice: u32, nombre: String, tipo_d: u64, p: *const u8) {
    // SAFETY: Metal pasa un valor de ese tipo en p.
    let b = unsafe { std::slice::from_raw_parts(p, tam_tipo(tipo_d)) }.to_vec();
    if let Ok(mut g) = CONSTANTES.lock() {
        let v = g.get_or_insert_with(HashMap::new).entry(obj as usize).or_default();
        v.retain(|x| !(x.0 == indice && x.1 == nombre));
        v.push((indice, nombre, tipo_d as u32, b));
    }
}

extern "C-unwind" fn fc_indice(this: Id, cmd: Sel, p: *const u8, t: u64, i: u64) {
    apuntar(this, i as u32, String::new(), t, p);
    // SAFETY: la implementación original de Metal con la misma firma.
    unsafe {
        let f: extern "C-unwind" fn(Id, Sel, *const u8, u64, u64) = std::mem::transmute(ORIGINALES.get().unwrap()[0]);
        f(this, cmd, p, t, i)
    }
}
extern "C-unwind" fn fc_nombre(this: Id, cmd: Sel, p: *const u8, t: u64, n: Id) {
    apuntar(this, u32::MAX, objc::texto(n), t, p);
    // SAFETY: ver fc_indice.
    unsafe {
        let f: extern "C-unwind" fn(Id, Sel, *const u8, u64, Id) = std::mem::transmute(ORIGINALES.get().unwrap()[1]);
        f(this, cmd, p, t, n)
    }
}
extern "C-unwind" fn fc_rango(this: Id, cmd: Sel, p: *const u8, t: u64, r: clases::NSRange) {
    let paso = tam_tipo(t);
    for k in 0..r.len {
        // SAFETY: r.len valores consecutivos.
        apuntar(this, (r.loc + k) as u32, String::new(), t, unsafe { p.add(k as usize * paso) });
    }
    // SAFETY: ver fc_indice.
    unsafe {
        let f: extern "C-unwind" fn(Id, Sel, *const u8, u64, clases::NSRange) = std::mem::transmute(ORIGINALES.get().unwrap()[2]);
        f(this, cmd, p, t, r)
    }
}

fn olvidar(obj: Id) {
    if let Ok(mut g) = CONSTANTES.lock() {
        if let Some(m) = g.as_mut() {
            m.remove(&(obj as usize));
        }
    }
}

extern "C-unwind" fn fc_reset(this: Id, cmd: Sel) {
    olvidar(this);
    // SAFETY: implementación original de reset en MTLFunctionConstantValuesInternal.
    unsafe {
        let f: extern "C-unwind" fn(Id, Sel) = std::mem::transmute(ORIGINALES.get().unwrap()[4]);
        f(this, cmd)
    }
}

extern "C-unwind" fn fc_dealloc(this: Id, cmd: Sel) {
    olvidar(this);
    // SAFETY: implementación original de dealloc en MTLFunctionConstantValuesInternal.
    unsafe {
        let f: extern "C-unwind" fn(Id, Sel) = std::mem::transmute(ORIGINALES.get().unwrap()[5]);
        f(this, cmd)
    }
}

extern "C-unwind" fn fc_copiar(this: Id, cmd: Sel, zona: *mut c_void) -> Id {
    // SAFETY: copyWithZone: original de MTLFunctionConstantValuesInternal.
    let res: Id = unsafe {
        let f: extern "C-unwind" fn(Id, Sel, *mut c_void) -> Id = std::mem::transmute(ORIGINALES.get().unwrap()[3]);
        f(this, cmd, zona)
    };
    if !res.is_null() {
        if let Ok(mut g) = CONSTANTES.lock() {
            if let Some(m) = g.as_mut() {
                if let Some(v) = m.get(&(this as usize)).cloned() {
                    m.insert(res as usize, v);
                } else {
                    m.remove(&(res as usize));
                }
            }
        }
    }
    res
}

fn interceptar_constantes() {
    let cls = objc::clase("MTLFunctionConstantValuesInternal");
    if cls.is_null() {
        registro("no está MTLFunctionConstantValuesInternal: sin function constants");
        return;
    }
    // SAFETY: métodos existentes de esa clase; las nuevas implementaciones llaman a las originales.
    unsafe {
        let sup = objc::class_getSuperclass(cls);
        let m = |s: &str| objc::class_getInstanceMethod(cls, objc::sel(s));
        let propio = |s: &str| {
            let mm = m(s);
            let sm = if sup.is_null() { std::ptr::null_mut() } else { objc::class_getInstanceMethod(sup, objc::sel(s)) };
            if !mm.is_null() && mm != sm { mm } else { std::ptr::null_mut() }
        };
        let (a, b, c, d) = (
            m("setConstantValue:type:atIndex:"),
            m("setConstantValue:type:withName:"),
            m("setConstantValues:type:withRange:"),
            m("copyWithZone:"),
        );
        if a.is_null() || b.is_null() || c.is_null() || d.is_null() {
            registro("MTLFunctionConstantValuesInternal sin los métodos esperados");
            return;
        }
        let r = propio("reset");
        let dl = propio("dealloc");
        let _ = ORIGINALES.set([
            objc::method_getImplementation(a) as usize,
            objc::method_getImplementation(b) as usize,
            objc::method_getImplementation(c) as usize,
            objc::method_getImplementation(d) as usize,
            if r.is_null() { 0 } else { objc::method_getImplementation(r) as usize },
            if dl.is_null() { 0 } else { objc::method_getImplementation(dl) as usize },
        ]);
        objc::method_setImplementation(a, fc_indice as Imp);
        objc::method_setImplementation(b, fc_nombre as Imp);
        objc::method_setImplementation(c, fc_rango as Imp);
        objc::method_setImplementation(d, fc_copiar as Imp);
        if !r.is_null() {
            objc::method_setImplementation(r, fc_reset as Imp);
        }
        if !dl.is_null() {
            objc::method_setImplementation(dl, fc_dealloc as Imp);
        }
    }
}

/// Las constantes de un MTLFunctionConstantValues, serializadas como las pide el protocolo.
fn serializar_constantes(valores: Id) -> Vec<u8> {
    let v = CONSTANTES.lock().ok().and_then(|g| g.as_ref().and_then(|m| m.get(&(valores as usize)).cloned())).unwrap_or_default();
    let mut e = Escritor::default();
    e.u32(v.len() as u32);
    for (i, n, t, b) in v {
        e.u32(i);
        if i == u32::MAX {
            e.texto(&n);
        }
        e.u32(t).bytes(&b);
    }
    e.0
}

extern "C-unwind" fn bib_funcion_constantes(this: Id, cmd: Sel, nombre: Id, valores: Id, error: *mut Id) -> Id {
    limpiar_error(error);
    // SAFETY: newFunctionWithName: de nuestra biblioteca.
    let f: Id = unsafe { objc::m1(this, "newFunctionWithName:", nombre) };
    let _ = cmd;
    if f.is_null() {
        poner_error(error, &format!("la biblioteca no tiene «{}»", objc::texto(nombre)));
        return f;
    }
    if let Some(fs) = estado::<Funcion>(f) {
        fs.constantes = serializar_constantes(valores);
        fs.hash = clases::calcular_hash(fs.biblioteca, &fs.nombre, &fs.alias, &fs.constantes);
    }
    f
}

extern "C-unwind" fn bib_funcion_descriptor(this: Id, cmd: Sel, desc: Id, error: *mut Id) -> Id {
    limpiar_error(error);
    if desc.is_null() {
        poner_error(error, "MTLFunctionDescriptor nulo");
        return std::ptr::null_mut();
    }
    // SAFETY: desc es un MTLFunctionDescriptor (propiedades name, specializedName y constantValues).
    let (nombre, alias, valores): (Id, Id, Id) = unsafe { (objc::m0(desc, "name"), objc::m0(desc, "specializedName"), objc::m0(desc, "constantValues")) };
    let f = bib_funcion_constantes(this, cmd, nombre, valores, error);
    if let Some(fs) = estado::<Funcion>(f) {
        if !alias.is_null() {
            fs.alias = objc::texto(alias);
            fs.hash = clases::calcular_hash(fs.biblioteca, &fs.nombre, &fs.alias, &fs.constantes);
        }
    }
    f
}

// ------------------------------------------------------------------ pipeline de render

pub struct PipelineRender {
    pub id: u32,
    /// linkedFunctions del vertex y del fragment (biblioteca, nombre), en el orden de las tablas de funciones visibles
    pub visibles: [Vec<(u32, String)>; 2],
    etiqueta: Id,
}
con_etiqueta!(PipelineRender);

impl Drop for PipelineRender {
    fn drop(&mut self) {
        clases::liberar_en_servidor(clase::PIPELINE_RENDER, self.id);
        soltar(self.etiqueta);
    }
}

/// ¿Responde `o` al selector? (propiedades que no tienen todas las versiones de macOS)
fn responde(o: Id, sel: &str) -> bool {
    // SAFETY: respondsToSelector: es de NSObject.
    !o.is_null() && unsafe { objc::m1::<objc::Sel, Bool>(o, "respondsToSelector:", objc::sel(sel)) } != 0
}

/// Biblioteca, nombre y constantes de una función (o ceros si es nil).
fn funcion(f: Id, e: &mut Escritor) {
    match estado::<Funcion>(f) {
        Some(fs) => {
            let bib = estado::<clases::Biblioteca>(fs.biblioteca).map(|b| b.id).unwrap_or(0);
            e.u32(bib).texto(&fs.nombre);
            if fs.constantes.is_empty() {
                e.u32(0);
            } else {
                e.0.extend_from_slice(&fs.constantes);
            }
        }
        None => {
            e.u32(0).texto("").u32(0);
        }
    }
}

fn nuevo_pipeline_render(d: Id, error: *mut Id) -> Id {
    limpiar_error(error);
    let id = nuevo_id();
    let mut e = Escritor::default();
    let mut visibles: [Vec<(u32, String)>; 2] = Default::default();
    e.u32(id);
    // SAFETY: d es un MTLRenderPipelineDescriptor; sus subobjetos, los del protocolo.
    unsafe {
        funcion(objc::m0(d, "vertexFunction"), &mut e);
        funcion(objc::m0(d, "fragmentFunction"), &mut e);
        // atributos y layouts del vertex descriptor
        let vd: Id = objc::m0(d, "vertexDescriptor");
        let mut atributos = Vec::new();
        let mut layouts = Vec::new();
        if !vd.is_null() {
            let attrs: Id = objc::m0(vd, "attributes");
            for i in 0..31u64 {
                let a: Id = objc::m1(attrs, "objectAtIndexedSubscript:", i);
                let f: u64 = objc::m0(a, "format");
                if f != 0 {
                    atributos.push((i as u32, f as u32, objc::m0::<u64>(a, "offset") as u32, objc::m0::<u64>(a, "bufferIndex") as u32));
                }
            }
            let ls: Id = objc::m0(vd, "layouts");
            let mut usados: Vec<u32> = atributos.iter().map(|a| a.3).collect();
            usados.sort();
            usados.dedup();
            for b in usados {
                let lo: Id = objc::m1(ls, "objectAtIndexedSubscript:", b as u64);
                layouts.push((b, objc::m0::<u64>(lo, "stride") as u32, objc::m0::<u64>(lo, "stepFunction") as u32));
            }
        }
        e.u32(atributos.len() as u32);
        for (a, f, o, b) in atributos {
            e.u32(a).u32(f).u32(o).u32(b);
        }
        e.u32(layouts.len() as u32);
        for (b, s, f) in layouts {
            e.u32(b).u32(s).u32(f);
        }
        // colores: hasta el último con formato
        let cas: Id = objc::m0(d, "colorAttachments");
        let mut colores = Vec::new();
        for i in 0..8u64 {
            let c: Id = objc::m1(cas, "objectAtIndexedSubscript:", i);
            let f: u64 = objc::m0(c, "pixelFormat");
            let u = |s: &str| objc::m0::<u64>(c, s) as u32;
            colores.push((
                f as u32,
                objc::m0::<Bool>(c, "isBlendingEnabled") as u32,
                [u("sourceRGBBlendFactor"), u("destinationRGBBlendFactor"), u("rgbBlendOperation"), u("sourceAlphaBlendFactor"), u("destinationAlphaBlendFactor"), u("alphaBlendOperation")],
                u("writeMask"),
            ));
        }
        while colores.last().is_some_and(|c| c.0 == 0) {
            colores.pop();
        }
        e.u32(colores.len() as u32);
        for (f, act, fx, m) in colores {
            e.u32(f).u32(act);
            for x in fx {
                e.u32(x);
            }
            e.u32(m);
        }
        e.u32(objc::m0::<u64>(d, "depthAttachmentPixelFormat") as u32).u32(objc::m0::<u64>(d, "inputPrimitiveTopology") as u32);
        // funciones enlazadas (MTLLinkedFunctions: functions y privateFunctions) del vertex y del fragment: las que
        // resuelven las funciones externas de los shaders (`custom_fn.MTL_VISIBLE_FN_REF`)
        for (k, propiedad) in ["vertexLinkedFunctions", "fragmentLinkedFunctions"].into_iter().enumerate() {
            let mut fs: Vec<Id> = Vec::new();
            let lf: Id = if responde(d, propiedad) { objc::m0(d, propiedad) } else { std::ptr::null_mut() };
            if !lf.is_null() {
                for lista in ["functions", "privateFunctions"] {
                    let arr: Id = if responde(lf, lista) { objc::m0(lf, lista) } else { std::ptr::null_mut() };
                    if arr.is_null() {
                        continue;
                    }
                    for i in 0..objc::m0::<u64>(arr, "count") {
                        fs.push(objc::m1(arr, "objectAtIndex:", i));
                    }
                }
            }
            e.u32(fs.len() as u32);
            for f in fs {
                match estado::<Funcion>(f) {
                    Some(f_est) => {
                        let bib = estado::<clases::Biblioteca>(f_est.biblioteca).map(|b| b.id).unwrap_or(0);
                        let visible = if f_est.alias.is_empty() { &f_est.nombre } else { &f_est.alias };
                        visibles[k].push((bib, visible.clone()));
                        e.u32(bib).texto(&f_est.nombre).texto(visible);
                        if f_est.constantes.is_empty() {
                            e.u32(0);
                        } else {
                            e.0.extend_from_slice(&f_est.constantes);
                        }
                    }
                    None => {
                        visibles[k].push((0, String::new()));
                        e.u32(0).texto("").texto("").u32(0);
                    }
                }
            }
        }
        e.u32(objc::m0::<u64>(d, "stencilAttachmentPixelFormat") as u32);
        // muestras por píxel (rasterSampleCount; sampleCount es el nombre antiguo)
        let muestras: u64 = if responde(d, "rasterSampleCount") { objc::m0(d, "rasterSampleCount") } else if responde(d, "sampleCount") { objc::m0(d, "sampleCount") } else { 1 };
        e.u32(muestras.max(1) as u32);
    }
    match pedir(tipo::PIPELINE_RENDER, &e.0) {
        Ok(_) => crear(&clases_render().pipeline, PipelineRender { id, visibles, etiqueta: std::ptr::null_mut() }),
        Err(er) => {
            poner_error(error, &format!("pipeline de render: {er}"));
            std::ptr::null_mut()
        }
    }
}

extern "C-unwind" fn dev_pipeline_render(_this: Id, _cmd: Sel, d: Id, error: *mut Id) -> Id {
    nuevo_pipeline_render(d, error)
}
extern "C-unwind" fn dev_pipeline_render_opciones(_this: Id, _cmd: Sel, d: Id, _opciones: u64, reflexion: *mut Id, error: *mut Id) -> Id {
    if !reflexion.is_null() {
        // SAFETY: parámetro de salida.
        unsafe { *reflexion = std::ptr::null_mut() };
    }
    nuevo_pipeline_render(d, error)
}

// ------------------------------------------------------------------ encoder de render

fn ordenes(enc: Id) -> Option<&'static mut Escritor> {
    clases::ordenes(enc)
}

extern "C-unwind" fn cb_render(this: Id, _cmd: Sel, d: Id) -> Id {
    let Some(c) = estado::<CommandBuffer>(this) else { return std::ptr::null_mut() };
    let _ = c;
    let mut colores = Vec::new();
    let mut prof = [0u32; 12];
    // colores multimuestra que se resuelven (MTLStoreActionMultisampleResolve y StoreAndMultisampleResolve):
    // (color, textura, nivel, capa)
    let mut resolver: Vec<(u32, u32, u32, u32)> = Vec::new();
    // SAFETY: d es un MTLRenderPassDescriptor.
    unsafe {
        let cas: Id = objc::m0(d, "colorAttachments");
        for i in 0..8u64 {
            let a: Id = objc::m1(cas, "objectAtIndexedSubscript:", i);
            let t: Id = objc::m0(a, "texture");
            let Some(tx) = estado::<Textura>(t) else { continue };
            clases::retener_cb_obj(this, t);
            let cc: MTLClearColor = objc::m0_stret(a, "clearColor");
            let guardar = objc::m0::<u64>(a, "storeAction");
            // los colores del pase van seguidos (un hueco en Metal se queda fuera): el índice es el de la lista
            if matches!(guardar, 2 | 3) {
                let r: Id = objc::m0(a, "resolveTexture");
                if let Some(rx) = estado::<Textura>(r) {
                    clases::retener_cb_obj(this, r);
                    resolver.push((colores.len() as u32, rx.id, objc::m0::<u64>(a, "resolveLevel") as u32, objc::m0::<u64>(a, "resolveSlice") as u32));
                }
            }
            // con MultisampleResolve (2) solo queda lo resuelto: el color multimuestra no se guarda
            let guardar = (guardar != 0 && guardar != 2) as u32;
            colores.push((tx.id, objc::m0::<u64>(a, "level") as u32, objc::m0::<u64>(a, "slice") as u32, objc::m0::<u64>(a, "loadAction") as u32, guardar, [cc.r as f32, cc.g as f32, cc.b as f32, cc.a as f32]));
        }
        // profundidad y estarcido (orden::PROF_PASE)
        let mut prof_resolver: Option<(u32, u32, u32, u32)> = None;
        let da: Id = objc::m0(d, "depthAttachment");
        let dt: Id = if da.is_null() { std::ptr::null_mut() } else { objc::m0(da, "texture") };
        if let Some(tx) = estado::<Textura>(dt) {
            clases::retener_cb_obj(this, dt);
            let g = objc::m0::<u64>(da, "storeAction");
            if matches!(g, 2 | 3) {
                let rt: Id = objc::m0(da, "resolveTexture");
                if let Some(rx) = estado::<Textura>(rt) {
                    clases::retener_cb_obj(this, rt);
                    let modo = if responde(da, "depthResolveFilter") { objc::m0::<u64>(da, "depthResolveFilter") as u32 } else { 0 };
                    prof_resolver = Some((rx.id, objc::m0::<u64>(da, "resolveLevel") as u32, objc::m0::<u64>(da, "resolveSlice") as u32, modo));
                }
            }
            let guardar_d = if prof_resolver.is_some() { g == 3 } else { g != 0 };
            prof[..6].copy_from_slice(&[tx.id, objc::m0::<u64>(da, "level") as u32, objc::m0::<u64>(da, "slice") as u32, objc::m0::<u64>(da, "loadAction") as u32, guardar_d as u32, (objc::m0::<f64>(da, "clearDepth") as f32).to_bits()]);
        }
        let sa: Id = objc::m0(d, "stencilAttachment");
        let st: Id = if sa.is_null() { std::ptr::null_mut() } else { objc::m0(sa, "texture") };
        if let Some(tx) = estado::<Textura>(st) {
            clases::retener_cb_obj(this, st);
            let g = objc::m0::<u64>(sa, "storeAction");
            prof[6..].copy_from_slice(&[tx.id, objc::m0::<u64>(sa, "level") as u32, objc::m0::<u64>(sa, "slice") as u32, objc::m0::<u64>(sa, "loadAction") as u32, (g != 0) as u32, objc::m0::<u32>(sa, "clearStencil")]);
        }
        let _ = &prof_resolver;
    }
    // Nota: prof_resolver se relee fuera del bloque unsafe si hizo falta
    let prof_resolver: Option<(u32, u32, u32, u32)> = unsafe {
        let da: Id = objc::m0(d, "depthAttachment");
        if da.is_null() {
            None
        } else {
            let g = objc::m0::<u64>(da, "storeAction");
            if matches!(g, 2 | 3) {
                let rt: Id = objc::m0(da, "resolveTexture");
                estado::<Textura>(rt).map(|rx| {
                    let modo = if responde(da, "depthResolveFilter") { objc::m0::<u64>(da, "depthResolveFilter") as u32 } else { 0 };
                    (rx.id, objc::m0::<u64>(da, "resolveLevel") as u32, objc::m0::<u64>(da, "resolveSlice") as u32, modo)
                })
            } else {
                None
            }
        }
    };
    let enc = crear(&clases_render().encoder, Encoder::nuevo(this));
    if let Some(o) = ordenes(enc) {
        o.u32(orden::PASE).u32(colores.len() as u32);
        for (t, nivel, capa, carga, guardar, col) in colores {
            o.u32(t).u32(nivel).u32(capa).u32(carga).u32((guardar != 0) as u32);
            for x in col {
                o.u32(x.to_bits());
            }
        }
        if prof[0] != 0 || prof[6] != 0 {
            o.u32(orden::PROF_PASE);
            for x in prof {
                o.u32(x);
            }
        }
        if !resolver.is_empty() {
            o.u32(orden::RESOLVER).u32(resolver.len() as u32);
            for (c, t, nivel, capa) in resolver {
                o.u32(c).u32(t).u32(nivel).u32(capa);
            }
        }
        if let Some((t, nivel, capa, modo)) = prof_resolver {
            o.u32(orden::RESOLVER_PROF).u32(t).u32(nivel).u32(capa).u32(modo);
        }
    }
    // SAFETY: objeto recién creado.
    unsafe { objc::m0(enc, "autorelease") }
}

extern "C-unwind" fn ren_pipeline(this: Id, _cmd: Sel, p: Id) {
    clases::retener_en_cb(this, p);
    if let (Some(o), Some(pl)) = (ordenes(this), estado::<PipelineRender>(p)) {
        o.u32(orden::PIPELINE_RENDER).u32(pl.id);
    }
}
fn buffer_etapa(this: Id, etapa: u32, b: Id, off: u64, idx: u64) {
    clases::retener_en_cb(this, b);
    if let (Some(o), Some(bu)) = (ordenes(this), estado::<clases::Buffer>(b)) {
        clases::sincronizar_buffer(bu);
        if let Some(en) = estado::<Encoder>(this) {
            if let Some(x) = en.buffers.get_mut(etapa as usize).and_then(|e| e.get_mut(idx as usize)) {
                *x = bu.id;
            }
        }
        o.u32(orden::BUFFER_ETAPA).u32(etapa).u32(idx as u32).u32(bu.id).u64(off);
    }
}
/// setVertexBufferOffset:atIndex: y el de fragment: el buffer que ya tiene ese índice en este encoder.
fn buffer_offset_etapa(this: Id, etapa: u32, off: u64, idx: u64) {
    let bid = estado::<Encoder>(this).and_then(|en| en.buffers.get(etapa as usize).and_then(|e| e.get(idx as usize)).copied()).unwrap_or(0);
    if bid != 0 {
        if let Some(o) = ordenes(this) {
            o.u32(orden::BUFFER_ETAPA).u32(etapa).u32(idx as u32).u32(bid).u64(off);
        }
    }
}
fn bytes_etapa(this: Id, etapa: u32, p: *const u8, len: u64, idx: u64) {
    if let Some(o) = ordenes(this) {
        // SAFETY: Metal garantiza len bytes en p.
        let d = unsafe { std::slice::from_raw_parts(p, len as usize) };
        o.u32(orden::BYTES_ETAPA).u32(etapa).u32(idx as u32).bytes(d);
    }
}
fn textura_etapa(this: Id, etapa: u32, t: Id, idx: u64) {
    clases::retener_en_cb(this, t);
    if let (Some(o), Some(tx)) = (ordenes(this), estado::<Textura>(t)) {
        o.u32(orden::TEXTURA_ETAPA).u32(etapa).u32(idx as u32).u32(tx.id);
    }
}
fn sampler_etapa(this: Id, etapa: u32, s: Id, idx: u64) {
    clases::retener_en_cb(this, s);
    if let (Some(o), Some(sm)) = (ordenes(this), estado::<Sampler>(s)) {
        o.u32(orden::SAMPLER_ETAPA).u32(etapa).u32(idx as u32).u32(sm.id);
    }
}
extern "C-unwind" fn ren_vbuffer(this: Id, _cmd: Sel, b: Id, off: u64, i: u64) {
    buffer_etapa(this, 0, b, off, i);
}
extern "C-unwind" fn ren_fbuffer(this: Id, _cmd: Sel, b: Id, off: u64, i: u64) {
    buffer_etapa(this, 1, b, off, i);
}
extern "C-unwind" fn ren_vbuffer_off(this: Id, _cmd: Sel, off: u64, i: u64) {
    buffer_offset_etapa(this, 0, off, i);
}
extern "C-unwind" fn ren_fbuffer_off(this: Id, _cmd: Sel, off: u64, i: u64) {
    buffer_offset_etapa(this, 1, off, i);
}
extern "C-unwind" fn ren_barrera(_this: Id, _cmd: Sel, _scope: u64, _after: u64, _before: u64) {}
extern "C-unwind" fn buf_textura_lineal(this: Id, cmd: Sel, d: Id, off: u64, bpr: u64, _bpi: u64) -> Id {
    buf_textura(this, cmd, d, off, bpr)
}
extern "C-unwind" fn ren_vbytes(this: Id, _cmd: Sel, p: *const u8, n: u64, i: u64) {
    bytes_etapa(this, 0, p, n, i);
}
extern "C-unwind" fn ren_fbytes(this: Id, _cmd: Sel, p: *const u8, n: u64, i: u64) {
    bytes_etapa(this, 1, p, n, i);
}
extern "C-unwind" fn ren_vtextura(this: Id, _cmd: Sel, t: Id, i: u64) {
    textura_etapa(this, 0, t, i);
}
extern "C-unwind" fn ren_ftextura(this: Id, _cmd: Sel, t: Id, i: u64) {
    textura_etapa(this, 1, t, i);
}
extern "C-unwind" fn ren_vsampler(this: Id, _cmd: Sel, s: Id, i: u64) {
    sampler_etapa(this, 0, s, i);
}
extern "C-unwind" fn ren_fsampler(this: Id, _cmd: Sel, s: Id, i: u64) {
    sampler_etapa(this, 1, s, i);
}
extern "C-unwind" fn ren_viewport(this: Id, _cmd: Sel, v: MTLViewport) {
    if let Some(o) = ordenes(this) {
        o.u32(orden::VIEWPORT);
        for x in [v.x, v.y, v.w, v.h, v.zn, v.zf] {
            o.u32((x as f32).to_bits());
        }
    }
}
extern "C-unwind" fn ren_tijera(this: Id, _cmd: Sel, r: MTLScissorRect) {
    if let Some(o) = ordenes(this) {
        o.u32(orden::TIJERA).u32(r.x as u32).u32(r.y as u32).u32(r.w as u32).u32(r.h as u32);
    }
}
/// setCullMode: y setFrontFacingWinding: van juntos al servidor; cada encoder guarda los dos.
fn mandar_cull(this: Id) {
    let Some(e) = estado::<Encoder>(this) else { return };
    let (c, w) = (e.cull, e.sentido);
    if let Some(o) = ordenes(this) {
        o.u32(orden::CULL).u32(c).u32(w);
    }
}
extern "C-unwind" fn ren_cull(this: Id, _cmd: Sel, c: u64) {
    if let Some(e) = estado::<Encoder>(this) {
        e.cull = c as u32;
    }
    mandar_cull(this);
}
extern "C-unwind" fn ren_sentido(this: Id, _cmd: Sel, w: u64) {
    if let Some(e) = estado::<Encoder>(this) {
        e.sentido = w as u32;
    }
    mandar_cull(this);
}
extern "C-unwind" fn ren_relleno(this: Id, _cmd: Sel, m: u64) {
    if let Some(o) = ordenes(this) {
        o.u32(orden::RELLENO).u32(m as u32);
    }
}
extern "C-unwind" fn ren_prof_estado(this: Id, _cmd: Sel, ds: Id) {
    clases::retener_en_cb(this, ds);
    let Some(st) = estado::<DepthStencil>(ds) else { return };
    if let Some(o) = ordenes(this) {
        o.u32(orden::PROF_ESTADO);
        for x in st.datos {
            o.u32(x);
        }
    }
}
extern "C-unwind" fn ren_referencia(this: Id, _cmd: Sel, r: u32) {
    if let Some(o) = ordenes(this) {
        o.u32(orden::REFERENCIA).u32(r).u32(r);
    }
}
extern "C-unwind" fn ren_referencias(this: Id, _cmd: Sel, f: u32, b: u32) {
    if let Some(o) = ordenes(this) {
        o.u32(orden::REFERENCIA).u32(f).u32(b);
    }
}
extern "C-unwind" fn ren_sesgo(this: Id, _cmd: Sel, sesgo: f32, pendiente: f32, limite: f32) {
    if let Some(o) = ordenes(this) {
        o.u32(orden::SESGO).u32(sesgo.to_bits()).u32(pendiente.to_bits()).u32(limite.to_bits());
    }
}
fn dibujar(this: Id, prim: u64, primero: u64, cuenta: u64, inst: u64, pinst: u64) {
    if let Some(o) = ordenes(this) {
        o.u32(orden::DIBUJAR).u32(prim as u32).u32(primero as u32).u32(cuenta as u32).u32(inst as u32).u32(pinst as u32);
    }
}
extern "C-unwind" fn ren_dibujar(this: Id, _cmd: Sel, p: u64, primero: u64, cuenta: u64) {
    dibujar(this, p, primero, cuenta, 1, 0);
}
extern "C-unwind" fn ren_dibujar_inst(this: Id, _cmd: Sel, p: u64, primero: u64, cuenta: u64, inst: u64) {
    dibujar(this, p, primero, cuenta, inst, 0);
}
extern "C-unwind" fn ren_dibujar_inst_base(this: Id, _cmd: Sel, p: u64, primero: u64, cuenta: u64, inst: u64, base: u64) {
    dibujar(this, p, primero, cuenta, inst, base);
}
#[allow(clippy::too_many_arguments)]
fn dibujar_indices(this: Id, prim: u64, cuenta: u64, tipo_i: u64, b: Id, off: u64, inst: u64, base: i64, pinst: u64) {
    clases::retener_en_cb(this, b);
    if let (Some(o), Some(bu)) = (ordenes(this), estado::<clases::Buffer>(b)) {
        clases::sincronizar_buffer(bu);
        o.u32(orden::DIBUJAR_INDICES).u32(prim as u32).u32(cuenta as u32).u32(tipo_i as u32).u32(bu.id).u64(off).u32(inst as u32).u32(base as i32 as u32).u32(pinst as u32);
    }
}
extern "C-unwind" fn ren_indices(this: Id, _cmd: Sel, p: u64, n: u64, t: u64, b: Id, off: u64) {
    dibujar_indices(this, p, n, t, b, off, 1, 0, 0);
}
extern "C-unwind" fn ren_indices_inst(this: Id, _cmd: Sel, p: u64, n: u64, t: u64, b: Id, off: u64, inst: u64) {
    dibujar_indices(this, p, n, t, b, off, inst, 0, 0);
}
#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn ren_indices_inst_base(this: Id, _cmd: Sel, p: u64, n: u64, t: u64, b: Id, off: u64, inst: u64, base: i64, pinst: u64) {
    dibujar_indices(this, p, n, t, b, off, inst, base, pinst);
}
extern "C-unwind" fn ren_fin(this: Id, _cmd: Sel) {
    if let Some(o) = ordenes(this) {
        o.u32(orden::FIN_PASE);
    }
}
extern "C-unwind" fn ren_nada_u(_this: Id, _cmd: Sel, _x: u64) {}
extern "C-unwind" fn ren_nada_o(_this: Id, _cmd: Sel, _x: Id) {}
extern "C-unwind" fn ren_color(this: Id, _cmd: Sel, r: f32, g: f32, b: f32, a: f32) {
    if let Some(o) = ordenes(this) {
        o.u32(orden::COLOR_MEZCLA).u32(r.to_bits()).u32(g.to_bits()).u32(b.to_bits()).u32(a.to_bits());
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct MTLOrigin {
    x: u64,
    y: u64,
    z: u64,
}

#[allow(clippy::too_many_arguments)]
fn blit_copiar_buf_tex(this: Id, buf: Id, off: u64, bpr: u64, tam: clases::MTLSize, tex: Id, capa: u64, nivel: u64, origen: MTLOrigin) {
    clases::retener_en_cb(this, buf);
    clases::retener_en_cb(this, tex);
    if let (Some(o), Some(bu), Some(tx)) = (ordenes(this), estado::<clases::Buffer>(buf), estado::<Textura>(tex)) {
        clases::sincronizar_buffer(bu);
        o.u32(orden::COPIA_BUF_TEX)
            .u32(bu.id)
            .u64(off)
            .u32(bpr as u32)
            .u32(tx.id)
            .u32(capa as u32)
            .u32(nivel as u32)
            .u32(origen.x as u32)
            .u32(origen.y as u32)
            .u32(origen.z as u32)
            .u32(tam.w as u32)
            .u32(tam.h as u32)
            .u32(tam.d as u32);
    }
}

#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn blit_buf_a_tex(
    this: Id, _cmd: Sel,
    buf: Id, off: u64, bpr: u64, _bpi: u64, tam: clases::MTLSize,
    tex: Id, capa: u64, nivel: u64, origen: MTLOrigin,
) {
    blit_copiar_buf_tex(this, buf, off, bpr, tam, tex, capa, nivel, origen);
}

#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn blit_buf_a_tex_opt(
    this: Id, _cmd: Sel,
    buf: Id, off: u64, bpr: u64, _bpi: u64, tam: clases::MTLSize,
    tex: Id, capa: u64, nivel: u64, origen: MTLOrigin, _opts: u64,
) {
    blit_copiar_buf_tex(this, buf, off, bpr, tam, tex, capa, nivel, origen);
}

extern "C-unwind" fn blit_mipmaps(this: Id, _cmd: Sel, tex: Id) {
    clases::retener_en_cb(this, tex);
    if let (Some(o), Some(tx)) = (ordenes(this), estado::<Textura>(tex)) {
        o.u32(orden::MIPMAPS).u32(tx.id);
    }
}

#[allow(clippy::too_many_arguments)]
fn blit_copiar_tex_buf(this: Id, tex: Id, capa: u64, nivel: u64, origen: MTLOrigin, tam: clases::MTLSize, buf: Id, off: u64, bpr: u64) {
    clases::retener_en_cb(this, tex);
    clases::retener_en_cb(this, buf);
    clases::marcar_escrito_en_cb(this, buf);
    if let (Some(o), Some(tx), Some(bu)) = (ordenes(this), estado::<Textura>(tex), estado::<clases::Buffer>(buf)) {
        o.u32(orden::COPIA_TEX_BUF)
            .u32(tx.id)
            .u32(capa as u32)
            .u32(nivel as u32)
            .u32(origen.x as u32)
            .u32(origen.y as u32)
            .u32(origen.z as u32)
            .u32(tam.w as u32)
            .u32(tam.h as u32)
            .u32(tam.d as u32)
            .u32(bu.id)
            .u64(off)
            .u32(bpr as u32);
    }
}

#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn blit_tex_a_buf(
    this: Id, _cmd: Sel,
    tex: Id, capa: u64, nivel: u64, origen: MTLOrigin, tam: clases::MTLSize,
    buf: Id, off: u64, bpr: u64, _bpi: u64,
) {
    blit_copiar_tex_buf(this, tex, capa, nivel, origen, tam, buf, off, bpr);
}

#[allow(clippy::too_many_arguments)]
extern "C-unwind" fn blit_tex_a_buf_opt(
    this: Id, _cmd: Sel,
    tex: Id, capa: u64, nivel: u64, origen: MTLOrigin, tam: clases::MTLSize,
    buf: Id, off: u64, bpr: u64, _bpi: u64, _opts: u64,
) {
    blit_copiar_tex_buf(this, tex, capa, nivel, origen, tam, buf, off, bpr);
}

pub struct DepthStencil {
    etiqueta: Id,
    /// lo que va en orden::PROF_ESTADO: comparación, escribir y las dos caras del estarcido
    datos: [u32; 16],
}
con_etiqueta!(DepthStencil);
impl Drop for DepthStencil {
    fn drop(&mut self) {
        soltar(self.etiqueta);
    }
}
static CLASE_DS: OnceLock<Clase> = OnceLock::new();
/// MTLStencilDescriptor → {activo, comparación, fallo, fallo de profundidad, pasa, máscara de lectura y de escritura}.
/// Activo si hace algo (Metal pone por defecto «always» y «keep», que es como no tenerlo).
fn cara_estarcido(s: Id) -> [u32; 7] {
    if s.is_null() {
        return [0, 7, 0, 0, 0, 0xffff_ffff, 0xffff_ffff];
    }
    // SAFETY: s es un MTLStencilDescriptor.
    unsafe {
        let u = |x: &str| objc::m0::<u64>(s, x) as u32;
        let (c, f, fp, p) = (u("stencilCompareFunction"), u("stencilFailureOperation"), u("depthFailureOperation"), u("depthStencilPassOperation"));
        let activo = c != 7 || f != 0 || fp != 0 || p != 0;
        [activo as u32, c, f, fp, p, objc::m0::<u32>(s, "readMask"), objc::m0::<u32>(s, "writeMask")]
    }
}

extern "C-unwind" fn dev_depth_stencil(_this: Id, _cmd: Sel, d: Id) -> Id {
    let Some(c) = CLASE_DS.get() else { return std::ptr::null_mut() };
    let mut datos = [0u32; 16];
    datos[0] = 7;
    datos[2..9].copy_from_slice(&cara_estarcido(std::ptr::null_mut()));
    datos[9..16].copy_from_slice(&cara_estarcido(std::ptr::null_mut()));
    if !d.is_null() {
        // SAFETY: d es un MTLDepthStencilDescriptor.
        unsafe {
            datos[0] = objc::m0::<u64>(d, "depthCompareFunction") as u32;
            datos[1] = objc::m0::<Bool>(d, "isDepthWriteEnabled") as u32;
            datos[2..9].copy_from_slice(&cara_estarcido(objc::m0(d, "frontFaceStencil")));
            datos[9..16].copy_from_slice(&cara_estarcido(objc::m0(d, "backFaceStencil")));
        }
    }
    crear(c, DepthStencil { etiqueta: std::ptr::null_mut(), datos })
}

// ------------------------------------------------------------------ registro

pub fn registrar(dispositivo: Class) {
    if CLASES.get().is_some() {
        return;
    }
    interceptar_constantes();
    let disp = clases::dispositivo as Imp;
    let etq = |v: &mut Vec<Metodo>, l: Imp, s: Imp| {
        v.push(("label", l, "@@:"));
        v.push(("setLabel:", s, "v@:@"));
        v.push(("device", disp, "@@:"));
    };
    let mut textura: Vec<Metodo> = vec![
        ("textureType", tex_tipo as Imp, "Q@:"),
        ("pixelFormat", tex_formato as Imp, "Q@:"),
        ("width", tex_ancho as Imp, "Q@:"),
        ("height", tex_alto as Imp, "Q@:"),
        ("depth", tex_prof as Imp, "Q@:"),
        ("mipmapLevelCount", tex_niveles as Imp, "Q@:"),
        ("arrayLength", tex_capas as Imp, "Q@:"),
        ("sampleCount", tex_muestras as Imp, "Q@:"),
        ("usage", tex_uso as Imp, "Q@:"),
        ("storageMode", tex_almacen as Imp, "Q@:"),
        ("allocatedSize", tex_allocated as Imp, "Q@:"),
        ("setPurgeableState:", tex_purgeable as Imp, "Q@:Q"),
        ("iosurface", tex_superficie as Imp, "^v@:"),
        ("protectionOptions", clases::cero as Imp, "Q@:"),
        ("didModifyData", clases::nada as Imp, "v@:"),
        ("setResponsibleProcess:", clases::nada_u as Imp, "v@:i"),
        ("iosurfacePlane", tex_plano as Imp, "Q@:"),
        ("swizzle", tex_swizzle as Imp, "{?=CCCC}@:"),
        ("parentTexture", tex_padre as Imp, "@@:"),
        ("newTextureViewWithPixelFormat:", tex_vista_fmt as Imp, "@@:Q"),
        ("newTextureViewWithPixelFormat:textureType:levels:slices:", tex_vista_rango as Imp, "@@:QQ{_NSRange=QQ}{_NSRange=QQ}"),
        ("newTextureViewWithPixelFormat:textureType:levels:slices:swizzle:", tex_vista_swizzle as Imp, "@@:QQ{_NSRange=QQ}{_NSRange=QQ}{?=CCCC}"),
        ("buffer", tex_nil as Imp, "@@:"),
        ("rootResource", tex_nil as Imp, "@@:"),
        ("isFramebufferOnly", tex_no as Imp, "c@:"),
        ("replaceRegion:mipmapLevel:withBytes:bytesPerRow:", tex_reemplazar as Imp, "v@:{MTLRegion={MTLOrigin=QQQ}{MTLSize=QQQ}}Q^vQ"),
        ("replaceRegion:mipmapLevel:slice:withBytes:bytesPerRow:bytesPerImage:", tex_reemplazar_capa as Imp, "v@:{MTLRegion={MTLOrigin=QQQ}{MTLSize=QQQ}}QQ^vQQ"),
        ("getBytes:bytesPerRow:fromRegion:mipmapLevel:", tex_obtener as Imp, "v@:^vQ{MTLRegion={MTLOrigin=QQQ}{MTLSize=QQQ}}Q"),
        ("getBytes:bytesPerRow:bytesPerImage:fromRegion:mipmapLevel:slice:", tex_obtener_capa as Imp, "v@:^vQQ{MTLRegion={MTLOrigin=QQQ}{MTLSize=QQQ}}QQ"),
    ];
    etq(&mut textura, clases::etiqueta::<Textura> as Imp, clases::poner_etiqueta::<Textura> as Imp);
    let mut sampler: Vec<Metodo> = vec![];
    etq(&mut sampler, clases::etiqueta::<Sampler> as Imp, clases::poner_etiqueta::<Sampler> as Imp);
    let mut pipeline: Vec<Metodo> = vec![];
    etq(&mut pipeline, clases::etiqueta::<PipelineRender> as Imp, clases::poner_etiqueta::<PipelineRender> as Imp);
    let mut encoder: Vec<Metodo> = vec![
        ("setRenderPipelineState:", ren_pipeline as Imp, "v@:@"),
        ("setVertexBuffer:offset:atIndex:", ren_vbuffer as Imp, "v@:@QQ"),
        ("setFragmentBuffer:offset:atIndex:", ren_fbuffer as Imp, "v@:@QQ"),
        ("setVertexBufferOffset:atIndex:", ren_vbuffer_off as Imp, "v@:QQ"),
        ("setFragmentBufferOffset:atIndex:", ren_fbuffer_off as Imp, "v@:QQ"),
        ("memoryBarrierWithScope:afterStages:beforeStages:", ren_barrera as Imp, "v@:QQQ"),
        ("setVertexBytes:length:atIndex:", ren_vbytes as Imp, "v@:^vQQ"),
        ("setFragmentBytes:length:atIndex:", ren_fbytes as Imp, "v@:^vQQ"),
        ("setVertexTexture:atIndex:", ren_vtextura as Imp, "v@:@Q"),
        ("setFragmentTexture:atIndex:", ren_ftextura as Imp, "v@:@Q"),
        ("setVertexSamplerState:atIndex:", ren_vsampler as Imp, "v@:@Q"),
        ("setFragmentSamplerState:atIndex:", ren_fsampler as Imp, "v@:@Q"),
        ("setViewport:", ren_viewport as Imp, "v@:{MTLViewport=dddddd}"),
        ("setScissorRect:", ren_tijera as Imp, "v@:{MTLScissorRect=QQQQ}"),
        ("setCullMode:", ren_cull as Imp, "v@:Q"),
        ("setFrontFacingWinding:", ren_sentido as Imp, "v@:Q"),
        ("setTriangleFillMode:", ren_relleno as Imp, "v@:Q"),
        ("setDepthStencilState:", ren_prof_estado as Imp, "v@:@"),
        ("setStencilReferenceValue:", ren_referencia as Imp, "v@:I"),
        ("setStencilFrontReferenceValue:backReferenceValue:", ren_referencias as Imp, "v@:II"),
        ("setDepthBias:slopeScale:clamp:", ren_sesgo as Imp, "v@:fff"),
        ("setBlendColorRed:green:blue:alpha:", ren_color as Imp, "v@:ffff"),
        ("drawPrimitives:vertexStart:vertexCount:", ren_dibujar as Imp, "v@:QQQ"),
        ("drawPrimitives:vertexStart:vertexCount:instanceCount:", ren_dibujar_inst as Imp, "v@:QQQQ"),
        ("drawPrimitives:vertexStart:vertexCount:instanceCount:baseInstance:", ren_dibujar_inst_base as Imp, "v@:QQQQQ"),
        ("drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:", ren_indices as Imp, "v@:QQQ@Q"),
        ("drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:", ren_indices_inst as Imp, "v@:QQQ@QQ"),
        ("drawIndexedPrimitives:indexCount:indexType:indexBuffer:indexBufferOffset:instanceCount:baseVertex:baseInstance:", ren_indices_inst_base as Imp, "v@:QQQ@QQqQ"),
        ("endEncoding", ren_fin as Imp, "v@:"),
        ("pushDebugGroup:", ren_nada_o as Imp, "v@:@"),
        ("popDebugGroup", clases::nada as Imp, "v@:"),
        ("insertDebugSignpost:", ren_nada_o as Imp, "v@:@"),
    ];
    etq(&mut encoder, clases::etiqueta::<Encoder> as Imp, clases::poner_etiqueta::<Encoder> as Imp);
    let c = ClasesRender {
        textura: nueva_clase("TahoeMTLTexture", &["MTLTexture"], &textura),
        sampler: nueva_clase("TahoeMTLSamplerState", &["MTLSamplerState"], &sampler),
        pipeline: nueva_clase("TahoeMTLRenderPipelineState", &["MTLRenderPipelineState"], &pipeline),
        encoder: nueva_clase("TahoeMTLRenderCommandEncoder", &["MTLRenderCommandEncoder"], &encoder),
    };
    let _ = CLASES.set(c);
    // métodos nuevos en clases ya registradas: el dispositivo, la biblioteca y el command buffer
    for (n, imp, t) in [
        ("newTextureWithDescriptor:", dev_textura as Imp, "@@:@"),
        ("newTextureWithDescriptor:iosurface:plane:", dev_textura_superficie as Imp, "@@:@^vQ"),
        ("newSamplerStateWithDescriptor:", dev_sampler as Imp, "@@:@"),
        ("newRenderPipelineStateWithDescriptor:error:", dev_pipeline_render as Imp, "@@:@^@"),
        ("newRenderPipelineStateWithDescriptor:options:reflection:error:", dev_pipeline_render_opciones as Imp, "@@:@Q^@^@"),
    ] {
        objc::metodo(dispositivo, n, imp, t);
    }
    objc::metodo(clases::clases().biblioteca.cls, "newFunctionWithName:constantValues:error:", bib_funcion_constantes as Imp, "@@:@@^@");
    objc::metodo(clases::clases().biblioteca.cls, "newFunctionWithDescriptor:error:", bib_funcion_descriptor as Imp, "@@:@^@");
    let mut ds: Vec<Metodo> = Vec::new();
    etq(&mut ds, clases::etiqueta::<DepthStencil> as Imp, clases::poner_etiqueta::<DepthStencil> as Imp);
    let _ = CLASE_DS.set(nueva_clase("TahoeMTLDepthStencilState", &["MTLDepthStencilState"], &ds));
    objc::metodo(dispositivo, "newDepthStencilStateWithDescriptor:", dev_depth_stencil as Imp, "@@:@");
    objc::metodo(clases::clases().cb.cls, "renderCommandEncoderWithDescriptor:", cb_render as Imp, "@@:@");
    objc::metodo(clases::clases().buffer.cls, "newTextureWithDescriptor:offset:bytesPerRow:", buf_textura as Imp, "@@:@QQ");
    objc::metodo(clases::clases().buffer.cls, "newTiledTextureWithDescriptor:offset:bytesPerRow:", buf_textura as Imp, "@@:@QQ");
    objc::metodo(clases::clases().buffer.cls, "newLinearTextureWithDescriptor:offset:bytesPerRow:bytesPerImage:", buf_textura_lineal as Imp, "@@:@QQQ");
    objc::metodo(
        clases::clases().blit.cls,
        "copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
        blit_buf_a_tex as Imp,
        "v@:@QQQ{MTLSize=QQQ}@QQ{MTLOrigin=QQQ}",
    );
    objc::metodo(clases::clases().blit.cls, "generateMipmapsForTexture:", blit_mipmaps as Imp, "v@:@");
    objc::metodo(
        clases::clases().blit.cls,
        "copyFromBuffer:sourceOffset:sourceBytesPerRow:sourceBytesPerImage:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:options:",
        blit_buf_a_tex_opt as Imp,
        "v@:@QQQ{MTLSize=QQQ}@QQ{MTLOrigin=QQQ}Q",
    );
    objc::metodo(
        clases::clases().blit.cls,
        "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:",
        blit_tex_a_buf as Imp,
        "v@:@QQ{MTLOrigin=QQQ}{MTLSize=QQQ}@QQQ",
    );
    objc::metodo(
        clases::clases().blit.cls,
        "copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:options:",
        blit_tex_a_buf_opt as Imp,
        "v@:@QQ{MTLOrigin=QQQ}{MTLSize=QQQ}@QQQQ",
    );
}
