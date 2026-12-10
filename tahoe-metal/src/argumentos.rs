//! Argument buffers (tier 1, como los Mac con Intel) y lo que les rodea: `MTLArgumentEncoder`, `gpuResourceID`, los
//! `useResource:`/`useHeap:` de los encoders y las texturas y samplers de cómputo.
//!
//! En la memoria del argument buffer cada recurso ocupa 8 bytes: el número de la textura o del sampler en el servidor,
//! o `número de buffer << 32 | desplazamiento` (lo que dan `gpuResourceID` y `gpuAddress`). El servidor lo lee al
//! ejecutar el command buffer y enlaza el recurso donde lo espera el shader traducido (ver `spirv::Indirecto`).

use std::ffi::c_void;

use crate::canal::protocolo;
use crate::clases::{self, crear, estado, nueva_clase, pedir, retener_en_cb, sincronizar_buffer, Buffer, Clase, ConEtiqueta, Funcion, Metodo};
use crate::objc::{self, Class, Id, Imp, Sel};
use crate::registro;
use crate::render::{Sampler, Textura};
use protocolo::{orden, tipo, Escritor, Lector};

/// Un `[[id(n)]]` del argument buffer: `n` elementos de `elem` bytes desde `off`.
#[derive(Clone, Debug)]
struct Campo {
    id: u64,
    off: u64,
    elem: u64,
    n: u64,
}

pub struct ArgEncoder {
    /// De dónde sale la forma (biblioteca, función, índice de buffer, ruta de campos anidados), si es de una función
    origen: Option<(u32, String, u32, Vec<u32>)>,
    campos: Vec<Campo>,
    largo: u64,
    alin: u64,
    /// Memoria del argument buffer donde se escribe (contents + desplazamiento); nula hasta setArgumentBuffer.
    destino: *mut u8,
    etiqueta: Id,
}

impl ConEtiqueta for ArgEncoder {
    fn etiqueta(&mut self) -> &mut Id {
        &mut self.etiqueta
    }
}

impl Drop for ArgEncoder {
    fn drop(&mut self) {
        clases::soltar(self.etiqueta);
    }
}

static CLASE: std::sync::OnceLock<Clase> = std::sync::OnceLock::new();

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Rango {
    loc: u64,
    len: u64,
}

impl ArgEncoder {
    /// Dónde va el elemento `indice` (8 bytes de recurso o el dato).
    fn sitio(&self, indice: u64) -> Option<*mut u8> {
        if self.destino.is_null() {
            return None;
        }
        let c = self.campos.iter().find(|c| indice >= c.id && indice < c.id + c.n.max(1))?;
        let off = c.off + (indice - c.id) * c.elem;
        if off >= self.largo.max(c.off + c.elem) {
            return None;
        }
        // SAFETY: el programa da un argument buffer de al menos encodedLength bytes desde el desplazamiento.
        Some(unsafe { self.destino.add(off as usize) })
    }
    fn escribir(&self, indice: u64, h: u64) {
        match self.sitio(indice) {
            // SAFETY: ver `sitio`; puede no estar alineado.
            Some(p) => unsafe { std::ptr::write_unaligned(p.cast::<u64>(), h) },
            None => registro(&format!("MTLArgumentEncoder: índice {indice} sin sitio")),
        }
    }
}

fn nuevo(campos: Vec<Campo>, largo: u64, alin: u64) -> Id {
    nuevo_de(None, campos, largo, alin)
}
fn nuevo_de(origen: Option<(u32, String, u32, Vec<u32>)>, campos: Vec<Campo>, largo: u64, alin: u64) -> Id {
    crear(CLASE.get().expect("clase sin registrar"), ArgEncoder { origen, campos, largo, alin: alin.max(1), destino: std::ptr::null_mut(), etiqueta: std::ptr::null_mut() })
}

/// Lo que se escribe en el argument buffer para un recurso (0 si es nil o no es nuestro).
fn handle_buffer(b: Id, off: u64) -> u64 {
    match estado::<Buffer>(b) {
        Some(bu) => (bu.id as u64) << 32 | (off & 0xffff_ffff),
        None => 0,
    }
}
fn handle_textura(t: Id) -> u64 {
    estado::<Textura>(t).map(|t| t.id as u64).unwrap_or(0)
}
fn handle_sampler(s: Id) -> u64 {
    estado::<Sampler>(s).map(|s| s.id as u64).unwrap_or(0)
}

// ---------------------------------------------------------------- MTLArgumentEncoder

extern "C-unwind" fn ae_largo(this: Id, _cmd: Sel) -> u64 {
    estado::<ArgEncoder>(this).map(|a| a.largo).unwrap_or(0)
}
extern "C-unwind" fn ae_alin(this: Id, _cmd: Sel) -> u64 {
    estado::<ArgEncoder>(this).map(|a| a.alin).unwrap_or(1)
}
extern "C-unwind" fn ae_buffer_destino(this: Id, _cmd: Sel, b: Id, off: u64) {
    if let Some(a) = estado::<ArgEncoder>(this) {
        a.destino = if b.is_null() {
            std::ptr::null_mut()
        } else {
            // SAFETY: b es un MTLBuffer; contents es su memoria en la CPU.
            let p: *mut u8 = unsafe { objc::m0(b, "contents") };
            if p.is_null() { p } else { p.wrapping_add(off as usize) }
        };
    }
}
extern "C-unwind" fn ae_buffer_destino_elem(this: Id, cmd: Sel, b: Id, inicio: u64, elem: u64) {
    let paso = estado::<ArgEncoder>(this).map(|a| a.largo.next_multiple_of(a.alin)).unwrap_or(0);
    ae_buffer_destino(this, cmd, b, inicio + elem * paso);
}
extern "C-unwind" fn ae_buffer(this: Id, _cmd: Sel, b: Id, off: u64, i: u64) {
    if let Some(a) = estado::<ArgEncoder>(this) {
        a.escribir(i, handle_buffer(b, off));
    }
}
extern "C-unwind" fn ae_buffers(this: Id, _cmd: Sel, bs: *const Id, offs: *const u64, r: Rango) {
    if let Some(a) = estado::<ArgEncoder>(this) {
        for k in 0..r.len as usize {
            // SAFETY: Metal da r.len buffers y desplazamientos.
            let (b, o) = unsafe { (*bs.add(k), *offs.add(k)) };
            a.escribir(r.loc + k as u64, handle_buffer(b, o));
        }
    }
}
extern "C-unwind" fn ae_textura(this: Id, _cmd: Sel, t: Id, i: u64) {
    if let Some(a) = estado::<ArgEncoder>(this) {
        a.escribir(i, handle_textura(t));
    }
}
extern "C-unwind" fn ae_texturas(this: Id, _cmd: Sel, ts: *const Id, r: Rango) {
    if let Some(a) = estado::<ArgEncoder>(this) {
        for k in 0..r.len as usize {
            // SAFETY: Metal da r.len texturas.
            a.escribir(r.loc + k as u64, handle_textura(unsafe { *ts.add(k) }));
        }
    }
}
extern "C-unwind" fn ae_sampler(this: Id, _cmd: Sel, s: Id, i: u64) {
    if let Some(a) = estado::<ArgEncoder>(this) {
        a.escribir(i, handle_sampler(s));
    }
}
extern "C-unwind" fn ae_samplers(this: Id, _cmd: Sel, ss: *const Id, r: Rango) {
    if let Some(a) = estado::<ArgEncoder>(this) {
        for k in 0..r.len as usize {
            // SAFETY: Metal da r.len samplers.
            a.escribir(r.loc + k as u64, handle_sampler(unsafe { *ss.add(k) }));
        }
    }
}
extern "C-unwind" fn ae_dato(this: Id, _cmd: Sel, i: u64) -> *mut c_void {
    estado::<ArgEncoder>(this).and_then(|a| a.sitio(i)).map(|p| p.cast()).unwrap_or(std::ptr::null_mut())
}
/// Pipelines y command buffers indirectos dentro de un argument buffer: aún no.
extern "C-unwind" fn ae_sin_soporte(this: Id, cmd: Sel, _o: Id, i: u64) {
    registro(&format!("MTLArgumentEncoder {}: sin soporte aún (índice {i})", objc::nombre_sel(cmd)));
    if let Some(a) = estado::<ArgEncoder>(this) {
        a.escribir(i, 0);
    }
}
/// -[MTLArgumentEncoder newArgumentEncoderForBufferAtIndex:]: la forma del argument buffer al que apunta el campo
/// `i` (solo en encoders que salen de una función: la da el servidor siguiendo la ruta de campos).
extern "C-unwind" fn ae_anidado(this: Id, _cmd: Sel, i: u64) -> Id {
    let Some((bib, func, indice, mut ruta)) = estado::<ArgEncoder>(this).and_then(|a| a.origen.clone()) else {
        registro(&format!("newArgumentEncoderForBufferAtIndex:{i}: encoder sin función de origen, sin soporte aún"));
        return std::ptr::null_mut();
    };
    ruta.push(i as u32);
    pedir_forma(bib, &func, indice, ruta)
}

// ---------------------------------------------------------------- creación

/// Tamaño y alineación de un MTLDataType dentro de un argument buffer (los recursos, 8 bytes).
fn tam_dato(t: u64) -> (u64, u64) {
    let vec = |e: u64, n: u64| {
        let s = e * if n == 3 { 4 } else { n };
        (s, s)
    };
    match t {
        3..=6 => vec(4, t - 2),
        7..=15 => {
            let (c, r) = ((t - 7) / 3 + 2, (t - 7) % 3 + 2);
            let v = vec(4, r).0;
            (c * v, v)
        }
        16..=19 | 121..=124 => vec(2, if t >= 121 { t - 120 } else { t - 15 }),
        20..=28 => {
            let (c, r) = ((t - 20) / 3 + 2, (t - 20) % 3 + 2);
            let v = vec(2, r).0;
            (c * v, v)
        }
        29..=36 => vec(4, (t - 29) % 4 + 1),
        37..=44 => vec(2, (t - 37) % 4 + 1),
        45..=56 => vec(1, (t - 45) % 4 + 1),
        81..=88 => vec(8, (t - 81) % 4 + 1),
        _ => (8, 8),
    }
}

/// -[MTLDevice newArgumentEncoderWithArguments:]: los MTLArgumentDescriptor en orden de índice, con su alineación
/// natural (la de un struct de MSL con los campos en ese orden).
extern "C-unwind" fn dev_encoder_argumentos(_this: Id, _cmd: Sel, lista: Id) -> Id {
    // SAFETY: lista es un NSArray de MTLArgumentDescriptor.
    let mut ds: Vec<(u64, u64, u64)> = unsafe {
        let n: u64 = objc::m0(lista, "count");
        (0..n)
            .map(|k| {
                let d: Id = objc::m1(lista, "objectAtIndex:", k);
                (objc::m0::<u64>(d, "index"), objc::m0::<u64>(d, "dataType"), objc::m0::<u64>(d, "arrayLength"))
            })
            .collect()
    };
    ds.sort_by_key(|d| d.0);
    let (mut cursor, mut alin_max) = (0u64, 1u64);
    let mut campos = Vec::with_capacity(ds.len());
    for (id, t, n) in ds {
        let (s, a) = tam_dato(t);
        cursor = cursor.next_multiple_of(a);
        campos.push(Campo { id, off: cursor, elem: s, n: n.max(1) });
        cursor += s * n.max(1);
        alin_max = alin_max.max(a);
    }
    nuevo(campos, cursor.next_multiple_of(alin_max), alin_max)
}

/// -[MTLFunction newArgumentEncoderWithBufferIndex:]: la forma la da el servidor, del `air.struct_type_info` del
/// argumento.
extern "C-unwind" fn fun_encoder(this: Id, _cmd: Sel, indice: u64) -> Id {
    let Some(f) = estado::<Funcion>(this) else { return std::ptr::null_mut() };
    let bib = estado::<clases::Biblioteca>(f.biblioteca).map(|b| b.id).unwrap_or(0);
    pedir_forma(bib, &f.nombre.clone(), indice as u32, Vec::new())
}

/// Pide al servidor la forma del argument buffer `indice` de la función (o, con `ruta`, de uno anidado) y crea su
/// encoder.
fn pedir_forma(bib: u32, func: &str, indice: u32, ruta: Vec<u32>) -> Id {
    let mut e = Escritor::default();
    e.u32(bib).texto(func).u32(indice).u32(ruta.len() as u32);
    for &x in &ruta {
        e.u32(x);
    }
    let r = match pedir(tipo::ARGUMENTOS, &e.0) {
        Ok(r) => r,
        Err(er) => {
            registro(&format!("argument encoder {indice} {ruta:?} de {func}: {er}"));
            return std::ptr::null_mut();
        }
    };
    let mut l = Lector::new(&r);
    let leer = |l: &mut Lector| -> std::io::Result<(u64, u64, Vec<Campo>)> {
        let (tam, alin, n) = (l.u32()?, l.u32()?, l.u32()?);
        let mut campos = Vec::with_capacity(n as usize);
        for _ in 0..n {
            let (id, off, t, cu, clase) = (l.u32()?, l.u32()?, l.u32()?, l.u32()?, l.u32()?);
            let n = cu.max(1) as u64;
            // textura, sampler o buffer: 8 bytes cada elemento; un dato, su tamaño entre los elementos
            let elem = if (1..=3).contains(&clase) { 8 } else { t as u64 / n };
            campos.push(Campo { id: id as u64, off: off as u64, elem, n });
        }
        Ok((tam as u64, alin as u64, campos))
    };
    match leer(&mut l) {
        Ok((tam, alin, campos)) if !campos.is_empty() => nuevo_de(Some((bib, func.to_string(), indice, ruta)), campos, tam, alin),
        _ => {
            registro(&format!("argument encoder {indice} {ruta:?}: {func} no recibe un argument buffer ahí"));
            std::ptr::null_mut()
        }
    }
}
extern "C-unwind" fn fun_encoder_reflexion(this: Id, cmd: Sel, indice: u64, reflexion: *mut Id) -> Id {
    if !reflexion.is_null() {
        // SAFETY: puntero de salida que da el programa.
        unsafe { *reflexion = std::ptr::null_mut() };
    }
    fun_encoder(this, cmd, indice)
}

// ---------------------------------------------------------------- recursos

extern "C-unwind" fn tex_resource_id(this: Id, _cmd: Sel) -> u64 {
    handle_textura(this)
}
extern "C-unwind" fn smp_resource_id(this: Id, _cmd: Sel) -> u64 {
    handle_sampler(this)
}
extern "C-unwind" fn dev_tier(_this: Id, _cmd: Sel) -> u64 {
    0 // MTLArgumentBuffersTier1
}

// ---------------------------------------------------------------- encoders

/// Un recurso que usará la GPU por un argument buffer: se retiene hasta el final del command buffer y un buffer con
/// memoria del programa (newBufferWithBytesNoCopy) se copia a la compartida.
fn usar(enc: Id, r: Id) {
    retener_en_cb(enc, r);
    if let Some(b) = estado::<Buffer>(r) {
        sincronizar_buffer(b);
    }
}
extern "C-unwind" fn enc_usar(this: Id, _cmd: Sel, r: Id, _uso: u64) {
    usar(this, r);
}
extern "C-unwind" fn enc_usar_etapas(this: Id, _cmd: Sel, r: Id, _uso: u64, _etapas: u64) {
    usar(this, r);
}
extern "C-unwind" fn enc_usar_varios(this: Id, _cmd: Sel, rs: *const Id, n: u64, _uso: u64) {
    for k in 0..n as usize {
        // SAFETY: Metal da n recursos.
        usar(this, unsafe { *rs.add(k) });
    }
}
extern "C-unwind" fn enc_usar_varios_etapas(this: Id, cmd: Sel, rs: *const Id, n: u64, uso: u64, _etapas: u64) {
    enc_usar_varios(this, cmd, rs, n, uso);
}
extern "C-unwind" fn enc_heap(this: Id, _cmd: Sel, h: Id) {
    retener_en_cb(this, h);
}
extern "C-unwind" fn enc_heap_etapas(this: Id, _cmd: Sel, h: Id, _etapas: u64) {
    retener_en_cb(this, h);
}
extern "C-unwind" fn enc_heaps(this: Id, _cmd: Sel, hs: *const Id, n: u64) {
    for k in 0..n as usize {
        // SAFETY: Metal da n heaps.
        retener_en_cb(this, unsafe { *hs.add(k) });
    }
}
extern "C-unwind" fn enc_heaps_etapas(this: Id, cmd: Sel, hs: *const Id, n: u64, _etapas: u64) {
    enc_heaps(this, cmd, hs, n);
}

extern "C-unwind" fn comp_textura(this: Id, _cmd: Sel, t: Id, i: u64) {
    retener_en_cb(this, t);
    if let (Some(o), Some(tx)) = (clases::ordenes(this), estado::<Textura>(t)) {
        o.u32(orden::TEXTURA).u32(i as u32).u32(tx.id);
    }
}
extern "C-unwind" fn comp_texturas(this: Id, cmd: Sel, ts: *const Id, r: Rango) {
    for k in 0..r.len as usize {
        // SAFETY: Metal da r.len texturas.
        comp_textura(this, cmd, unsafe { *ts.add(k) }, r.loc + k as u64);
    }
}
extern "C-unwind" fn comp_sampler(this: Id, _cmd: Sel, s: Id, i: u64) {
    retener_en_cb(this, s);
    if let (Some(o), Some(sm)) = (clases::ordenes(this), estado::<Sampler>(s)) {
        o.u32(orden::SAMPLER).u32(i as u32).u32(sm.id);
    }
}
extern "C-unwind" fn comp_samplers(this: Id, cmd: Sel, ss: *const Id, r: Rango) {
    for k in 0..r.len as usize {
        // SAFETY: Metal da r.len samplers.
        comp_sampler(this, cmd, unsafe { *ss.add(k) }, r.loc + k as u64);
    }
}
extern "C-unwind" fn comp_buffers(this: Id, _cmd: Sel, bs: *const Id, offs: *const u64, r: Rango) {
    for k in 0..r.len as usize {
        // SAFETY: Metal da r.len buffers y desplazamientos.
        let (b, o) = unsafe { (*bs.add(k), *offs.add(k)) };
        retener_en_cb(this, b);
        if let (Some(or), Some(bu)) = (clases::ordenes(this), estado::<Buffer>(b)) {
            sincronizar_buffer(bu);
            or.u32(orden::BUFFER).u32((r.loc + k as u64) as u32).u32(bu.id).u64(o);
        }
    }
}

extern "C-unwind" fn comp_sampler_lod(this: Id, cmd: Sel, s: Id, _min: f32, _max: f32, i: u64) {
    comp_sampler(this, cmd, s, i);
}
extern "C-unwind" fn comp_dispatch_type(_this: Id, _cmd: Sel) -> u64 {
    0 // MTLDispatchTypeSerial
}
extern "C-unwind" fn nada_q(_this: Id, _cmd: Sel, _a: u64) {}
extern "C-unwind" fn nada_o(_this: Id, _cmd: Sel, _a: Id) {}
extern "C-unwind" fn nada_pq(_this: Id, _cmd: Sel, _a: *const Id, _b: u64) {}
extern "C-unwind" fn nada_ii(_this: Id, _cmd: Sel, _a: u32, _b: u32) {}
extern "C-unwind" fn nada_fff(_this: Id, _cmd: Sel, _a: f32, _b: f32, _c: f32) {}

pub fn registrar(dispositivo: Class) {
    if CLASE.get().is_some() {
        return;
    }
    let ae: Vec<Metodo> = vec![
        ("encodedLength", ae_largo as Imp, "Q@:"),
        ("alignment", ae_alin as Imp, "Q@:"),
        ("setArgumentBuffer:offset:", ae_buffer_destino as Imp, "v@:@Q"),
        ("setArgumentBuffer:startOffset:arrayElement:", ae_buffer_destino_elem as Imp, "v@:@QQ"),
        ("setBuffer:offset:atIndex:", ae_buffer as Imp, "v@:@QQ"),
        ("setBuffers:offsets:withRange:", ae_buffers as Imp, "v@:^@^Q{_NSRange=QQ}"),
        ("setTexture:atIndex:", ae_textura as Imp, "v@:@Q"),
        ("setTextures:withRange:", ae_texturas as Imp, "v@:^@{_NSRange=QQ}"),
        ("setSamplerState:atIndex:", ae_sampler as Imp, "v@:@Q"),
        ("setSamplerStates:withRange:", ae_samplers as Imp, "v@:^@{_NSRange=QQ}"),
        ("constantDataAtIndex:", ae_dato as Imp, "^v@:Q"),
        ("setRenderPipelineState:atIndex:", ae_sin_soporte as Imp, "v@:@Q"),
        ("setComputePipelineState:atIndex:", ae_sin_soporte as Imp, "v@:@Q"),
        ("setIndirectCommandBuffer:atIndex:", ae_sin_soporte as Imp, "v@:@Q"),
        ("newArgumentEncoderForBufferAtIndex:", ae_anidado as Imp, "@@:Q"),
        ("label", clases::etiqueta::<ArgEncoder> as Imp, "@@:"),
        ("setLabel:", clases::poner_etiqueta::<ArgEncoder> as Imp, "v@:@"),
        ("device", clases::dispositivo as Imp, "@@:"),
    ];
    let _ = CLASE.set(nueva_clase("TahoeMTLArgumentEncoder", &["MTLArgumentEncoder"], &ae));
    let cl = clases::clases();
    for (c, n, imp, t) in [
        (dispositivo, "newArgumentEncoderWithArguments:", dev_encoder_argumentos as Imp, "@@:@"),
        (dispositivo, "argumentBuffersSupport", dev_tier as Imp, "Q@:"),
        (cl.funcion.cls, "newArgumentEncoderWithBufferIndex:", fun_encoder as Imp, "@@:Q"),
        (cl.funcion.cls, "newArgumentEncoderWithBufferIndex:reflection:", fun_encoder_reflexion as Imp, "@@:Q^@"),
        (crate::render::clases_render().textura.cls, "gpuResourceID", tex_resource_id as Imp, "{MTLResourceID=Q}@:"),
        (crate::render::clases_render().sampler.cls, "gpuResourceID", smp_resource_id as Imp, "{MTLResourceID=Q}@:"),
        (cl.computo.cls, "setTexture:atIndex:", comp_textura as Imp, "v@:@Q"),
        (cl.computo.cls, "setTextures:withRange:", comp_texturas as Imp, "v@:^@{_NSRange=QQ}"),
        (cl.computo.cls, "setSamplerState:atIndex:", comp_sampler as Imp, "v@:@Q"),
        (cl.computo.cls, "setSamplerStates:withRange:", comp_samplers as Imp, "v@:^@{_NSRange=QQ}"),
        (cl.computo.cls, "setBuffers:offsets:withRange:", comp_buffers as Imp, "v@:^@^Q{_NSRange=QQ}"),
        (cl.computo.cls, "setSamplerState:lodMinClamp:lodMaxClamp:atIndex:", comp_sampler_lod as Imp, "v@:@ffQ"),
        (cl.computo.cls, "dispatchType", comp_dispatch_type as Imp, "Q@:"),
        (cl.computo.cls, "memoryBarrierWithScope:", nada_q as Imp, "v@:Q"),
        (cl.computo.cls, "memoryBarrierWithResources:count:", nada_pq as Imp, "v@:^@Q"),
        // sin estado de profundidad en el servidor todavía: se aceptan y no hacen nada, como setStencilReferenceValue:
        (crate::render::clases_render().encoder.cls, "setDepthBias:slopeScale:clamp:", nada_fff as Imp, "v@:fff"),
        (crate::render::clases_render().encoder.cls, "setDepthClipMode:", nada_q as Imp, "v@:Q"),
        (crate::render::clases_render().encoder.cls, "setStencilFrontReferenceValue:backReferenceValue:", nada_ii as Imp, "v@:II"),
    ] {
        objc::metodo(c, n, imp, t);
    }
    for c in [cl.computo.cls, crate::render::clases_render().encoder.cls] {
        for (n, imp, t) in [
            ("useResource:usage:", enc_usar as Imp, "v@:@Q"),
            ("useResource:usage:stages:", enc_usar_etapas as Imp, "v@:@QQ"),
            ("useResources:count:usage:", enc_usar_varios as Imp, "v@:^@QQ"),
            ("useResources:count:usage:stages:", enc_usar_varios_etapas as Imp, "v@:^@QQQ"),
            ("useHeap:", enc_heap as Imp, "v@:@"),
            ("useHeap:stages:", enc_heap_etapas as Imp, "v@:@Q"),
            ("useHeaps:count:", enc_heaps as Imp, "v@:^@Q"),
            ("useHeaps:count:stages:", enc_heaps_etapas as Imp, "v@:^@QQ"),
            // un command buffer se ejecuta entero y en orden en el servidor: las fences no hacen falta
            ("updateFence:", nada_o as Imp, "v@:@"),
            ("waitForFence:", nada_o as Imp, "v@:@"),
        ] {
            objc::metodo(c, n, imp, t);
        }
    }
}
