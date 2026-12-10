//! Tablas de funciones visibles: `MTLFunctionHandle`, `MTLVisibleFunctionTable` y cómo se ponen en los encoders.
//!
//! El servidor traduce las llamadas indirectas de un shader a una elección entre las linkedFunctions del pipeline, y
//! cada una tiene un número: 1 + su posición en esa lista (0 es nula). Una tabla es un buffer
//! `{u32 n, u32 0, n × u64 número}` que se pone en el índice de buffer donde el shader la espera.

use std::sync::OnceLock;

use crate::clases::{self, crear, estado, nueva_clase, soltar, Buffer, Clase, ConEtiqueta, Metodo, NSRange, Pipeline};
use crate::objc::{self, Id, Imp, Sel};
use crate::render::{clases_render, PipelineRender};

struct Clases {
    handle: Clase,
    tabla: Clase,
}
static CLASES: OnceLock<Clases> = OnceLock::new();

/// MTLFunctionTypeVisible
const TIPO_VISIBLE: u64 = 5;

pub struct Handle {
    numero: u64,
    funcion: Id,
}
impl Drop for Handle {
    fn drop(&mut self) {
        soltar(self.funcion);
    }
}

pub struct Tabla {
    buffer: Id,
    n: u64,
    etiqueta: Id,
}
impl ConEtiqueta for Tabla {
    fn etiqueta(&mut self) -> &mut Id {
        &mut self.etiqueta
    }
}
impl Drop for Tabla {
    fn drop(&mut self) {
        soltar(self.buffer);
        soltar(self.etiqueta);
    }
}

fn nuevo_handle(visibles: &[(u32, String)], f: Id) -> Id {
    let Some(nombre) = clases::nombre_funcion(f) else { return std::ptr::null_mut() };
    let Some(k) = visibles.iter().position(|v| *v == nombre) else {
        crate::registro(&format!("functionHandleWithFunction: «{}» no está en las linkedFunctions", nombre.1));
        return std::ptr::null_mut();
    };
    let Some(c) = CLASES.get() else { return std::ptr::null_mut() };
    let h = crear(&c.handle, Handle { numero: k as u64 + 1, funcion: clases::retener(f) });
    // el pipeline lo devuelve sin +1
    // SAFETY: objeto recién creado.
    unsafe { objc::m0::<Id>(h, "autorelease") }
}

fn nueva_tabla(d: Id) -> Id {
    // SAFETY: d es un MTLVisibleFunctionTableDescriptor.
    let n: u64 = if d.is_null() { 0 } else { unsafe { objc::m0(d, "functionCount") } };
    let mut datos = vec![0u8; 8 + 8 * n as usize];
    datos[..4].copy_from_slice(&(n as u32).to_le_bytes());
    let Ok(b) = clases::nuevo_buffer(datos.len(), 0, Some(&datos)) else { return std::ptr::null_mut() };
    let Some(c) = CLASES.get() else { return std::ptr::null_mut() };
    crear(&c.tabla, Tabla { buffer: b, n, etiqueta: std::ptr::null_mut() })
}

/// El buffer de una tabla (para ponerlo en un encoder).
fn buffer_de(t: Id) -> Option<Id> {
    estado::<Tabla>(t).map(|t| t.buffer)
}

fn poner(t: &mut Tabla, i: u64, h: Id) {
    if i >= t.n {
        return;
    }
    let numero = estado::<Handle>(h).map(|h| h.numero).unwrap_or(0);
    if let Some(b) = estado::<Buffer>(t.buffer) {
        let pos = 8 + 8 * i as usize;
        if pos + 8 <= b.len {
            // SAFETY: el buffer es de 8 + 8n bytes.
            unsafe { b.ptr.add(pos).cast::<u64>().write_unaligned(numero) };
        }
    }
}

// ------------------------------------------------------------------ métodos

extern "C-unwind" fn comp_handle(this: Id, _cmd: Sel, f: Id) -> Id {
    estado::<Pipeline>(this).map(|p| nuevo_handle(&p.visibles, f)).unwrap_or(std::ptr::null_mut())
}
extern "C-unwind" fn comp_tabla(_this: Id, _cmd: Sel, d: Id) -> Id {
    nueva_tabla(d)
}
/// MTLRenderStages: vertex 1, fragment 2.
extern "C-unwind" fn ren_handle(this: Id, _cmd: Sel, f: Id, etapa: u64) -> Id {
    let k = if etapa & 2 != 0 { 1 } else { 0 };
    estado::<PipelineRender>(this).map(|p| nuevo_handle(&p.visibles[k], f)).unwrap_or(std::ptr::null_mut())
}
extern "C-unwind" fn ren_tabla(_this: Id, _cmd: Sel, d: Id, _etapa: u64) -> Id {
    nueva_tabla(d)
}

extern "C-unwind" fn h_nombre(this: Id, _cmd: Sel) -> Id {
    // SAFETY: la función es un MTLFunction.
    estado::<Handle>(this).map(|h| unsafe { objc::m0::<Id>(h.funcion, "name") }).unwrap_or(std::ptr::null_mut())
}
extern "C-unwind" fn h_tipo(_this: Id, _cmd: Sel) -> u64 {
    TIPO_VISIBLE
}
extern "C-unwind" fn h_id(this: Id, _cmd: Sel) -> u64 {
    estado::<Handle>(this).map(|h| h.numero).unwrap_or(0)
}

extern "C-unwind" fn t_poner(this: Id, _cmd: Sel, h: Id, i: u64) {
    if let Some(t) = estado::<Tabla>(this) {
        poner(t, i, h);
    }
}
extern "C-unwind" fn t_poner_varias(this: Id, _cmd: Sel, hs: *const Id, r: NSRange) {
    if let Some(t) = estado::<Tabla>(this) {
        for k in 0..r.len {
            // SAFETY: Metal da r.len handles.
            poner(t, r.loc + k, if hs.is_null() { std::ptr::null_mut() } else { unsafe { *hs.add(k as usize) } });
        }
    }
}
extern "C-unwind" fn t_id(this: Id, _cmd: Sel) -> u64 {
    // SAFETY: el buffer es un MTLBuffer.
    buffer_de(this).map(|b| unsafe { objc::m0::<u64>(b, "gpuAddress") }).unwrap_or(0)
}
extern "C-unwind" fn t_cero(_this: Id, _cmd: Sel) -> u64 {
    0
}
extern "C-unwind" fn t_largo(this: Id, _cmd: Sel) -> u64 {
    estado::<Tabla>(this).map(|t| 8 + 8 * t.n).unwrap_or(0)
}

/// Pone el buffer de la tabla con el selector `sel` (setBuffer:offset:atIndex: o el de la etapa) del encoder.
fn poner_en(enc: Id, sel: &str, t: Id, i: u64) {
    if let Some(b) = buffer_de(t) {
        // SAFETY: el encoder es nuestro y responde a `sel`.
        unsafe { objc::m3::<Id, u64, u64, ()>(enc, sel, b, 0, i) };
    }
}
extern "C-unwind" fn enc_tabla(this: Id, _cmd: Sel, t: Id, i: u64) {
    poner_en(this, "setBuffer:offset:atIndex:", t, i);
}
extern "C-unwind" fn enc_tablas(this: Id, _cmd: Sel, ts: *const Id, r: NSRange) {
    for k in 0..r.len {
        // SAFETY: Metal da r.len tablas.
        poner_en(this, "setBuffer:offset:atIndex:", unsafe { *ts.add(k as usize) }, r.loc + k);
    }
}
extern "C-unwind" fn ren_vtabla(this: Id, _cmd: Sel, t: Id, i: u64) {
    poner_en(this, "setVertexBuffer:offset:atIndex:", t, i);
}
extern "C-unwind" fn ren_ftabla(this: Id, _cmd: Sel, t: Id, i: u64) {
    poner_en(this, "setFragmentBuffer:offset:atIndex:", t, i);
}
extern "C-unwind" fn ren_vtablas(this: Id, _cmd: Sel, ts: *const Id, r: NSRange) {
    for k in 0..r.len {
        // SAFETY: Metal da r.len tablas.
        poner_en(this, "setVertexBuffer:offset:atIndex:", unsafe { *ts.add(k as usize) }, r.loc + k);
    }
}
extern "C-unwind" fn ren_ftablas(this: Id, _cmd: Sel, ts: *const Id, r: NSRange) {
    for k in 0..r.len {
        // SAFETY: Metal da r.len tablas.
        poner_en(this, "setFragmentBuffer:offset:atIndex:", unsafe { *ts.add(k as usize) }, r.loc + k);
    }
}

/// newComputePipelineStateWithDescriptor:options:reflection:error: (computeFunction y linkedFunctions).
extern "C-unwind" fn dev_pipeline_desc(_this: Id, _cmd: Sel, d: Id, _opciones: u64, reflexion: *mut Id, error: *mut Id) -> Id {
    if !reflexion.is_null() {
        // SAFETY: parámetro de salida.
        unsafe { *reflexion = std::ptr::null_mut() };
    }
    if d.is_null() {
        clases::limpiar_error(error);
        return std::ptr::null_mut();
    }
    // SAFETY: d es un MTLComputePipelineDescriptor.
    unsafe {
        let f: Id = objc::m0(d, "computeFunction");
        let mut enlazadas = Vec::new();
        let lf: Id = objc::m0(d, "linkedFunctions");
        if !lf.is_null() {
            for lista in ["functions", "privateFunctions"] {
                let arr: Id = objc::m0(lf, lista);
                if arr.is_null() {
                    continue;
                }
                for i in 0..objc::m0::<u64>(arr, "count") {
                    enlazadas.push(objc::m1::<u64, Id>(arr, "objectAtIndex:", i));
                }
            }
        }
        clases::nuevo_pipeline_enlazado(f, &enlazadas, error)
    }
}

pub fn registrar(dispositivo: objc::Class) {
    if CLASES.get().is_some() {
        return;
    }
    let h: Vec<Metodo> = vec![
        ("name", h_nombre as Imp, "@@:"),
        ("functionType", h_tipo as Imp, "Q@:"),
        ("gpuResourceID", h_id as Imp, "{MTLResourceID=Q}@:"),
        ("device", clases::dispositivo as Imp, "@@:"),
    ];
    let t: Vec<Metodo> = vec![
        ("setFunction:atIndex:", t_poner as Imp, "v@:@Q"),
        ("setFunctions:withRange:", t_poner_varias as Imp, "v@:^@{_NSRange=QQ}"),
        ("gpuResourceID", t_id as Imp, "{MTLResourceID=Q}@:"),
        ("allocatedSize", t_largo as Imp, "Q@:"),
        ("storageMode", t_cero as Imp, "Q@:"),
        ("cpuCacheMode", t_cero as Imp, "Q@:"),
        ("hazardTrackingMode", t_cero as Imp, "Q@:"),
        ("resourceOptions", t_cero as Imp, "Q@:"),
        ("heap", t_cero as Imp, "@@:"),
        ("label", clases::etiqueta::<Tabla> as Imp, "@@:"),
        ("setLabel:", clases::poner_etiqueta::<Tabla> as Imp, "v@:@"),
        ("device", clases::dispositivo as Imp, "@@:"),
    ];
    let _ = CLASES.set(Clases {
        handle: nueva_clase("TahoeMTLFunctionHandle", &["MTLFunctionHandle"], &h),
        tabla: nueva_clase("TahoeMTLVisibleFunctionTable", &["MTLVisibleFunctionTable", "MTLResource"], &t),
    });
    let cl = clases::clases();
    let cr = clases_render();
    for (c, n, imp, tipos) in [
        (dispositivo, "newComputePipelineStateWithDescriptor:options:reflection:error:", dev_pipeline_desc as Imp, "@@:@Q^@^@"),
        (cl.pipeline.cls, "functionHandleWithFunction:", comp_handle as Imp, "@@:@"),
        (cl.pipeline.cls, "newVisibleFunctionTableWithDescriptor:", comp_tabla as Imp, "@@:@"),
        (cr.pipeline.cls, "functionHandleWithFunction:stage:", ren_handle as Imp, "@@:@Q"),
        (cr.pipeline.cls, "newVisibleFunctionTableWithDescriptor:stage:", ren_tabla as Imp, "@@:@Q"),
        (cl.computo.cls, "setVisibleFunctionTable:atBufferIndex:", enc_tabla as Imp, "v@:@Q"),
        (cl.computo.cls, "setVisibleFunctionTables:withBufferRange:", enc_tablas as Imp, "v@:^@{_NSRange=QQ}"),
        (cr.encoder.cls, "setVertexVisibleFunctionTable:atBufferIndex:", ren_vtabla as Imp, "v@:@Q"),
        (cr.encoder.cls, "setFragmentVisibleFunctionTable:atBufferIndex:", ren_ftabla as Imp, "v@:@Q"),
        (cr.encoder.cls, "setVertexVisibleFunctionTables:withBufferRange:", ren_vtablas as Imp, "v@:^@{_NSRange=QQ}"),
        (cr.encoder.cls, "setFragmentVisibleFunctionTables:withBufferRange:", ren_ftablas as Imp, "v@:^@{_NSRange=QQ}"),
    ] {
        objc::metodo(c, n, imp, tipos);
    }
}
