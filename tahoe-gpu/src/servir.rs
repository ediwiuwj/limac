//! `tahoe-gpu servir <socket>`: el servidor de GPU de Linux. Los drivers Metal de los procesos de macOS (tahoe-metal) se
//! conectan a este socket Unix y le piden lo que haga falta (ver protocolo.rs); este proceso es el único que usa Vulkan.
//!
//! Cada cliente (un proceso de macOS) tiene sus buffers (memoria compartida en /dev/shm, importada sin copias),
//! bibliotecas (metallib) y pipelines (AIR traducido a SPIR-V, uno por tamaño de grupo). Los command buffers se ejecutan
//! enteros al llegar, con espera (aún sin colas asíncronas).

use std::collections::HashMap;
use std::io::BufReader;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Arc, Mutex};

use ash::vk;

use crate::air::interp::V;
use crate::air::{self, spirv};
use crate::formatos;
use crate::metallib;
use crate::motor::{Buffer, Enlazado, Motor, PipelineComputo, Textura};
use crate::protocolo::{self, clase, orden, tipo, Escritor, Info, Lector};
use crate::render::{Atributo, Carga, ColorPase, DescRender, Dibujo, EnlaceVertices, Mezcla, PipelineRender, ProfEstado, ProfPase};
use crate::vk::Res;

pub fn servir(a: Vec<String>) -> Res<()> {
    let ruta = a.first().ok_or("uso: tahoe-gpu servir <socket>")?.clone();
    let motor = Arc::new(Mutex::new(Motor::new()?));
    let nombre = motor.lock().unwrap().gpu.name();
    let _ = std::fs::remove_file(&ruta);
    let l = UnixListener::bind(&ruta).map_err(|e| format!("{ruta}: {e}"))?;
    eprintln!("tahoe-gpu: sirviendo {nombre} en {ruta}");
    for c in l.incoming() {
        let Ok(c) = c else { continue };
        let m = motor.clone();
        std::thread::spawn(move || {
            let mut cl = Cliente { motor: m, buffers: HashMap::new(), bibliotecas: HashMap::new(), pipelines: HashMap::new(), texturas: HashMap::new(), samplers: HashMap::new(), renders: HashMap::new() };
            if let Err(e) = cl.atender(c) {
                if e.kind() != std::io::ErrorKind::UnexpectedEof {
                    eprintln!("tahoe-gpu: cliente: {e}");
                }
            }
            cl.soltar_todo();
        });
    }
    Ok(())
}

/// Memoria compartida proyectada y el VkBuffer que la importa.
struct BufferCompartido {
    ptr: *mut u8,
    len: usize,
    buf: Option<Buffer>,
}

struct Pipeline {
    /// nombre de la función de Metal (para la traza de TAHOE_GPU_TRAZA)
    nombre: String,
    traduccion: spirv::Traduccion,
    /// uno por tamaño de grupo (constantes de especialización 0-2)
    por_grupo: HashMap<[u32; 3], PipelineComputo>,
    /// la variante que lee los buffers desde un desplazamiento sin alinear (None si no se pudo traducir)
    desplazada: Option<spirv::Traduccion>,
    por_grupo_d: HashMap<[u32; 3], PipelineComputo>,
}

/// Lo que cada ranura de push constant suma a su buffer: el resto del desplazamiento que no se pudo enlazar
/// por estar sin alinear (`alin`). Las ranuras son los índices de Metal de `t.desplazamientos`.
fn deltas(t: &spirv::Traduccion, en: &Enlaces, alin: u64) -> Res<Vec<u32>> {
    t.desplazamientos
        .iter()
        .map(|i| match en.buffers.get(i) {
            Some(Origen::Buffer(_, off)) if off % alin != 0 => {
                if off % 4 != 0 {
                    return Err(format!("desplazamiento {off} del buffer {i} no es múltiplo de 4"));
                }
                Ok((off % alin) as u32)
            }
            _ => Ok(0),
        })
        .collect()
}

/// ¿Algún buffer que lee el shader está enlazado en un desplazamiento sin alinear?
fn sin_alinear(t: &spirv::Traduccion, en: &Enlaces, alin: u64) -> bool {
    t.enlaces.iter().any(|e| match &e.recurso {
        spirv::Recurso::Buffer { indice, .. } => matches!(en.buffers.get(indice), Some(Origen::Buffer(_, off)) if off % alin != 0),
        _ => false,
    })
}

/// Textura de Metal: imagen de Vulkan y, si es sobre una IOSurface, su memoria compartida (que se copia a la imagen antes
/// de usarla y de vuelta después de escribirla).
struct TexturaServidor {
    t: Textura,
    superficie: Option<(BufferCompartido, u64, u64)>,
    /// ruta, bpr y desplazamiento de la IOSurface (para vistas que comparten la misma textura)
    sup_info: Option<(String, u64, u64)>,
}

/// Pipeline de render: las dos etapas traducidas y su descripción; uno de Vulkan por topología.
struct Render {
    /// funciones de Metal vertex y fragment (para la traza de TAHOE_GPU_TRAZA)
    nombre: String,
    v: spirv::Traduccion,
    f: Option<spirv::Traduccion>,
    atributos: Vec<Atributo>,
    enlaces_vertices: Vec<EnlaceVertices>,
    colores: Vec<(vk::Format, Mezcla)>,
    /// formato del adjunto de profundidad/estarcido (UNDEFINED: sin él)
    formato_prof: vk::Format,
    /// muestras por píxel (rasterSampleCount)
    muestras: u32,
    por_topologia: HashMap<Variante, PipelineRender>,
    /// las dos etapas con desplazamientos de buffer sin alinear (None si no se pudieron traducir)
    desplazada: Option<(spirv::Traduccion, Option<spirv::Traduccion>)>,
    por_topologia_d: HashMap<Variante, PipelineRender>,
}

enum FuenteBiblioteca {
    Metallib(Vec<u8>),
    Stitched(HashMap<String, air::ir::Module>),
}

struct Cliente {
    motor: Arc<Mutex<Motor>>,
    buffers: HashMap<u32, BufferCompartido>,
    bibliotecas: HashMap<u32, FuenteBiblioteca>,
    pipelines: HashMap<u32, Pipeline>,
    texturas: HashMap<u32, TexturaServidor>,
    samplers: HashMap<u32, vk::Sampler>,
    renders: HashMap<u32, Render>,
}

/// Valor de una function constant: bytes y MTLDataType.
fn valor_constante(tipo: u32, b: &[u8]) -> V {
    let u = |k: usize, n: usize| -> u64 {
        let mut a = [0u8; 8];
        let s = b.get(k * n..k * n + n).unwrap_or(&[]);
        a[..s.len()].copy_from_slice(s);
        u64::from_le_bytes(a)
    };
    let vec = |n: usize, f: &dyn Fn(usize) -> V| if n == 1 { f(0) } else { V::Vec((0..n).map(f).collect()) };
    match tipo {
        3..=6 => vec((tipo - 2) as usize, &|k| V::Real(32, f32::from_bits(u(k, 4) as u32) as f64)),
        16..=19 => vec((tipo - 15) as usize, &|k| V::Real(16, crate::air::interp::f16_a_f32(u(k, 2) as u16) as f64)),
        29..=36 => vec(((tipo - 29) % 4 + 1) as usize, &|k| V::Int(32, u(k, 4))),
        37..=44 => vec(((tipo - 37) % 4 + 1) as usize, &|k| V::Int(16, u(k, 2))),
        45..=52 => vec(((tipo - 45) % 4 + 1) as usize, &|k| V::Int(8, u(k, 1))),
        53..=56 => vec((tipo - 52) as usize, &|k| V::Int(1, (u(k, 1) != 0) as u64)),
        81..=88 => vec(((tipo - 81) % 4 + 1) as usize, &|k| V::Int(64, u(k, 8))),
        _ => V::Int(32, u(0, 4)),
    }
}

/// Constantes por índice y por nombre (índice u32::MAX y el nombre).
type ConstantesLeidas = (HashMap<u32, V>, Vec<(String, V)>);

fn leer_constantes(l: &mut Lector) -> std::io::Result<ConstantesLeidas> {
    let n = l.u32()?;
    let mut c = HashMap::new();
    let mut por_nombre = Vec::new();
    for _ in 0..n {
        let i = l.u32()?;
        let nombre = if i == u32::MAX { l.texto()? } else { String::new() };
        let (t, b) = (l.u32()?, l.bytes()?);
        if i == u32::MAX {
            por_nombre.push((nombre, valor_constante(t, b)));
        } else {
            c.insert(i, valor_constante(t, b));
        }
    }
    Ok((c, por_nombre))
}

/// Proyecta un archivo de /dev/shm (buffers del driver e IOSurfaces).
fn proyectar(ruta: &str, len: Option<usize>) -> Res<(*mut u8, usize)> {
    if !ruta.starts_with("/dev/shm/") || ruta.contains("..") {
        return Err(format!("ruta no válida: {ruta}"));
    }
    let c = std::ffi::CString::new(ruta).map_err(|_| "ruta")?;
    // SAFETY: llamadas al sistema con argumentos válidos.
    unsafe {
        let fd = libc::open(c.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
        if fd < 0 {
            return Err(format!("{ruta}: {}", std::io::Error::last_os_error()));
        }
        let len = match len {
            Some(n) => n,
            None => {
                let mut st: libc::stat = std::mem::zeroed();
                libc::fstat(fd, &mut st);
                st.st_size as usize
            }
        }
        .next_multiple_of(4096)
        .max(4096);
        let p = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0);
        libc::close(fd);
        if p == libc::MAP_FAILED {
            return Err(format!("mmap de {ruta}: {}", std::io::Error::last_os_error()));
        }
        Ok((p.cast::<u8>(), len))
    }
}

fn info(m: &Motor) -> Info {
    let g = &m.gpu;
    let l = &g.props.limits;
    Info {
        version: protocolo::VERSION,
        nombre: format!("Tahoe GPU ({})", g.name()),
        registry_id: ((g.props.vendor_id as u64) << 32) | g.props.device_id as u64,
        max_buffer: (l.max_storage_buffer_range as u64).max(256 << 20),
        max_hilos_grupo: l.max_compute_work_group_invocations,
        memoria_grupo: l.max_compute_shared_memory_size,
        ancho_simd: 32,
    }
}

fn io(e: String) -> std::io::Error {
    std::io::Error::other(e)
}

impl Cliente {
    fn cargar_modulo(&self, bib: u32, func: &str) -> std::io::Result<air::ir::Module> {
        match self.bibliotecas.get(&bib).ok_or_else(|| io(format!("biblioteca {bib} desconocida")))? {
            FuenteBiblioteca::Metallib(datos) => {
                let b = metallib::Biblioteca::leer(datos).map_err(io)?;
                let f = b.funciones.iter().find(|f| f.nombre == func).ok_or_else(|| io(format!("la biblioteca no tiene «{func}»")))?;
                air::ir::leer(b.bitcode(f).map_err(io)?).map_err(io)
            }
            FuenteBiblioteca::Stitched(mapa) => {
                mapa.get(func).cloned().ok_or_else(|| io(format!("la biblioteca stitched no tiene «{func}»")))
            }
        }
    }

    fn atender(&mut self, c: UnixStream) -> std::io::Result<()> {
        let mut r = BufReader::new(c.try_clone()?);
        let mut w = c;
        loop {
            let (t, cuerpo) = protocolo::recibir(&mut r)?;
            let mut e = Escritor::default();
            match self.mensaje(t, &cuerpo, &mut e) {
                Ok(()) => protocolo::enviar(&mut w, t, &e.0)?,
                Err(err) => {
                    let mut e = Escritor::default();
                    e.texto(&err.to_string());
                    protocolo::enviar(&mut w, tipo::ERROR, &e.0)?;
                }
            }
        }
    }

    fn mensaje(&mut self, t: u32, cuerpo: &[u8], e: &mut Escritor) -> std::io::Result<()> {
        let mut l = Lector::new(cuerpo);
        match t {
            tipo::HOLA => {
                let v = l.u32()?;
                if v != protocolo::VERSION {
                    return Err(io(format!("versión del protocolo {v}; este servidor habla la {}", protocolo::VERSION)));
                }
                info(&self.motor.lock().unwrap()).escribir(e);
            }
            tipo::BUFFER => {
                let (id, len, ruta) = (l.u32()?, l.u64()? as usize, l.texto()?);
                self.buffer(id, len, &ruta).map_err(io)?;
            }
            tipo::LIBERAR => {
                let (c, id) = (l.u32()?, l.u32()?);
                match c {
                    clase::BUFFER => {
                        if let Some(b) = self.buffers.remove(&id) {
                            self.soltar_buffer(b);
                        }
                    }
                    clase::BIBLIOTECA => {
                        self.bibliotecas.remove(&id);
                    }
                    clase::PIPELINE => {
                        self.pipelines.remove(&id);
                    }
                    clase::TEXTURA => {
                        if let Some(t) = self.texturas.remove(&id) {
                            let m = self.motor.lock().unwrap();
                            t.t.destruir(&m);
                            if let Some((mut s, _, _)) = t.superficie {
                                if let Some(b) = s.buf.take() {
                                    b.destruir(&m);
                                }
                                // SAFETY: proyección de proyectar().
                                unsafe { libc::munmap(s.ptr.cast(), s.len) };
                            }
                        }
                    }
                    clase::SAMPLER => {
                        if let Some(sm) = self.samplers.remove(&id) {
                            // SAFETY: sampler de este dispositivo; los command buffers se ejecutan enteros con espera.
                            unsafe { self.motor.lock().unwrap().gpu.device.destroy_sampler(sm, None) };
                        }
                    }
                    clase::PIPELINE_RENDER => {
                        if let Some(r) = self.renders.remove(&id) {
                            let m = self.motor.lock().unwrap();
                            for (_, p) in r.por_topologia.into_iter().chain(r.por_topologia_d) {
                                p.destruir(&m);
                            }
                        }
                    }
                    _ => {}
                }
            }
            tipo::BIBLIOTECA => {
                let (id, datos) = (l.u32()?, l.bytes()?.to_vec());
                let b = metallib::Biblioteca::leer(&datos).map_err(io)?;
                e.u32(b.funciones.len() as u32);
                for f in &b.funciones {
                    e.texto(&f.nombre);
                }
                self.bibliotecas.insert(id, FuenteBiblioteca::Metallib(datos));
            }
            tipo::BIBLIOTECA_STITCHED => {
                let id = l.u32()?;
                let nf = l.u32()?;
                let mut fuentes: HashMap<String, air::ir::Module> = HashMap::new();
                for _ in 0..nf {
                    let (b, nombre, visible) = (l.u32()?, l.texto()?, l.texto()?);
                    let _ = leer_constantes(&mut l)?;
                    if b != 0 {
                        let mut o = self.cargar_modulo(b, &nombre)?;
                        if visible != nombre {
                            for f in &mut o.functions {
                                if !f.is_proto && f.name == nombre {
                                    f.name = visible.clone();
                                }
                            }
                        }
                        fuentes.insert(visible, o);
                    }
                }
                let ng = l.u32()?;
                let mut mapa: HashMap<String, air::ir::Module> = HashMap::new();
                let mut nombres: Vec<String> = Vec::with_capacity(ng as usize);
                for _ in 0..ng {
                    let gnombre = l.texto()?;
                    let es_kernel = l.u32()? != 0;
                    let nn = l.u32()?;
                    let mut nodos = Vec::with_capacity(nn as usize);
                    for _ in 0..nn {
                        let tipo = l.u32()?;
                        let cname = l.texto()?;
                        let na = l.u32()?;
                        let mut args = Vec::with_capacity(na as usize);
                        for _ in 0..na {
                            let clase = l.u32()?;
                            let a = l.u32()?;
                            let b = l.u32()?;
                            let c = l.u32()?;
                            args.push((clase, a, b, c));
                        }
                        nodos.push(air::NodoStitched { tipo, nombre: cname, args });
                    }
                    let grafo = air::GrafoStitched { nombre: gnombre.clone(), es_kernel, nodos };
                    let m = air::construir_stitched(&grafo, &fuentes).map_err(io)?;
                    nombres.push(gnombre.clone());
                    mapa.insert(gnombre, m);
                }
                e.u32(nombres.len() as u32);
                for n in &nombres {
                    e.texto(n);
                }
                self.bibliotecas.insert(id, FuenteBiblioteca::Stitched(mapa));
            }
            tipo::PIPELINE_COMPUTO => {
                let (id, bib, func) = (l.u32()?, l.u32()?, l.texto()?);
                let (cc, nc) = if l.quedan() >= 4 { leer_constantes(&mut l)? } else { Default::default() };
                // funciones enlazadas (linkedFunctions); los clientes viejos no las mandan
                let mut todas: Vec<(u32, String, String)> = Vec::new();
                if let Ok(n) = l.u32() {
                    for _ in 0..n {
                        let (b, nombre, visible) = (l.u32()?, l.texto()?, l.texto()?);
                        let _ = leer_constantes(&mut l)?;
                        todas.push((b, nombre, visible));
                    }
                }
                let modulo = |bib: u32, func: &str| -> std::io::Result<air::ir::Module> {
                    self.cargar_modulo(bib, func)
                };
                let mut m = modulo(bib, &func)?;
                let enlazadas: Vec<(String, air::ir::Module)> = todas
                    .iter()
                    .filter(|(b, _, _)| *b != 0)
                    .map(|(b, n, v)| {
                        let mut o = modulo(*b, n)?;
                        if v != n {
                            for f in &mut o.functions {
                                if !f.is_proto && f.name == *n {
                                    f.name = v.clone();
                                }
                            }
                        }
                        Ok((v.clone(), o))
                    })
                    .collect::<std::io::Result<_>>()?;
                air::enlazar_externas(&mut m, &enlazadas).map_err(|er| io(format!("{func}: {er}")))?;
                air::fijar_visibles(&mut m, &todas.iter().map(|(_, _, v)| v.clone()).collect::<Vec<_>>());
                let ent = air::entradas(&m).into_iter().next().ok_or_else(|| io("sin punto de entrada".into()))?;
                let mut constantes = cc;
                for fc in air::fc::constantes(&m) {
                    if let Some((_, v)) = nc.iter().find(|(n, _)| *n == fc.nombre) {
                        constantes.insert(fc.indice, v.clone());
                    }
                }
                let t = spirv::traducir(&m, &ent, &spirv::Opciones { constantes: constantes.clone(), ..Default::default() }).map_err(|er| io(format!("{func}: {er}")))?;
                let desplazada = spirv::traducir(&m, &ent, &spirv::Opciones { constantes, desplazamientos: true, ..Default::default() }).ok();
                let mm = self.motor.lock().unwrap();
                e.u32(32).u32(mm.gpu.props.limits.max_compute_work_group_invocations.min(1024)).u32(0);
                drop(mm);
                self.pipelines.insert(id, Pipeline { nombre: func.clone(), traduccion: t, por_grupo: HashMap::new(), desplazada, por_grupo_d: HashMap::new() });
            }
            tipo::ARGUMENTOS => {
                let (bib, func, indice) = (l.u32()?, l.texto()?, l.u32()?);
                // [opcional] la ruta de un argument buffer anidado: los ids de los campos de buffer que se siguen
                let mut ruta = Vec::new();
                if let Ok(n) = l.u32() {
                    for _ in 0..n {
                        ruta.push(l.u32()?);
                    }
                }
                let m = self.cargar_modulo(bib, &func)?;
                let forma = air::entradas(&m).first().and_then(|ent| air::campos_argumentos_ruta(&m, ent, indice, &ruta));
                let (tam, alin, campos) = forma.unwrap_or((0, 8, Vec::new()));
                e.u32(tam).u32(alin).u32(campos.len() as u32);
                for c in campos {
                    e.u32(c.id).u32(c.desplazamiento).u32(c.tamano).u32(c.cuenta).u32(c.clase);
                }
            }
            tipo::COMANDOS => {
                let ordenes = l.bytes()?.to_vec();
                match self.ejecutar(&ordenes) {
                    Ok(()) => {
                        e.u32(0).texto("");
                    }
                    Err(er) => {
                        eprintln!("tahoe-gpu: command buffer: {er}");
                        e.u32(1).texto(&er);
                    }
                }
            }
            tipo::TEXTURA => {
                let (id, t, f, w, h, d, nv, cp, us) = (l.u32()?, l.u32()?, l.u32()?, l.u32()?, l.u32()?, l.u32()?, l.u32()?, l.u32()?, l.u32()?);
                let _ = us;
                let (sup, bpr) = (l.texto()?, l.u64()?);
                let muestras = if l.quedan() >= 4 { l.u32()?.max(1) } else { 1 };
                let off = if l.quedan() >= 8 { l.u64()? } else { 0 };
                let swizzle = if l.quedan() >= 4 { l.u32()? } else { formatos::SWIZZLE_IDENTIDAD };
                self.textura(id, t, f, w, h, d.max(1), nv.max(1), cp.max(1), muestras, &sup, bpr, off, swizzle).map_err(io)?;
            }
            tipo::TEXTURA_VISTA => {
                let (id, padre, tipo, fmt, n0, nv, c0, cp) = (l.u32()?, l.u32()?, l.u32()?, l.u32()?, l.u32()?, l.u32()?, l.u32()?, l.u32()?);
                let swizzle = if l.quedan() >= 4 { l.u32()? } else { formatos::SWIZZLE_IDENTIDAD };
                self.textura_vista(id, padre, tipo, fmt, n0, nv, c0, cp, swizzle).map_err(io)?;
            }
            tipo::TEXTURA_SUBIR | tipo::TEXTURA_BAJAR => {
                let id = l.u32()?;
                let (nivel, capa, x, y) = (l.u32()?, l.u32()?, l.u32()?, l.u32()?);
                let (z, w, h, prof, bpr) = if t == tipo::TEXTURA_SUBIR { (l.u32()?, l.u32()?, l.u32()?, l.u32()?, l.u32()?) } else { (0, l.u32()?, l.u32()?, 1, l.u32()?) };
                let tx = self.texturas.get(&id).ok_or_else(|| io(format!("textura {id} desconocida")))?;
                let m = self.motor.lock().unwrap();
                let bpp = tx.t.bpp.max(1);
                let tam = (bpr as usize) * (h as usize) * (prof.max(1) as usize);
                let tmp = m.buffer(tam.max(16)).map_err(io)?;
                let fila = bpr / bpp;
                if t == tipo::TEXTURA_SUBIR {
                    let datos = l.bytes()?;
                    tmp.bytes()[..datos.len().min(tam)].copy_from_slice(&datos[..datos.len().min(tam)]);
                    m.copiar_region(&tx.t, &tmp, 0, fila, nivel, capa, [x as i32, y as i32, z as i32], [w, h, prof], true).map_err(io)?;
                    Self::sincronizar(&m, tx, false).map_err(io)?;
                } else {
                    Self::sincronizar(&m, tx, true).map_err(io)?;
                    m.copiar_region(&tx.t, &tmp, 0, fila, nivel, capa, [x as i32, y as i32, 0], [w, h, 1], false).map_err(io)?;
                    e.bytes(&tmp.bytes()[..tam]);
                }
                tmp.destruir(&m);
            }
            tipo::SAMPLER => {
                let id = l.u32()?;
                let (mn, mg, mp) = (l.u32()?, l.u32()?, l.u32()?);
                let dir = [l.u32()?, l.u32()?, l.u32()?];
                let (norm, aniso) = (l.u32()? != 0, l.u32()?);
                let lod = [f32::from_bits(l.u32()?), f32::from_bits(l.u32()?)];
                let (_cmp, borde) = (l.u32()?, l.u32()?);
                let s = self.motor.lock().unwrap().sampler_desc(mn, mg, mp, dir, norm, aniso, lod, borde).map_err(io)?;
                self.samplers.insert(id, s);
            }
            tipo::PIPELINE_RENDER => {
                let id = l.u32()?;
                let (bv, fv) = (l.u32()?, l.texto()?);
                let cv = leer_constantes(&mut l)?;
                let (bf, ff) = (l.u32()?, l.texto()?);
                let cf = leer_constantes(&mut l)?;
                let mut atributos = Vec::new();
                for _ in 0..l.u32()? {
                    let (a, f, off, b) = (l.u32()?, l.u32()?, l.u32()?, l.u32()?);
                    let formato = formatos::vertice(f).ok_or_else(|| io(format!("MTLVertexFormat {f} sin soporte")))?;
                    atributos.push(Atributo { location: a, buffer: b, formato, offset: off });
                }
                let mut enlaces_vertices = Vec::new();
                for _ in 0..l.u32()? {
                    let (b, paso, func) = (l.u32()?, l.u32()?, l.u32()?);
                    enlaces_vertices.push(EnlaceVertices { buffer: b, paso, por_instancia: func == 2 });
                }
                let mut colores = Vec::new();
                for _ in 0..l.u32()? {
                    let (f, activa) = (l.u32()?, l.u32()? != 0);
                    let mut fx = [0u32; 6];
                    for x in fx.iter_mut() {
                        *x = l.u32()?;
                    }
                    let mascara = l.u32()?;
                    let vf = formatos::pixel(f).map(|x| x.0).unwrap_or(vk::Format::B8G8R8A8_UNORM);
                    colores.push((
                        vf,
                        Mezcla {
                            activa,
                            src_color: formatos::factor(fx[0]),
                            dst_color: formatos::factor(fx[1]),
                            op_color: formatos::operacion(fx[2]),
                            src_alfa: formatos::factor(fx[3]),
                            dst_alfa: formatos::factor(fx[4]),
                            op_alfa: formatos::operacion(fx[5]),
                            mascara: formatos::mascara(mascara),
                        },
                    ));
                }
                let (fmt_prof, _topo) = (l.u32()?, l.u32()?);
                // funciones enlazadas (linkedFunctions) del vertex y del fragment; los clientes viejos no las mandan
                let mut enlazadas: [Vec<(u32, String, String)>; 2] = Default::default();
                let mut nombres_visibles: [Vec<String>; 2] = Default::default();
                for k in 0..2 {
                    let Ok(n) = l.u32() else { break };
                    for _ in 0..n {
                        let (b, nombre, visible) = (l.u32()?, l.texto()?, l.texto()?);
                        let _ = leer_constantes(&mut l)?;
                        nombres_visibles[k].push(visible.clone());
                        if b != 0 {
                            enlazadas[k].push((b, nombre, visible));
                        }
                    }
                }
                let modulo = |bib: u32, func: &str| -> std::io::Result<air::ir::Module> {
                    self.cargar_modulo(bib, func)
                };
                let modulos_enlazados = |k: usize| -> std::io::Result<Vec<(String, air::ir::Module)>> {
                    enlazadas[k]
                        .iter()
                        .map(|(b, n, v)| {
                            let mut o = modulo(*b, n)?;
                            if v != n {
                                for f in &mut o.functions {
                                    if !f.is_proto && f.name == *n {
                                        f.name = v.clone();
                                    }
                                }
                            }
                            Ok((v.clone(), o))
                        })
                        .collect()
                };
                let (en_v, en_f) = (modulos_enlazados(0)?, modulos_enlazados(1)?);
                let traducir = |bib: u32, func: &str, op: &spirv::Opciones, por_nombre: &[(String, V)]| -> std::io::Result<spirv::Traduccion> {
                    let mut m = modulo(bib, func)?;
                    air::enlazar_externas(&mut m, if op.set == 0 { &en_v } else { &en_f }).map_err(|er| io(format!("{func}: {er}")))?;
                    air::fijar_visibles(&mut m, &nombres_visibles[if op.set == 0 { 0 } else { 1 }]);
                    let ent = air::entradas(&m).into_iter().next().ok_or_else(|| io("sin punto de entrada".into()))?;
                    // las constantes por nombre, a su índice en esta función
                    let mut op2 = spirv::Opciones { constantes: op.constantes.clone(), varyings: op.varyings.clone(), set: op.set, desplazamientos: op.desplazamientos };
                    for fc in air::fc::constantes(&m) {
                        if let Some((_, v)) = por_nombre.iter().find(|(n, _)| *n == fc.nombre) {
                            op2.constantes.insert(fc.indice, v.clone());
                        }
                    }
                    spirv::traducir(&m, &ent, &op2).map_err(|er| io(format!("{func}: {er}")))
                };
                let (cv, nv) = cv;
                let (cf, nf) = cf;
                let mut variantes = Vec::new();
                for desplazamientos in [false, true] {
                    let par = (|| -> std::io::Result<_> {
                        let v = traducir(bv, &fv, &spirv::Opciones { constantes: cv.clone(), set: 0, desplazamientos, ..Default::default() }, &nv)?;
                        let f = if bf != 0 {
                            let varyings: HashMap<String, u32> = v.varyings.iter().cloned().collect();
                            Some(traducir(bf, &ff, &spirv::Opciones { constantes: cf.clone(), varyings, set: 1, desplazamientos }, &nf)?)
                        } else {
                            None
                        };
                        Ok((v, f))
                    })();
                    variantes.push(par);
                }
                let desplazada = variantes.pop().and_then(|x| x.ok());
                let (v, f) = variantes.pop().unwrap()?;
                // formato de estarcido (después de las funciones enlazadas; los clientes viejos no lo mandan). Con los dos, el
                // de profundidad (en Metal suelen ser la misma textura, Depth32Float_Stencil8 o Depth24Unorm_Stencil8)
                let fmt_est = l.u32().unwrap_or(0);
                let muestras = l.u32().unwrap_or(1).max(1);
                let fmt = if fmt_prof != 0 { fmt_prof } else { fmt_est };
                let formato_prof = if fmt == 0 { vk::Format::UNDEFINED } else { formatos::pixel(fmt).map(|x| x.0).ok_or_else(|| io(format!("formato de profundidad {fmt} sin soporte")))? };
                self.renders.insert(
                    id,
                    Render { nombre: format!("{fv} + {ff}"), v, f, atributos, enlaces_vertices, colores, formato_prof, muestras, por_topologia: HashMap::new(), desplazada, por_topologia_d: HashMap::new() },
                );
            }
            otro => return Err(io(format!("mensaje {otro} desconocido"))),
        }
        Ok(())
    }

    fn buffer(&mut self, id: u32, len: usize, ruta: &str) -> Res<()> {
        let (ptr, len) = proyectar(ruta, Some(len))?;
        // SAFETY: la proyección de len bytes vive lo que BufferCompartido.
        let buf = unsafe { self.motor.lock().unwrap().buffer_en(ptr, len)? };
        self.buffers.insert(id, BufferCompartido { ptr, len, buf: Some(buf) });
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn textura(&mut self, id: u32, tipo: u32, fmt: u32, w: u32, h: u32, prof: u32, niveles: u32, capas: u32, muestras: u32, sup: &str, bpr: u64, off: u64, swizzle: u32) -> Res<()> {
        let forma = formatos::forma(tipo).ok_or_else(|| format!("MTLTextureType {tipo} sin soporte"))?;
        let (vf, _) = formatos::pixel(fmt).ok_or_else(|| format!("MTLPixelFormat {fmt} sin soporte"))?;
        let m = self.motor.lock().unwrap();
        // MTLTextureType2DMultisample (4) y 2DMultisampleArray (8): las muestras que diga el descriptor
        let muestras = if matches!(tipo, 4 | 8) { muestras } else { 1 };
        let mut t = m.textura_muestras(forma, w, h, prof, capas, niveles, muestras, vf)?;
        if let Some(c) = formatos::swizzle_componentes(swizzle, fmt) {
            m.aplicar_swizzle(&mut t, forma, c)?;
        }
        let sup_info = if sup.is_empty() { None } else { Some((sup.to_string(), bpr, off)) };
        let superficie = if sup.is_empty() {
            None
        } else {
            let (ptr, len) = proyectar(sup, None)?;
            // SAFETY: proyección de len bytes que vive lo que la textura.
            let buf = unsafe { m.buffer_en(ptr, len)? };
            Some((BufferCompartido { ptr, len, buf: Some(buf) }, bpr, off))
        };
        drop(m);
        self.texturas.insert(id, TexturaServidor { t, superficie, sup_info });
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn textura_vista(&mut self, id: u32, padre: u32, tipo: u32, fmt: u32, nivel0: u32, niveles: u32, capa0: u32, capas: u32, swizzle: u32) -> Res<()> {
        let forma = formatos::forma(tipo).ok_or_else(|| format!("MTLTextureType {tipo} sin soporte"))?;
        let (vf, _) = formatos::pixel(fmt).ok_or_else(|| format!("MTLPixelFormat {fmt} sin soporte"))?;
        let orig = self.texturas.get(&padre).ok_or_else(|| format!("textura padre {padre} desconocida"))?;
        let sup_info = orig.sup_info.clone();
        let m = self.motor.lock().unwrap();
        let t = m.vista_textura(&orig.t, forma, vf, nivel0, niveles, capa0, capas, formatos::swizzle_componentes(swizzle, fmt))?;
        let superficie = if let Some((ref ruta, bpr, off)) = sup_info {
            let (ptr, len) = proyectar(ruta, None)?;
            // SAFETY: proyección de len bytes que vive lo que la vista.
            let buf = unsafe { m.buffer_en(ptr, len)? };
            Some((BufferCompartido { ptr, len, buf: Some(buf) }, bpr, off))
        } else {
            None
        };
        drop(m);
        self.texturas.insert(id, TexturaServidor { t, superficie, sup_info });
        Ok(())
    }

    /// IOSurface → imagen (subir) o imagen → IOSurface (respetando el desplazamiento de plano).
    fn sincronizar(m: &Motor, t: &TexturaServidor, subir: bool) -> Res<()> {
        if let Some((s, bpr, off)) = &t.superficie {
            let bpp = u64::from(t.t.bpp.max(1));
            let bpr_eff = if *bpr > 0 { *bpr } else { u64::from(t.t.ancho) * bpp };
            let need = (*off as usize).saturating_add((bpr_eff as usize).saturating_mul(t.t.alto as usize));
            if need > s.len {
                return Err(format!(
                    "IOSurface demasiado pequeña para plano: off={} bpr={} {}x{} (necesita {} B, hay {} B)",
                    off, bpr_eff, t.t.ancho, t.t.alto, need, s.len
                ));
            }
            let fila = (bpr_eff / bpp) as u32;
            m.copiar_region(&t.t, s.buf.as_ref().unwrap(), *off, fila, 0, 0, [0, 0, 0], [t.t.ancho, t.t.alto, 1], subir)?;
        }
        Ok(())
    }

    fn soltar_buffer(&self, mut b: BufferCompartido) {
        if let Some(buf) = b.buf.take() {
            buf.destruir(&self.motor.lock().unwrap());
        }
        // SAFETY: proyección hecha en buffer().
        unsafe { libc::munmap(b.ptr.cast(), b.len) };
    }

    fn soltar_todo(&mut self) {
        let bs: Vec<BufferCompartido> = self.buffers.drain().map(|(_, b)| b).collect();
        for b in bs {
            self.soltar_buffer(b);
        }
        self.pipelines.clear();
        self.bibliotecas.clear();
        let m = self.motor.clone();
        let m = m.lock().unwrap();
        let (vistas, duenas): (Vec<_>, Vec<_>) = self.texturas.drain().map(|(_, t)| t).partition(|t| !t.t.dueno);
        for t in vistas.into_iter().chain(duenas) {
            t.t.destruir(&m);
            if let Some((mut s, _, _)) = t.superficie {
                if let Some(b) = s.buf.take() {
                    b.destruir(&m);
                }
                // SAFETY: proyección de proyectar().
                unsafe { libc::munmap(s.ptr.cast(), s.len) };
            }
        }
        for (_, s) in self.samplers.drain() {
            // SAFETY: sampler de este dispositivo, sin uso.
            unsafe { m.gpu.device.destroy_sampler(s, None) };
        }
        for (_, r) in self.renders.drain() {
            for (_, p) in r.por_topologia.into_iter().chain(r.por_topologia_d) {
                p.destruir(&m);
            }
        }
    }

    /// Ejecuta un command buffer: cómputo, copias y pases de render, en orden.
    fn ejecutar(&mut self, ordenes: &[u8]) -> Res<()> {
        let mut l = Lector::new(ordenes);
        let motor = self.motor.clone();
        let m = motor.lock().unwrap();
        let alin = m.alineacion_buffer();
        let mut temporales: Vec<Buffer> = Vec::new();
        // enlaces por etapa: 0 vertex, 1 fragment, 2 cómputo
        let mut enl: [Enlaces; 3] = Default::default();
        let mut pipeline: Option<u32> = None;
        let mut pase: Option<Vec<(u32, u32, u32, Carga, bool)>> = None;
        // orden::PROF_PASE del pase en curso
        let mut prof_pase: Option<[u32; 12]> = None;
        // orden::RESOLVER del pase en curso: (color, textura, nivel, capa)
        let mut resolver: Vec<(u32, u32, u32, u32)> = Vec::new();
        // orden::RESOLVER_PROF del pase en curso: (textura, nivel, capa, modo)
        let mut prof_resolver: Option<(u32, u32, u32, u32)> = None;
        let mut dibujos: Vec<DibujoDesc> = Vec::new();
        let mut est = EstadoRender::default();
        let r = (|| -> Res<()> {
            while let Ok(op) = l.u32() {
                let e = |x: std::io::Error| x.to_string();
                let etapa_de = |l: &mut Lector| -> Res<usize> { Ok((l.u32().map_err(e)? as usize).min(1)) };
                match op {
                    orden::PIPELINE => pipeline = Some(l.u32().map_err(e)?),
                    orden::BUFFER | orden::BUFFER_ETAPA => {
                        let k = if op == orden::BUFFER { 2 } else { etapa_de(&mut l)? };
                        let (i, b, off) = (l.u32().map_err(e)?, l.u32().map_err(e)?, l.u64().map_err(e)?);
                        enl[k].buffers.insert(i, Origen::Buffer(b, off));
                    }
                    orden::BYTES | orden::BYTES_ETAPA => {
                        let k = if op == orden::BYTES { 2 } else { etapa_de(&mut l)? };
                        let (i, datos) = (l.u32().map_err(e)?, l.bytes().map_err(e)?);
                        let t = m.buffer(datos.len().max(16))?;
                        t.bytes()[..datos.len()].copy_from_slice(datos);
                        temporales.push(t);
                        enl[k].buffers.insert(i, Origen::Temporal(temporales.len() - 1));
                    }
                    orden::TEXTURA | orden::TEXTURA_ETAPA => {
                        let k = if op == orden::TEXTURA { 2 } else { etapa_de(&mut l)? };
                        let (i, t) = (l.u32().map_err(e)?, l.u32().map_err(e)?);
                        enl[k].texturas.insert(i, t);
                    }
                    orden::SAMPLER | orden::SAMPLER_ETAPA => {
                        let k = if op == orden::SAMPLER { 2 } else { etapa_de(&mut l)? };
                        let (i, sm) = (l.u32().map_err(e)?, l.u32().map_err(e)?);
                        enl[k].samplers.insert(i, sm);
                    }
                    orden::MEMORIA_GRUPO => {
                        let _ = (l.u32().map_err(e)?, l.u32().map_err(e)?);
                    }
                    orden::GRUPOS | orden::HILOS => {
                        let mut v = [0u32; 6];
                        for x in v.iter_mut() {
                            *x = l.u32().map_err(e)?;
                        }
                        let grupo = [v[3].max(1), v[4].max(1), v[5].max(1)];
                        let rejilla = if op == orden::GRUPOS { [v[0] * grupo[0], v[1] * grupo[1], v[2] * grupo[2]] } else { [v[0], v[1], v[2]] };
                        let id = pipeline.ok_or("despacho sin pipeline")?;
                        let p = self.pipelines.get_mut(&id).ok_or_else(|| format!("pipeline {id} desconocido"))?;
                        let desplazar = sin_alinear(&p.traduccion, &enl[2], alin);
                        if desplazar {
                            let t = p.desplazada.as_ref().ok_or_else(|| format!("pipeline {id}: buffers sin alinear y sin variante con desplazamientos"))?;
                            if !p.por_grupo_d.contains_key(&grupo) {
                                let pc = m.pipeline_computo(t, grupo)?;
                                p.por_grupo_d.insert(grupo, pc);
                            }
                        } else if !p.por_grupo.contains_key(&grupo) {
                            let pc = m.pipeline_computo(&p.traduccion, grupo)?;
                            p.por_grupo.insert(grupo, pc);
                        }
                        let p = &self.pipelines[&id];
                        traza(|| format!("despacho {id} «{}» rejilla {rejilla:?} grupo {grupo:?} desplazar={desplazar}", p.nombre));
                        let indirectas = self.texturas_indirectas(&p.traduccion, &enl[2], &temporales)?;
                        for t in enl[2].texturas.values().chain(indirectas.iter().map(|(t, _)| t)) {
                            if let Some(tx) = self.texturas.get(t) {
                                Self::sincronizar(&m, tx, true)?;
                            }
                        }
                        if desplazar {
                            let t = p.desplazada.as_ref().unwrap();
                            let rec = self.recursos(t, &enl[2], &temporales, &m, true)?;
                            m.despachar(&p.por_grupo_d[&grupo], &rec, rejilla, grupo, &deltas(t, &enl[2], alin)?)?;
                        } else {
                            let rec = self.recursos(&p.traduccion, &enl[2], &temporales, &m, false)?;
                            m.despachar(&p.por_grupo[&grupo], &rec, rejilla, grupo, &[])?;
                        }
                        for en in &p.traduccion.enlaces {
                            if let spirv::Recurso::TexturaEscritura { indice, .. } = en.recurso {
                                if let Some(tx) = enl[2].texturas.get(&indice).and_then(|t| self.texturas.get(t)) {
                                    Self::sincronizar(&m, tx, false)?;
                                }
                            }
                        }
                        for (t, _) in indirectas.iter().filter(|x| x.1) {
                            if let Some(tx) = self.texturas.get(t) {
                                Self::sincronizar(&m, tx, false)?;
                            }
                        }
                    }
                    orden::COPIA_BUFFER => {
                        let (a, ao, b, bo, n) = (l.u32().map_err(e)?, l.u64().map_err(e)?, l.u32().map_err(e)?, l.u64().map_err(e)?, l.u64().map_err(e)?);
                        let ba = self.buffers.get(&a).and_then(|x| x.buf.as_ref()).ok_or("buffer de origen desconocido")?;
                        let bb = self.buffers.get(&b).and_then(|x| x.buf.as_ref()).ok_or("buffer de destino desconocido")?;
                        m.copiar_buffer(ba, ao, bb, bo, n)?;
                    }
                    orden::COPIA_BUF_TEX => {
                        let buf_id = l.u32().map_err(e)?;
                        let off = l.u64().map_err(e)?;
                        let bpr = l.u32().map_err(e)?;
                        let tex_id = l.u32().map_err(e)?;
                        let capa = l.u32().map_err(e)?;
                        let nivel = l.u32().map_err(e)?;
                        let (ox, oy, oz) = (l.u32().map_err(e)? as i32, l.u32().map_err(e)? as i32, l.u32().map_err(e)? as i32);
                        let (w, h, d) = (l.u32().map_err(e)?, l.u32().map_err(e)?, l.u32().map_err(e)?);
                        let ba = self.buffers.get(&buf_id).and_then(|x| x.buf.as_ref()).ok_or("buffer de origen desconocido")?;
                        let tx = self.texturas.get(&tex_id).ok_or("textura de destino desconocida")?;
                        let bpp = tx.t.bpp.max(1);
                        let fila = if bpr > 0 { bpr / bpp } else { w };
                        m.copiar_region(&tx.t, ba, off, fila, nivel, capa, [ox, oy, oz], [w, h, d.max(1)], true)?;
                        Self::sincronizar(&m, tx, false)?;
                    }
                    orden::MIPMAPS => {
                        let id = l.u32().map_err(e)?;
                        let tx = self.texturas.get(&id).ok_or("textura de mipmaps desconocida")?;
                        Self::sincronizar(&m, tx, true)?;
                        m.mipmaps(&tx.t)?;
                    }
                    orden::COPIA_TEX_BUF => {
                        let tex_id = l.u32().map_err(e)?;
                        let capa = l.u32().map_err(e)?;
                        let nivel = l.u32().map_err(e)?;
                        let (ox, oy, oz) = (l.u32().map_err(e)? as i32, l.u32().map_err(e)? as i32, l.u32().map_err(e)? as i32);
                        let (w, h, d) = (l.u32().map_err(e)?, l.u32().map_err(e)?, l.u32().map_err(e)?);
                        let buf_id = l.u32().map_err(e)?;
                        let off = l.u64().map_err(e)?;
                        let bpr = l.u32().map_err(e)?;
                        let tx = self.texturas.get(&tex_id).ok_or("textura de origen desconocida")?;
                        let bb = self.buffers.get(&buf_id).and_then(|x| x.buf.as_ref()).ok_or("buffer de destino desconocido")?;
                        Self::sincronizar(&m, tx, true)?;
                        let bpp = tx.t.bpp.max(1);
                        let fila = if bpr > 0 { bpr / bpp } else { w };
                        m.copiar_region(&tx.t, bb, off, fila, nivel, capa, [ox, oy, oz], [w, h, d.max(1)], false)?;
                    }
                    orden::FIN => {
                        enl = Default::default();
                        pipeline = None;
                    }
                    orden::PASE => {
                        let n = l.u32().map_err(e)?;
                        let mut c = Vec::new();
                        for _ in 0..n {
                            let (t, nivel, capa, carga, guardar) = (l.u32().map_err(e)?, l.u32().map_err(e)?, l.u32().map_err(e)?, l.u32().map_err(e)?, l.u32().map_err(e)?);
                            let mut col = [0f32; 4];
                            for x in col.iter_mut() {
                                *x = f32::from_bits(l.u32().map_err(e)?);
                            }
                            let carga = match carga {
                                2 => Carga::Limpiar(col),
                                1 => Carga::Cargar,
                                _ => Carga::DaIgual,
                            };
                            c.push((t, nivel, capa, carga, guardar != 0));
                        }
                        pase = Some(c);
                        prof_pase = None;
                        resolver.clear();
                        prof_resolver = None;
                        dibujos.clear();
                        enl = Default::default();
                        est = EstadoRender::default();
                    }
                    orden::PIPELINE_RENDER => est.pipeline = Some(l.u32().map_err(e)?),
                    orden::PROF_PASE => {
                        let mut v = [0u32; 12];
                        for x in v.iter_mut() {
                            *x = l.u32().map_err(e)?;
                        }
                        prof_pase = Some(v);
                    }
                    orden::RESOLVER => {
                        for _ in 0..l.u32().map_err(e)? {
                            resolver.push((l.u32().map_err(e)?, l.u32().map_err(e)?, l.u32().map_err(e)?, l.u32().map_err(e)?));
                        }
                    }
                    orden::RESOLVER_PROF => {
                        prof_resolver = Some((l.u32().map_err(e)?, l.u32().map_err(e)?, l.u32().map_err(e)?, l.u32().map_err(e)?));
                    }
                    orden::PROF_ESTADO => {
                        let mut v = [0u32; 16];
                        for x in v.iter_mut() {
                            *x = l.u32().map_err(e)?;
                        }
                        est.prof = ProfEstado::de_palabras(&v);
                    }
                    orden::REFERENCIA => est.referencia = [l.u32().map_err(e)?, l.u32().map_err(e)?],
                    orden::COLOR_MEZCLA => {
                        for x in est.color_mezcla.iter_mut() {
                            *x = f32::from_bits(l.u32().map_err(e)?);
                        }
                    }
                    orden::RELLENO => est.relleno = l.u32().map_err(e)?,
                    orden::SESGO => {
                        for x in est.sesgo.iter_mut() {
                            *x = f32::from_bits(l.u32().map_err(e)?);
                        }
                    }
                    orden::VIEWPORT => {
                        for x in est.viewport.iter_mut() {
                            *x = f32::from_bits(l.u32().map_err(e)?);
                        }
                        est.hay_viewport = true;
                    }
                    orden::TIJERA => {
                        let t = [l.u32().map_err(e)? as i32, l.u32().map_err(e)? as i32, l.u32().map_err(e)? as i32, l.u32().map_err(e)? as i32];
                        est.tijera = Some(t);
                    }
                    orden::CULL => {
                        let (c, w) = (l.u32().map_err(e)?, l.u32().map_err(e)?);
                        est.cull = match c {
                            1 => vk::CullModeFlags::FRONT,
                            2 => vk::CullModeFlags::BACK,
                            _ => vk::CullModeFlags::NONE,
                        };
                        est.horario = w == 0;
                    }
                    orden::DIBUJAR | orden::DIBUJAR_INDICES => {
                        let prim = l.u32().map_err(e)?;
                        let d = if op == orden::DIBUJAR {
                            let (primero, cuenta, inst, pinst) = (l.u32().map_err(e)?, l.u32().map_err(e)?, l.u32().map_err(e)?, l.u32().map_err(e)?);
                            DibujoDesc { prim, primero, cuenta, instancias: inst, primera_instancia: pinst, base_vertice: 0, indices: None, est: est.clone(), enl: [enl[0].clone(), enl[1].clone()] }
                        } else {
                            let (cuenta, tipo_i, b, off) = (l.u32().map_err(e)?, l.u32().map_err(e)?, l.u32().map_err(e)?, l.u64().map_err(e)?);
                            let (inst, base, pinst) = (l.u32().map_err(e)?, l.u32().map_err(e)? as i32, l.u32().map_err(e)?);
                            let de32 = tipo_i == 1;
                            let primero = (off / if de32 { 4 } else { 2 }) as u32;
                            DibujoDesc { prim, primero, cuenta, instancias: inst, primera_instancia: pinst, base_vertice: base, indices: Some((b, de32)), est: est.clone(), enl: [enl[0].clone(), enl[1].clone()] }
                        };
                        dibujos.push(d);
                    }
                    orden::FIN_PASE => {
                        let colores = pase.take().ok_or("fin de pase sin pase")?;
                        self.pase(&m, &colores, prof_pase.take(), &std::mem::take(&mut resolver), prof_resolver.take(), &dibujos, &temporales)?;
                        dibujos.clear();
                        enl = Default::default();
                    }
                    o => return Err(format!("orden {o} desconocida")),
                }
            }
            Ok(())
        })();
        for t in temporales {
            t.destruir(&m);
        }
        r
    }

    /// Enlaces de un shader traducido con lo que haya puesto el encoder. Con `desplazar` (la variante con
    /// desplazamientos) los buffers sin alinear se enlazan en el desplazamiento alineado hacia abajo y el
    /// resto lo suma el shader desde sus push constants (ver `deltas`).
    fn recursos<'a>(&'a self, t: &spirv::Traduccion, en: &Enlaces, temporales: &'a [Buffer], m: &'a Motor, desplazar: bool) -> Res<HashMap<u32, Enlazado<'a>>> {
        let mut rec: HashMap<u32, Enlazado> = HashMap::new();
        for e in &t.enlaces {
            if let Some(i) = recurso_indice(&e.recurso).filter(|i| i & spirv::VIRTUAL != 0) {
                // un arreglo enlaza todos sus elementos; los vacíos (sin textura o sampler) repiten uno que haya
                let n = spirv::cuenta_de(t, e);
                let hay = (0..n).find(|&k| self.indirecto(t, en, temporales, i, &e.recurso, k).is_ok());
                for k in 0..n {
                    let x = match self.indirecto(t, en, temporales, i, &e.recurso, k) {
                        Ok(x) => x,
                        Err(_) if n > 1 && hay.is_some() => self.indirecto(t, en, temporales, i, &e.recurso, hay.unwrap_or(0))?,
                        Err(er) => return Err(er),
                    };
                    rec.insert(crate::motor::clave(e.binding, k), x);
                }
                continue;
            }
            let x = match &e.recurso {
                spirv::Recurso::Buffer { indice, .. } => match en.buffers.get(indice) {
                    Some(Origen::Temporal(k)) => Enlazado::Buffer(&temporales[*k]),
                    Some(Origen::Buffer(b, off)) => {
                        let bc = self.buffers.get(b).and_then(|x| x.buf.as_ref()).ok_or_else(|| format!("buffer {b} desconocido"))?;
                        let alin = m.alineacion_buffer();
                        if off % alin == 0 {
                            Enlazado::BufferDesde(bc, *off)
                        } else if desplazar && t.desplazamientos.contains(indice) {
                            Enlazado::BufferDesde(bc, off - off % alin)
                        } else {
                            return Err(format!("desplazamiento {off} del buffer {indice} sin alinear a {alin}"));
                        }
                    }
                    None => return Err(format!("falta el buffer {indice}")),
                },
                spirv::Recurso::Textura { indice, dim, arreglo } | spirv::Recurso::TexturaEscritura { indice, dim, arreglo } => match en.texturas.get(indice) {
                    Some(t) => Enlazado::Textura(&self.texturas.get(t).ok_or_else(|| format!("textura {t} desconocida"))?.t),
                    // sin textura puesta (nil): Metal lo admite si el shader no la lee; una a cero de su forma
                    None => Enlazado::Textura(m.textura_vacia(crate::motor::Forma::de_spirv(*dim, *arreglo), matches!(e.recurso, spirv::Recurso::TexturaEscritura { .. }))?),
                },
                spirv::Recurso::Sampler { indice } => match en.samplers.get(indice) {
                    Some(s) => Enlazado::Sampler(*self.samplers.get(s).ok_or_else(|| format!("sampler {s} desconocido"))?),
                    // sin sampler puesto: el de por defecto de Metal (nearest, clamp to edge)
                    None => Enlazado::Sampler(m.sampler_constante([0x49, 0])?), // clamp_to_edge en s, t y r
                },
                spirv::Recurso::SamplerFijo { estado } => Enlazado::Sampler(m.sampler_constante(*estado)?),
                spirv::Recurso::Destino { color } => Enlazado::Destino(*color),
            };
            rec.insert(e.binding, x);
        }
        Ok(rec)
    }

    /// Un recurso de argument buffer (`spirv::Indirecto`): lo que diga el buffer en su sitio. Un puntero nulo a buffer
    /// se enlaza al propio argument buffer (el shader no debería leerlo).
    fn indirecto<'a>(&'a self, t: &spirv::Traduccion, en: &Enlaces, temporales: &'a [Buffer], indice: u32, r: &spirv::Recurso, elemento: u32) -> Res<Enlazado<'a>> {
        let (h, propio, ind) = self.leer_indirecto(t, en, temporales, indice, elemento)?;
        Ok(match r {
            spirv::Recurso::Buffer { .. } => {
                if h == 0 {
                    Enlazado::Buffer(propio)
                } else {
                    let b = (h >> 32) as u32;
                    Enlazado::Buffer(self.buffers.get(&b).and_then(|x| x.buf.as_ref()).ok_or_else(|| format!("argument buffer {ind}: buffer {b} desconocido"))?)
                }
            }
            spirv::Recurso::Textura { .. } | spirv::Recurso::TexturaEscritura { .. } => {
                let tx = h as u32;
                Enlazado::Textura(&self.texturas.get(&tx).ok_or_else(|| format!("argument buffer {ind}: textura {tx} desconocida"))?.t)
            }
            spirv::Recurso::Sampler { .. } => {
                let sm = h as u32;
                Enlazado::Sampler(*self.samplers.get(&sm).ok_or_else(|| format!("argument buffer {ind}: sampler {sm} desconocido"))?)
            }
            otro => return Err(format!("recurso indirecto inesperado: {otro:?}")),
        })
    }

    /// Texturas que un shader lee o escribe por argument buffers: (número del servidor, si se escribe). Se
    /// sincronizan con sus IOSurfaces como las demás.
    fn texturas_indirectas(&self, t: &spirv::Traduccion, en: &Enlaces, temporales: &[Buffer]) -> Res<Vec<(u32, bool)>> {
        let mut v = Vec::new();
        for e in &t.enlaces {
            let (indice, escritura) = match e.recurso {
                spirv::Recurso::Textura { indice, .. } => (indice, false),
                spirv::Recurso::TexturaEscritura { indice, .. } => (indice, true),
                _ => continue,
            };
            if indice & spirv::VIRTUAL != 0 {
                for k in 0..spirv::cuenta_de(t, e) {
                    let h = self.leer_indirecto(t, en, temporales, indice, k)?.0 as u32;
                    if self.texturas.contains_key(&h) && !v.contains(&(h, escritura)) {
                        v.push((h, escritura));
                    }
                }
            }
        }
        Ok(v)
    }

    /// Lo que hay en el argument buffer para el recurso `indice` (el elemento `elemento` si es un arreglo), el propio
    /// argument buffer y su índice de Metal.
    fn leer_indirecto<'a>(&'a self, t: &spirv::Traduccion, en: &Enlaces, temporales: &'a [Buffer], indice: u32, elemento: u32) -> Res<(u64, &'a Buffer, u32)> {
        let ind = t.indirectos.iter().find(|x| x.indice == indice).ok_or_else(|| format!("recurso indirecto {indice:x} desconocido"))?;
        // argument buffer anidado: su buffer es el que da otro recurso indirecto (buffer << 32 | desplazamiento)
        let anidado = if ind.buffer & spirv::VIRTUAL != 0 {
            let h = self.leer_indirecto(t, en, temporales, ind.buffer, 0)?.0;
            let b = (h >> 32) as u32;
            let bc = self.buffers.get(&b).ok_or_else(|| format!("argument buffer anidado: buffer {b} desconocido"))?;
            Some((bc.ptr as *const u8, bc.len, h as u32 as u64, bc.buf.as_ref().ok_or_else(|| format!("buffer {b} sin memoria de GPU"))?))
        } else {
            None
        };
        let (ptr, len, off, propio) = match anidado {
            Some(x) => x,
            None => match en.buffers.get(&ind.buffer) {
            Some(Origen::Temporal(k)) => (temporales[*k].ptr as *const u8, temporales[*k].len, 0u64, &temporales[*k]),
            Some(Origen::Buffer(b, off)) => {
                let bc = self.buffers.get(b).ok_or_else(|| format!("buffer {b} desconocido"))?;
                (bc.ptr as *const u8, bc.len, *off, bc.buf.as_ref().ok_or_else(|| format!("buffer {b} sin memoria de GPU"))?)
            }
            None => return Err(format!("falta el argument buffer {}", ind.buffer)),
            },
        };
        let pos = off as usize + ind.desplazamiento as usize + 8 * elemento as usize;
        if pos + 8 > len {
            return Err(format!("argument buffer {}: el recurso en {pos} cae fuera ({len} bytes)", ind.buffer));
        }
        let mut a = [0u8; 8];
        // SAFETY: `ptr` apunta a `len` bytes mapeados (memoria compartida del buffer o temporal) y pos + 8 <= len.
        unsafe { std::ptr::copy_nonoverlapping(ptr.add(pos), a.as_mut_ptr(), 8) };
        Ok((u64::from_le_bytes(a), propio, ind.buffer))
    }

    /// Un pase de render: pipelines por topología, IOSurfaces al día, dibujos y vuelta de los attachments a sus IOSurfaces.
    #[allow(clippy::too_many_arguments)]
    fn pase(&mut self, m: &Motor, colores: &[(u32, u32, u32, Carga, bool)], prof: Option<[u32; 12]>, resolver: &[(u32, u32, u32, u32)], prof_resolver: Option<(u32, u32, u32, u32)>, dibujos: &[DibujoDesc], temporales: &[Buffer]) -> Res<()> {
        // pipelines (fase mutable); la variante con desplazamientos si algún buffer está sin alinear
        let alin = m.alineacion_buffer();
        let mut desplazar = Vec::with_capacity(dibujos.len());
        for d in dibujos {
            let id = d.est.pipeline.ok_or("dibujo sin pipeline de render")?;
            let topo = formatos::topologia(d.prim);
            let r = self.renders.get_mut(&id).ok_or_else(|| format!("pipeline de render {id} desconocido"))?;
            let des = sin_alinear(&r.v, &d.enl[0], alin) || r.f.as_ref().is_some_and(|f| sin_alinear(f, &d.enl[1], alin));
            desplazar.push(des);
            let (v, f, cache) = if des {
                let (v, f) = r.desplazada.as_ref().ok_or_else(|| format!("pipeline de render {id}: buffers sin alinear y sin variante con desplazamientos"))?;
                (v, f.as_ref(), &mut r.por_topologia_d)
            } else {
                (&r.v, r.f.as_ref(), &mut r.por_topologia)
            };
            let clave = Variante::de(d);
            if !cache.contains_key(&clave) {
                let p = m.pipeline_render(&DescRender {
                    vertex: v,
                    fragment: f,
                    atributos: r.atributos.clone(),
                    enlaces_vertices: r.enlaces_vertices.clone(),
                    colores: r.colores.clone(),
                    topologia: topo,
                    formato_prof: r.formato_prof,
                    prof: d.est.prof,
                    cull: d.est.cull,
                    horario: d.est.horario,
                    relleno: d.est.relleno,
                    sesgo: d.est.sesgo != [0.0; 3],
                    muestras: r.muestras,
                })?;
                cache.insert(clave, p);
            }
        }
        // IOSurfaces → imágenes (attachments que se cargan y texturas que se leen)
        for (t, _, _, carga, _) in colores {
            if matches!(carga, Carga::Cargar) {
                if let Some(tx) = self.texturas.get(t) {
                    Self::sincronizar(m, tx, true)?;
                }
            }
        }
        let mut escritas_ind = Vec::new();
        for d in dibujos {
            let r = d.est.pipeline.and_then(|id| self.renders.get(&id)).ok_or("dibujo sin pipeline de render")?;
            for k in 0..2 {
                let ind = match if k == 0 { Some(&r.v) } else { r.f.as_ref() } {
                    Some(t) => self.texturas_indirectas(t, &d.enl[k], temporales)?,
                    None => Vec::new(),
                };
                for t in d.enl[k].texturas.values().chain(ind.iter().map(|(t, _)| t)) {
                    if let Some(tx) = self.texturas.get(t) {
                        Self::sincronizar(m, tx, true)?;
                    }
                }
                escritas_ind.extend(ind.into_iter().filter(|x| x.1).map(|x| x.0));
            }
        }
        let cps: Vec<ColorPase> = colores
            .iter()
            .enumerate()
            .map(|(i, (t, nivel, capa, carga, guardar))| -> Res<ColorPase> {
                let resuelto = match resolver.iter().find(|r| r.0 as usize == i) {
                    Some(&(_, rt, rn, rc)) => Some((&self.texturas.get(&rt).ok_or_else(|| format!("textura de resolve {rt} desconocida"))?.t, rn, rc)),
                    None => None,
                };
                Ok(ColorPase { textura: &self.texturas.get(t).ok_or_else(|| format!("textura {t} desconocida"))?.t, nivel: *nivel, capa: *capa, carga: *carga, guardar: *guardar, resolver: resuelto })
            })
            .collect::<Res<_>>()?;
        // profundidad y estarcido: la textura de profundidad o, si no hay, la de estarcido (Vulkan no admite las dos por
        // separado en un subpase; en Metal suelen ser la misma)
        let carga_vk = |c: u32| match c {
            2 => vk::AttachmentLoadOp::CLEAR,
            1 => vk::AttachmentLoadOp::LOAD,
            _ => vk::AttachmentLoadOp::DONT_CARE,
        };
        let pp = match prof {
            Some(v) if v[0] != 0 || v[6] != 0 => {
                if v[0] != 0 && v[6] != 0 && v[0] != v[6] {
                    eprintln!("tahoe-gpu: profundidad (textura {}) y estarcido (textura {}) en texturas distintas: se usa la de profundidad", v[0], v[6]);
                }
                let (t, nivel, capa) = if v[0] != 0 { (v[0], v[1], v[2]) } else { (v[6], v[7], v[8]) };
                let tx = self.texturas.get(&t).ok_or_else(|| format!("textura de profundidad {t} desconocida"))?;
                if v[3] == 1 || v[9] == 1 {
                    Self::sincronizar(m, tx, true)?;
                }
                // sin la textura de una de las dos partes, esa parte da igual
                let cargas = [if v[0] != 0 { carga_vk(v[3]) } else { vk::AttachmentLoadOp::DONT_CARE }, if v[6] != 0 || v[0] == v[6] { carga_vk(if v[6] != 0 { v[9] } else { v[3] }) } else { vk::AttachmentLoadOp::DONT_CARE }];
                let guardar = [v[0] != 0 && v[4] != 0, (v[6] != 0 && v[10] != 0) || (v[6] == 0 && v[4] != 0)];
                let prof_res = match prof_resolver {
                    Some((rt, rn, rc, modo)) => Some((&self.texturas.get(&rt).ok_or_else(|| format!("textura de resolve de profundidad {rt} desconocida"))?.t, rn, rc, modo)),
                    None => None,
                };
                Some((t, ProfPase { textura: &tx.t, nivel, capa, cargas, guardar, limpiar_prof: f32::from_bits(v[5]), limpiar_estarcido: v[11], resolver: prof_res }))
            }
            _ => None,
        };
        let (w, h) = cps
            .first()
            .map(|c| (c.textura, c.nivel))
            .or(pp.as_ref().map(|(_, p)| (p.textura, p.nivel)))
            .map(|(t, n)| ((t.ancho >> n).max(1), (t.alto >> n).max(1)))
            .unwrap_or((1, 1));
        let mut ds = Vec::new();
        for (d, &des) in dibujos.iter().zip(&desplazar) {
            let r = &self.renders[&d.est.pipeline.unwrap()];
            let (v, f, p) = match (&r.desplazada, des) {
                (Some((v, f)), true) => (v, f.as_ref(), &r.por_topologia_d[&Variante::de(d)]),
                _ => (&r.v, r.f.as_ref(), &r.por_topologia[&Variante::de(d)]),
            };
            let rv = self.recursos(v, &d.enl[0], temporales, m, des)?;
            let rf = match f {
                Some(f) => self.recursos(f, &d.enl[1], temporales, m, des)?,
                None => HashMap::new(),
            };
            let deltas = if des { [deltas(v, &d.enl[0], alin)?, f.map(|f| deltas(f, &d.enl[1], alin)).transpose()?.unwrap_or_default()] } else { Default::default() };
            let mut vertices = Vec::new();
            for ev in &r.enlaces_vertices {
                match d.enl[0].buffers.get(&ev.buffer) {
                    Some(Origen::Buffer(b, off)) => vertices.push((ev.buffer, self.buffers.get(b).and_then(|x| x.buf.as_ref()).ok_or("buffer de vértices desconocido")?, *off)),
                    Some(Origen::Temporal(k)) => vertices.push((ev.buffer, &temporales[*k], 0)),
                    None => return Err(format!("falta el buffer de vértices {}", ev.buffer)),
                }
            }
            let indices = match d.indices {
                Some((b, de32)) => Some((self.buffers.get(&b).and_then(|x| x.buf.as_ref()).ok_or("buffer de índices desconocido")?, 0u64, de32)),
                None => None,
            };
            let vp = if d.est.hay_viewport { d.est.viewport } else { [0.0, 0.0, w as f32, h as f32, 0.0, 1.0] };
            ds.push(Dibujo {
                pipeline: p,
                recursos: [rv, rf],
                vertices,
                indices,
                primero: d.primero,
                cuenta: d.cuenta,
                instancias: d.instancias,
                primera_instancia: d.primera_instancia,
                base_vertice: d.base_vertice,
                viewport: vp,
                tijera: d.est.tijera,
                referencia: d.est.referencia,
                color_mezcla: d.est.color_mezcla,
                sesgo: d.est.sesgo,
                deltas,
            });
        }
        traza(|| {
            let v: Vec<String> = dibujos.iter().zip(&desplazar).map(|(d, des)| format!("{} «{}»{}", d.est.pipeline.unwrap_or(0), d.est.pipeline.and_then(|id| self.renders.get(&id)).map(|r| r.nombre.as_str()).unwrap_or("?"), if *des { " (desplazada)" } else { "" })).collect();
            format!("pase {w}x{h} con {} dibujos: {}", ds.len(), v.join(", "))
        });
        m.pase_render(&cps, pp.as_ref().map(|(_, p)| p), &ds)?;
        if let Some((t, p)) = &pp {
            if p.guardar.iter().any(|g| *g) {
                if let Some(tx) = self.texturas.get(t) {
                    Self::sincronizar(m, tx, false)?;
                }
            }
        }
        traza(|| "pase terminado".into());
        for t in &escritas_ind {
            if let Some(tx) = self.texturas.get(t) {
                Self::sincronizar(m, tx, false)?;
            }
        }
        // colores resueltos → sus IOSurfaces (el drawable suele ser el resuelto)
        for (_, t, _, _) in resolver {
            if let Some(tx) = self.texturas.get(t) {
                Self::sincronizar(m, tx, false)?;
            }
        }
        if let Some((t, _, _, _)) = prof_resolver {
            if let Some(tx) = self.texturas.get(&t) {
                Self::sincronizar(m, tx, false)?;
            }
        }
        // attachments → sus IOSurfaces
        for (t, _, _, _, guardar) in colores {
            if *guardar {
                if let Some(tx) = self.texturas.get(t) {
                    Self::sincronizar(m, tx, false)?;
                }
            }
        }
        Ok(())
    }
}

/// Con TAHOE_GPU_TRAZA, escribe en stderr (el registro .gpu) lo que se va a ejecutar en la GPU, para saber qué shader
/// estaba corriendo si el driver se cae.
fn traza(f: impl FnOnce() -> String) {
    static ACTIVA: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ACTIVA.get_or_init(|| std::env::var_os("TAHOE_GPU_TRAZA").is_some()) {
        eprintln!("tahoe-gpu: traza: {}", f());
    }
}

/// Índice de Metal (o de argument buffer, con `spirv::VIRTUAL`) de un recurso.
fn recurso_indice(r: &spirv::Recurso) -> Option<u32> {
    match r {
        spirv::Recurso::Buffer { indice, .. } | spirv::Recurso::Textura { indice, .. } | spirv::Recurso::TexturaEscritura { indice, .. } | spirv::Recurso::Sampler { indice } => Some(*indice),
        _ => None,
    }
}

/// De dónde sale un buffer enlazado: uno del driver (con desplazamiento) o un setBytes (temporal del command buffer).
#[derive(Clone, Copy)]
enum Origen {
    Buffer(u32, u64),
    Temporal(usize),
}

#[derive(Clone, Default)]
struct Enlaces {
    buffers: HashMap<u32, Origen>,
    texturas: HashMap<u32, u32>,
    samplers: HashMap<u32, u32>,
}

/// Lo que distingue a los pipelines de Vulkan de un mismo pipeline de render de Metal: la clase de topología y el estado
/// que en Vulkan 1.2 va en el pipeline (cull, sentido, profundidad y estarcido, si hay sesgo).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Variante {
    topologia: i32,
    cull: u32,
    horario: bool,
    relleno: u32,
    prof: ProfEstado,
    sesgo: bool,
}

impl Variante {
    fn de(d: &DibujoDesc) -> Variante {
        Variante { topologia: formatos::topologia(d.prim).as_raw(), cull: d.est.cull.as_raw(), horario: d.est.horario, relleno: d.est.relleno, prof: d.est.prof, sesgo: d.est.sesgo != [0.0; 3] }
    }
}

#[derive(Clone)]
struct EstadoRender {
    pipeline: Option<u32>,
    viewport: [f32; 6],
    hay_viewport: bool,
    tijera: Option<[i32; 4]>,
    cull: vk::CullModeFlags,
    horario: bool,
    relleno: u32,
    prof: ProfEstado,
    /// referencia del estarcido (frente, dorso)
    referencia: [u32; 2],
    /// color constante de mezcla
    color_mezcla: [f32; 4],
    /// sesgo de profundidad: constante, pendiente y límite
    sesgo: [f32; 3],
}

impl Default for EstadoRender {
    fn default() -> Self {
        EstadoRender {
            pipeline: None,
            viewport: [0.0; 6],
            hay_viewport: false,
            tijera: None,
            cull: vk::CullModeFlags::NONE,
            horario: true,
            relleno: 0,
            prof: ProfEstado::default(),
            referencia: [0, 0],
            color_mezcla: [0.0; 4],
            sesgo: [0.0; 3],
        }
    }
}

struct DibujoDesc {
    prim: u32,
    primero: u32,
    cuenta: u32,
    instancias: u32,
    primera_instancia: u32,
    base_vertice: i32,
    /// buffer de índices y si son de 32 bits (el desplazamiento va en `primero`)
    indices: Option<(u32, bool)>,
    est: EstadoRender,
    enl: [Enlaces; 2],
}
