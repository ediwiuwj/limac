//! Render en el motor: pipelines de render (vertex + fragment traducidos de AIR) y pases de render con sus dibujos,
//! lo que hace un MTLRenderCommandEncoder.
//!
//! Correspondencias con Metal:
//! - recursos: los del vertex shader en el descriptor set 0 y los del fragment en el 1 (en Metal el buffer 0 de cada
//!   etapa es distinto; el traductor los pone en el set de `Opciones::set`);
//! - atributos de vértice (`[[stage_in]]`): location = índice de atributo de Metal; los «vertex buffers» de Vulkan son
//!   los buffers de Metal con su índice;
//! - el eje Y: la normalizada de Metal va hacia arriba y la de Vulkan hacia abajo; se usa un viewport de altura negativa
//!   (VK_KHR_maintenance1, en Vulkan 1.1), así que coordenadas de textura y de framebuffer coinciden con Metal;
//! - la topología va en el pipeline en Vulkan 1.2: uno por clase de topología (cacheado por quien lo use).

use std::collections::HashMap;

use ash::vk;

use crate::air::spirv::{Recurso, Traduccion};
use crate::motor::{Buffer, Enlazado, Motor, Textura};
use crate::vk::{err, Res};

/// Un atributo de vértice: location (índice de Metal), buffer (binding de vértices), formato y desplazamiento.
#[derive(Clone, Copy, Debug)]
pub struct Atributo {
    pub location: u32,
    pub buffer: u32,
    pub formato: vk::Format,
    pub offset: u32,
}

/// Un buffer de vértices: binding (índice de Metal), paso y si avanza por instancia.
#[derive(Clone, Copy, Debug)]
pub struct EnlaceVertices {
    pub buffer: u32,
    pub paso: u32,
    pub por_instancia: bool,
}

/// Mezcla de un color (MTLRenderPipelineColorAttachmentDescriptor).
#[derive(Clone, Copy, Debug)]
pub struct Mezcla {
    pub activa: bool,
    pub src_color: vk::BlendFactor,
    pub dst_color: vk::BlendFactor,
    pub op_color: vk::BlendOp,
    pub src_alfa: vk::BlendFactor,
    pub dst_alfa: vk::BlendFactor,
    pub op_alfa: vk::BlendOp,
    pub mascara: vk::ColorComponentFlags,
}

impl Default for Mezcla {
    fn default() -> Self {
        Mezcla {
            activa: false,
            src_color: vk::BlendFactor::ONE,
            dst_color: vk::BlendFactor::ZERO,
            op_color: vk::BlendOp::ADD,
            src_alfa: vk::BlendFactor::ONE,
            dst_alfa: vk::BlendFactor::ZERO,
            op_alfa: vk::BlendOp::ADD,
            mascara: vk::ColorComponentFlags::RGBA,
        }
    }
}

/// Una cara del estarcido (MTLStencilDescriptor).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Estarcido {
    pub activo: bool,
    /// MTLCompareFunction
    pub comparacion: u32,
    /// MTLStencilOperation: fallo del estarcido, fallo de la profundidad, pasa
    pub fallo: u32,
    pub fallo_prof: u32,
    pub pasa: u32,
    pub lectura: u32,
    pub escritura: u32,
}

impl Default for Estarcido {
    fn default() -> Self {
        Estarcido { activo: false, comparacion: 7, fallo: 0, fallo_prof: 0, pasa: 0, lectura: !0, escritura: !0 }
    }
}

/// Estado de profundidad y estarcido (MTLDepthStencilState). Por defecto el de Metal sin estado: siempre pasa y no
/// escribe la profundidad.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ProfEstado {
    /// MTLCompareFunction de la profundidad
    pub comparacion: u32,
    pub escribir: bool,
    /// frente y dorso
    pub estarcido: [Estarcido; 2],
}

impl Default for ProfEstado {
    fn default() -> Self {
        ProfEstado { comparacion: 7, escribir: false, estarcido: [Estarcido::default(); 2] }
    }
}

impl ProfEstado {
    /// Lo que manda orden::PROF_ESTADO (16 palabras).
    pub fn de_palabras(w: &[u32; 16]) -> ProfEstado {
        let cara = |c: &[u32]| Estarcido { activo: c[0] != 0, comparacion: c[1], fallo: c[2], fallo_prof: c[3], pasa: c[4], lectura: c[5], escritura: c[6] };
        ProfEstado { comparacion: w[0], escribir: w[1] != 0, estarcido: [cara(&w[2..9]), cara(&w[9..16])] }
    }
}

/// MTLCompareFunction → Vulkan.
pub fn comparacion(c: u32) -> vk::CompareOp {
    match c {
        0 => vk::CompareOp::NEVER,
        1 => vk::CompareOp::LESS,
        2 => vk::CompareOp::EQUAL,
        3 => vk::CompareOp::LESS_OR_EQUAL,
        4 => vk::CompareOp::GREATER,
        5 => vk::CompareOp::NOT_EQUAL,
        6 => vk::CompareOp::GREATER_OR_EQUAL,
        _ => vk::CompareOp::ALWAYS,
    }
}

/// MTLStencilOperation → Vulkan.
pub fn operacion_estarcido(o: u32) -> vk::StencilOp {
    match o {
        1 => vk::StencilOp::ZERO,
        2 => vk::StencilOp::REPLACE,
        3 => vk::StencilOp::INCREMENT_AND_CLAMP,
        4 => vk::StencilOp::DECREMENT_AND_CLAMP,
        5 => vk::StencilOp::INVERT,
        6 => vk::StencilOp::INCREMENT_AND_WRAP,
        7 => vk::StencilOp::DECREMENT_AND_WRAP,
        _ => vk::StencilOp::KEEP,
    }
}

fn cara(e: &Estarcido) -> vk::StencilOpState {
    if !e.activo {
        return vk::StencilOpState::default().fail_op(vk::StencilOp::KEEP).pass_op(vk::StencilOp::KEEP).depth_fail_op(vk::StencilOp::KEEP).compare_op(vk::CompareOp::ALWAYS);
    }
    vk::StencilOpState::default()
        .fail_op(operacion_estarcido(e.fallo))
        .depth_fail_op(operacion_estarcido(e.fallo_prof))
        .pass_op(operacion_estarcido(e.pasa))
        .compare_op(comparacion(e.comparacion))
        .compare_mask(e.lectura)
        .write_mask(e.escritura)
}

pub struct DescRender<'a> {
    pub vertex: &'a Traduccion,
    pub fragment: Option<&'a Traduccion>,
    pub atributos: Vec<Atributo>,
    pub enlaces_vertices: Vec<EnlaceVertices>,
    /// formato y mezcla de cada color (índice = render target)
    pub colores: Vec<(vk::Format, Mezcla)>,
    pub topologia: vk::PrimitiveTopology,
    /// formato del adjunto de profundidad/estarcido (UNDEFINED: sin él)
    pub formato_prof: vk::Format,
    pub prof: ProfEstado,
    /// cara que se descarta y sentido de la cara de delante (setCullMode:, setFrontFacingWinding:); en Vulkan 1.2 van
    /// en el pipeline, así que hay uno por combinación
    pub cull: vk::CullModeFlags,
    pub horario: bool,
    /// MTLTriangleFillMode: 1 líneas
    pub relleno: u32,
    /// hay sesgo de profundidad (el valor es dinámico)
    pub sesgo: bool,
    /// muestras por píxel (rasterSampleCount; 1 sin MSAA)
    pub muestras: u32,
}

pub struct PipelineRender {
    pipeline: vk::Pipeline,
    layout: vk::PipelineLayout,
    sets: [vk::DescriptorSetLayout; 2],
    enlaces: [Vec<(u32, vk::DescriptorType, u32)>; 2],
    pase: vk::RenderPass,
    /// La variante con desplazamientos de buffer: push constants de vertex (0..64) y fragment (64..128).
    empuje: bool,
    /// el fragment lee el color de destino: hace falta una barrera tras los dibujos anteriores
    lee_destino: bool,
}

fn tipo_descriptor(r: &Recurso) -> vk::DescriptorType {
    match r {
        Recurso::Buffer { .. } => vk::DescriptorType::STORAGE_BUFFER,
        Recurso::Textura { .. } => vk::DescriptorType::SAMPLED_IMAGE,
        Recurso::TexturaEscritura { .. } => vk::DescriptorType::STORAGE_IMAGE,
        Recurso::Sampler { .. } | Recurso::SamplerFijo { .. } => vk::DescriptorType::SAMPLER,
        Recurso::Destino { .. } => vk::DescriptorType::INPUT_ATTACHMENT,
    }
}

/// Cómo empieza un color en un pase (MTLLoadAction).
#[derive(Clone, Copy, Debug)]
pub enum Carga {
    Cargar,
    Limpiar([f32; 4]),
    DaIgual,
}

/// Adjunto de profundidad/estarcido de un pase (MTLRenderPassDepthAttachmentDescriptor y el de estarcido, sobre la
/// misma textura: Vulkan no admite dos adjuntos separados en un subpase).
pub struct ProfPase<'a> {
    pub textura: &'a Textura,
    pub nivel: u32,
    pub capa: u32,
    /// carga y guardar de la profundidad y del estarcido
    pub cargas: [vk::AttachmentLoadOp; 2],
    pub guardar: [bool; 2],
    pub limpiar_prof: f32,
    pub limpiar_estarcido: u32,
    /// textura (de una muestra), nivel, capa y modo (MTLMultisampleDepthResolveFilter) para resolve de profundidad MSAA
    pub resolver: Option<(&'a Textura, u32, u32, u32)>,
}

pub struct ColorPase<'a> {
    pub textura: &'a Textura,
    pub nivel: u32,
    pub capa: u32,
    pub carga: Carga,
    pub guardar: bool,
    /// textura (de una muestra), nivel y capa donde se resuelve este color multimuestra (MTLStoreActionMultisampleResolve)
    pub resolver: Option<(&'a Textura, u32, u32)>,
}

pub struct Dibujo<'a> {
    pub pipeline: &'a PipelineRender,
    /// recursos por binding del vertex (set 0) y del fragment (set 1)
    pub recursos: [HashMap<u32, Enlazado<'a>>; 2],
    pub vertices: Vec<(u32, &'a Buffer, u64)>,
    /// buffer de índices, desplazamiento y si son de 32 bits
    pub indices: Option<(&'a Buffer, u64, bool)>,
    pub primero: u32,
    pub cuenta: u32,
    pub instancias: u32,
    pub primera_instancia: u32,
    pub base_vertice: i32,
    /// x, y, ancho, alto, profundidad mínima y máxima (como MTLViewport)
    pub viewport: [f32; 6],
    pub tijera: Option<[i32; 4]>,
    /// referencia del estarcido (frente, dorso)
    pub referencia: [u32; 2],
    /// color constante de mezcla (setBlendColorRed:green:blue:alpha:)
    pub color_mezcla: [f32; 4],
    /// sesgo de profundidad: constante, pendiente y límite
    pub sesgo: [f32; 3],
    /// Desplazamientos de buffer del vertex y del fragment (variante con desplazamientos; si no, vacíos).
    pub deltas: [Vec<u32>; 2],
}

/// Formato de profundidad y cargas/guardar de la profundidad y del estarcido.
type ProfCompat = (vk::Format, [vk::AttachmentLoadOp; 2], [bool; 2]);

/// Render pass de un pase o compatible con un pipeline: colores (0..n), profundidad (n, si hay) y, detrás, los colores
/// resueltos (`resolver[i]`: formato del color i resuelto). Con un solo subpase, Vulkan no mira los adjuntos de resolve
/// para la compatibilidad con el pipeline. Con una muestra, cada color también es input attachment (el fragment puede
/// leer el destino); con MSAA no (el traductor lee el destino como subpassInput de una muestra).
#[allow(clippy::too_many_arguments)]
fn pase_compatible(d: &ash::Device, formatos: &[vk::Format], cargas: &[vk::AttachmentLoadOp], guardar: &[bool], prof: Option<ProfCompat>, muestras: u32, resolver: &[Option<vk::Format>], prof_res: Option<(vk::Format, u32)>) -> Res<vk::RenderPass> {
    let st = |g: bool| if g { vk::AttachmentStoreOp::STORE } else { vk::AttachmentStoreOp::DONT_CARE };
    let flag_muestras = vk::SampleCountFlags::from_raw(muestras.max(1));
    if let Some((f_res, modo)) = prof_res {
        // Resolve de profundidad MSAA: Vulkan 1.2 core (vkCreateRenderPass2 + SubpassDescriptionDepthStencilResolve)
        let mut att: Vec<vk::AttachmentDescription2> = formatos
            .iter()
            .enumerate()
            .map(|(i, &f)| {
                vk::AttachmentDescription2::default()
                    .format(f)
                    .samples(flag_muestras)
                    .load_op(cargas.get(i).copied().unwrap_or(vk::AttachmentLoadOp::LOAD))
                    .store_op(if guardar.get(i).copied().unwrap_or(true) { vk::AttachmentStoreOp::STORE } else { vk::AttachmentStoreOp::DONT_CARE })
                    .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                    .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                    .initial_layout(vk::ImageLayout::GENERAL)
                    .final_layout(vk::ImageLayout::GENERAL)
            })
            .collect();
        let refs: Vec<vk::AttachmentReference2> = (0..formatos.len() as u32).map(|i| vk::AttachmentReference2::default().attachment(i).layout(vk::ImageLayout::GENERAL)).collect();
        let mut ref_prof = vk::AttachmentReference2::default().attachment(vk::ATTACHMENT_UNUSED).layout(vk::ImageLayout::GENERAL);
        if let Some((f, c, g)) = prof {
            ref_prof.attachment = att.len() as u32;
            att.push(
                vk::AttachmentDescription2::default()
                    .format(f)
                    .samples(flag_muestras)
                    .load_op(c[0])
                    .store_op(st(g[0]))
                    .stencil_load_op(c[1])
                    .stencil_store_op(st(g[1]))
                    .initial_layout(vk::ImageLayout::GENERAL)
                    .final_layout(vk::ImageLayout::GENERAL),
            );
        }
        let mut refs_res = Vec::new();
        if resolver.iter().any(|r| r.is_some()) {
            for r in resolver.iter().chain(std::iter::repeat(&None)).take(formatos.len()) {
                match r {
                    Some(f) => {
                        refs_res.push(vk::AttachmentReference2::default().attachment(att.len() as u32).layout(vk::ImageLayout::GENERAL));
                        att.push(
                            vk::AttachmentDescription2::default()
                                .format(*f)
                                .samples(vk::SampleCountFlags::TYPE_1)
                                .load_op(vk::AttachmentLoadOp::DONT_CARE)
                                .store_op(vk::AttachmentStoreOp::STORE)
                                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                                .initial_layout(vk::ImageLayout::GENERAL)
                                .final_layout(vk::ImageLayout::GENERAL),
                        );
                    }
                    None => refs_res.push(vk::AttachmentReference2::default().attachment(vk::ATTACHMENT_UNUSED).layout(vk::ImageLayout::GENERAL)),
                }
            }
        }
        let ref_prof_res = vk::AttachmentReference2::default().attachment(att.len() as u32).layout(vk::ImageLayout::GENERAL);
        att.push(
            vk::AttachmentDescription2::default()
                .format(f_res)
                .samples(vk::SampleCountFlags::TYPE_1)
                .load_op(vk::AttachmentLoadOp::DONT_CARE)
                .store_op(vk::AttachmentStoreOp::STORE)
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(vk::ImageLayout::GENERAL)
                .final_layout(vk::ImageLayout::GENERAL),
        );
        let modo_vk = match modo {
            1 => vk::ResolveModeFlags::MIN,
            2 => vk::ResolveModeFlags::MAX,
            _ => vk::ResolveModeFlags::SAMPLE_ZERO,
        };
        let mut ds_res = vk::SubpassDescriptionDepthStencilResolve::default()
            .depth_resolve_mode(modo_vk)
            .stencil_resolve_mode(vk::ResolveModeFlags::NONE)
            .depth_stencil_resolve_attachment(&ref_prof_res);
        let mut sub0 = vk::SubpassDescription2::default()
            .pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS)
            .color_attachments(&refs)
            .push_next(&mut ds_res);
        if muestras <= 1 {
            sub0 = sub0.input_attachments(&refs);
        }
        if !refs_res.is_empty() {
            sub0 = sub0.resolve_attachments(&refs_res);
        }
        if prof.is_some() {
            sub0 = sub0.depth_stencil_attachment(&ref_prof);
        }
        let sub = [sub0];
        let dep = [vk::SubpassDependency2::default()
            .src_subpass(0)
            .dst_subpass(0)
            .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS)
            .dst_stage_mask(vk::PipelineStageFlags::FRAGMENT_SHADER | vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS)
            .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE)
            .dst_access_mask(vk::AccessFlags::INPUT_ATTACHMENT_READ | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ)
            .dependency_flags(vk::DependencyFlags::BY_REGION)];
        // SAFETY: estructuras válidas de este dispositivo (Vulkan 1.2+).
        return unsafe { d.create_render_pass2(&vk::RenderPassCreateInfo2::default().attachments(&att).subpasses(&sub).dependencies(&dep), None) }.map_err(err("vkCreateRenderPass2"));
    }
    let mut att: Vec<vk::AttachmentDescription> = formatos
        .iter()
        .enumerate()
        .map(|(i, &f)| {
            vk::AttachmentDescription::default()
                .format(f)
                .samples(flag_muestras)
                .load_op(cargas.get(i).copied().unwrap_or(vk::AttachmentLoadOp::LOAD))
                .store_op(if guardar.get(i).copied().unwrap_or(true) { vk::AttachmentStoreOp::STORE } else { vk::AttachmentStoreOp::DONT_CARE })
                .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                .initial_layout(vk::ImageLayout::GENERAL)
                .final_layout(vk::ImageLayout::GENERAL)
        })
        .collect();
    let refs: Vec<vk::AttachmentReference> = (0..formatos.len() as u32).map(|i| vk::AttachmentReference::default().attachment(i).layout(vk::ImageLayout::GENERAL)).collect();
    let mut ref_prof = vk::AttachmentReference::default().attachment(vk::ATTACHMENT_UNUSED).layout(vk::ImageLayout::GENERAL);
    if let Some((f, c, g)) = prof {
        ref_prof.attachment = att.len() as u32;
        att.push(
            vk::AttachmentDescription::default()
                .format(f)
                .samples(flag_muestras)
                .load_op(c[0])
                .store_op(st(g[0]))
                .stencil_load_op(c[1])
                .stencil_store_op(st(g[1]))
                .initial_layout(vk::ImageLayout::GENERAL)
                .final_layout(vk::ImageLayout::GENERAL),
        );
    }
    // cada color es también input attachment (el fragment puede leer el destino, `[[color(n)]]`), siempre, para que
    // todos los pases con los mismos formatos sean compatibles; la autodependencia permite la barrera entre dibujos
    let mut refs_res = Vec::new();
    if resolver.iter().any(|r| r.is_some()) {
        for r in resolver.iter().chain(std::iter::repeat(&None)).take(formatos.len()) {
            match r {
                Some(f) => {
                    refs_res.push(vk::AttachmentReference::default().attachment(att.len() as u32).layout(vk::ImageLayout::GENERAL));
                    att.push(
                        vk::AttachmentDescription::default()
                            .format(*f)
                            .samples(vk::SampleCountFlags::TYPE_1)
                            .load_op(vk::AttachmentLoadOp::DONT_CARE)
                            .store_op(vk::AttachmentStoreOp::STORE)
                            .stencil_load_op(vk::AttachmentLoadOp::DONT_CARE)
                            .stencil_store_op(vk::AttachmentStoreOp::DONT_CARE)
                            .initial_layout(vk::ImageLayout::GENERAL)
                            .final_layout(vk::ImageLayout::GENERAL),
                    );
                }
                None => refs_res.push(vk::AttachmentReference::default().attachment(vk::ATTACHMENT_UNUSED).layout(vk::ImageLayout::GENERAL)),
            }
        }
    }
    let mut sub = [vk::SubpassDescription::default().pipeline_bind_point(vk::PipelineBindPoint::GRAPHICS).color_attachments(&refs)];
    if muestras <= 1 {
        sub[0] = sub[0].input_attachments(&refs);
    }
    if !refs_res.is_empty() {
        sub[0] = sub[0].resolve_attachments(&refs_res);
    }
    if prof.is_some() {
        sub[0] = sub[0].depth_stencil_attachment(&ref_prof);
    }
    let dep = [vk::SubpassDependency::default()
        .src_subpass(0)
        .dst_subpass(0)
        .src_stage_mask(vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS)
        .dst_stage_mask(vk::PipelineStageFlags::FRAGMENT_SHADER | vk::PipelineStageFlags::EARLY_FRAGMENT_TESTS)
        .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE)
        .dst_access_mask(vk::AccessFlags::INPUT_ATTACHMENT_READ | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_READ)
        .dependency_flags(vk::DependencyFlags::BY_REGION)];
    // SAFETY: estructuras válidas de este dispositivo.
    unsafe { d.create_render_pass(&vk::RenderPassCreateInfo::default().attachments(&att).subpasses(&sub).dependencies(&dep), None) }.map_err(err("vkCreateRenderPass"))
}

impl Motor {
    pub fn pipeline_render(&self, desc: &DescRender) -> Res<PipelineRender> {
        let d = &self.gpu.device;
        let etapas = [Some(desc.vertex), desc.fragment];
        let flags = [vk::ShaderStageFlags::VERTEX, vk::ShaderStageFlags::FRAGMENT];
        // SAFETY: objetos de este dispositivo; el SPIR-V viene del traductor.
        unsafe {
            let mut sets = [vk::DescriptorSetLayout::null(); 2];
            let mut enlaces: [Vec<(u32, vk::DescriptorType, u32)>; 2] = [Vec::new(), Vec::new()];
            for k in 0..2 {
                if let Some(t) = etapas[k] {
                    enlaces[k] = t.enlaces.iter().map(|e| (e.binding, tipo_descriptor(&e.recurso), crate::air::spirv::cuenta_de(t, e))).collect();
                }
                let binds: Vec<vk::DescriptorSetLayoutBinding> =
                    enlaces[k].iter().map(|&(b, ty, n)| vk::DescriptorSetLayoutBinding::default().binding(b).descriptor_type(ty).descriptor_count(n).stage_flags(flags[k])).collect();
                sets[k] = d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&binds), None).map_err(err("dsl"))?;
            }
            let empuje = etapas.iter().flatten().any(|t| !t.desplazamientos.is_empty());
            let pc = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT).offset(0).size(128)];
            let mut lci = vk::PipelineLayoutCreateInfo::default().set_layouts(&sets);
            if empuje {
                lci = lci.push_constant_ranges(&pc);
            }
            let layout = d.create_pipeline_layout(&lci, None).map_err(err("pl"))?;
            let formatos: Vec<vk::Format> = desc.colores.iter().map(|c| c.0).collect();
            let prof_compat = (desc.formato_prof != vk::Format::UNDEFINED).then_some((desc.formato_prof, [vk::AttachmentLoadOp::LOAD; 2], [true; 2]));
            let muestras = self.ajustar_muestras(desc.muestras);
            let pase = pase_compatible(d, &formatos, &[], &[], prof_compat, muestras, &[], None)?;
            let mut modulos = Vec::new();
            let mut stages = Vec::new();
            for k in 0..2 {
                if let Some(t) = etapas[k] {
                    let sm = d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&t.spirv), None).map_err(err("vkCreateShaderModule"))?;
                    modulos.push(sm);
                    stages.push(vk::PipelineShaderStageCreateInfo::default().stage(flags[k]).module(sm).name(c"main"));
                }
            }
            let vb: Vec<vk::VertexInputBindingDescription> = desc
                .enlaces_vertices
                .iter()
                .map(|e| vk::VertexInputBindingDescription::default().binding(e.buffer).stride(e.paso).input_rate(if e.por_instancia { vk::VertexInputRate::INSTANCE } else { vk::VertexInputRate::VERTEX }))
                .collect();
            let va: Vec<vk::VertexInputAttributeDescription> =
                desc.atributos.iter().map(|a| vk::VertexInputAttributeDescription::default().location(a.location).binding(a.buffer).format(a.formato).offset(a.offset)).collect();
            let vi = vk::PipelineVertexInputStateCreateInfo::default().vertex_binding_descriptions(&vb).vertex_attribute_descriptions(&va);
            let reiniciar = matches!(desc.topologia, vk::PrimitiveTopology::LINE_STRIP | vk::PrimitiveTopology::TRIANGLE_STRIP);
            let ia = vk::PipelineInputAssemblyStateCreateInfo::default().topology(desc.topologia).primitive_restart_enable(reiniciar);
            let vp = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
            let lineas = desc.relleno == 1 && self.gpu.lineas;
            let rs = vk::PipelineRasterizationStateCreateInfo::default()
                .polygon_mode(if lineas { vk::PolygonMode::LINE } else { vk::PolygonMode::FILL })
                .line_width(1.0)
                .cull_mode(desc.cull)
                // el viewport de altura negativa deja la Y como en Metal, así que el sentido es el mismo
                .front_face(if desc.horario { vk::FrontFace::CLOCKWISE } else { vk::FrontFace::COUNTER_CLOCKWISE })
                .depth_bias_enable(desc.sesgo);
            let aspecto = crate::formatos::aspecto(desc.formato_prof);
            let p = &desc.prof;
            let hay_prof = desc.formato_prof != vk::Format::UNDEFINED && aspecto.contains(vk::ImageAspectFlags::DEPTH);
            let hay_estarcido = desc.formato_prof != vk::Format::UNDEFINED && aspecto.contains(vk::ImageAspectFlags::STENCIL) && p.estarcido.iter().any(|e| e.activo);
            let dss = vk::PipelineDepthStencilStateCreateInfo::default()
                .depth_test_enable(hay_prof)
                .depth_write_enable(hay_prof && p.escribir)
                .depth_compare_op(comparacion(p.comparacion))
                .stencil_test_enable(hay_estarcido)
                .front(cara(&p.estarcido[0]))
                .back(cara(&p.estarcido[1]))
                .max_depth_bounds(1.0);
            let ms = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::from_raw(muestras));
            let cb: Vec<vk::PipelineColorBlendAttachmentState> = desc
                .colores
                .iter()
                .map(|(_, m)| {
                    vk::PipelineColorBlendAttachmentState::default()
                        .blend_enable(m.activa)
                        .src_color_blend_factor(m.src_color)
                        .dst_color_blend_factor(m.dst_color)
                        .color_blend_op(m.op_color)
                        .src_alpha_blend_factor(m.src_alfa)
                        .dst_alpha_blend_factor(m.dst_alfa)
                        .alpha_blend_op(m.op_alfa)
                        .color_write_mask(m.mascara)
                })
                .collect();
            let cbs = vk::PipelineColorBlendStateCreateInfo::default().attachments(&cb);
            let din = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR, vk::DynamicState::BLEND_CONSTANTS, vk::DynamicState::STENCIL_REFERENCE, vk::DynamicState::DEPTH_BIAS];
            let ds = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&din);
            let ci = [vk::GraphicsPipelineCreateInfo::default()
                .stages(&stages)
                .vertex_input_state(&vi)
                .input_assembly_state(&ia)
                .viewport_state(&vp)
                .rasterization_state(&rs)
                .multisample_state(&ms)
                .color_blend_state(&cbs)
                .depth_stencil_state(&dss)
                .dynamic_state(&ds)
                .layout(layout)
                .render_pass(pase)
                .subpass(0)];
            let r = d.create_graphics_pipelines(vk::PipelineCache::null(), &ci, None);
            for sm in modulos {
                d.destroy_shader_module(sm, None);
            }
            let pipeline = r.map_err(|(_, e)| format!("vkCreateGraphicsPipelines: {e:?}"))?[0];
            let lee_destino = desc.fragment.is_some_and(|f| f.enlaces.iter().any(|e| matches!(e.recurso, Recurso::Destino { .. })));
            Ok(PipelineRender { pipeline, layout, sets, enlaces, pase, empuje, lee_destino })
        }
    }

    /// Un pase de render con sus dibujos (un MTLRenderCommandEncoder entero), con espera.
    pub fn pase_render(&self, colores: &[ColorPase], prof: Option<&ProfPase>, dibujos: &[Dibujo]) -> Res<()> {
        // Si algún dibujo lee un adjunto de color del propio pase como SAMPLED_IMAGE (p. ej. texture(0) con
        // same0=true y fc_framebuffer_fetch=0), Vulkan prohíbe leerlo en el mismo pase sin cerrarlo antes:
        // en llvmpipe los tiles del dibujo previo no se vuelcan a la imagen hasta vkCmdEndRenderPass.
        // Partimos en sub-pases (STORE → barrera → LOAD) justo antes de cada dibujo que lea un color activo.
        if !colores.is_empty() && !dibujos.is_empty() {
            let lee_color_como_tex = |dib: &Dibujo| {
                dib.recursos[1].values().any(|r| match r {
                    Enlazado::Textura(t) => colores.iter().any(|c| c.textura.image == t.image),
                    _ => false,
                })
            };
            let hay_limpiar = colores.iter().any(|c| matches!(c.carga, Carga::Limpiar(_)));
            let mut cortes: Vec<usize> = Vec::new();
            for (k, dib) in dibujos.iter().enumerate() {
                if lee_color_como_tex(dib) && (k > 0 || hay_limpiar) {
                    cortes.push(k);
                }
            }
            if !cortes.is_empty() {
                let mut tramos: Vec<&[Dibujo]> = Vec::new();
                let mut inicio = 0;
                for c in cortes {
                    tramos.push(&dibujos[inicio..c]);
                    inicio = c;
                }
                tramos.push(&dibujos[inicio..]);
                let n = tramos.len();
                for (i, tramo) in tramos.into_iter().enumerate() {
                    let cs: Vec<ColorPase> = colores
                        .iter()
                        .map(|c| ColorPase {
                            textura: c.textura,
                            nivel: c.nivel,
                            capa: c.capa,
                            carga: if i == 0 { c.carga } else { Carga::Cargar },
                            guardar: if i + 1 < n { true } else { c.guardar },
                            resolver: if i + 1 < n { None } else { c.resolver },
                        })
                        .collect();
                    let pp = prof.map(|p| ProfPase {
                        textura: p.textura,
                        nivel: p.nivel,
                        capa: p.capa,
                        cargas: if i == 0 { p.cargas } else { [vk::AttachmentLoadOp::LOAD; 2] },
                        guardar: if i + 1 < n { [true, true] } else { p.guardar },
                        limpiar_prof: p.limpiar_prof,
                        limpiar_estarcido: p.limpiar_estarcido,
                        resolver: if i + 1 < n { None } else { p.resolver },
                    });
                    self.pase_render(&cs, pp.as_ref(), tramo)?;
                }
                return Ok(());
            }
        }
        let d = &self.gpu.device;
        // el tamaño, del primer color o de la profundidad (un pase solo de profundidad, como un mapa de sombras)
        let (t0, nivel0) = match (colores.first(), prof) {
            (Some(c), _) => (c.textura, c.nivel),
            (None, Some(p)) => (p.textura, p.nivel),
            (None, None) => return Err("pase sin colores ni profundidad".into()),
        };
        let (ancho, alto) = (t0.ancho, t0.alto);
        // SAFETY: objetos de este dispositivo; todo vive hasta después de la espera.
        unsafe {
            let formatos: Vec<vk::Format> = colores.iter().map(|c| c.textura.formato).collect();
            let cargas: Vec<vk::AttachmentLoadOp> = colores
                .iter()
                .map(|c| match c.carga {
                    Carga::Cargar => vk::AttachmentLoadOp::LOAD,
                    Carga::Limpiar(_) => vk::AttachmentLoadOp::CLEAR,
                    Carga::DaIgual => vk::AttachmentLoadOp::DONT_CARE,
                })
                .collect();
            let guardar: Vec<bool> = colores.iter().map(|c| c.guardar).collect();
            let muestras = t0.muestras.max(1);
            let resolver: Vec<Option<vk::Format>> = colores.iter().map(|c| c.resolver.map(|r| r.0.formato)).collect();
            let prof_res = prof.and_then(|p| p.resolver.map(|(t, _, _, modo)| (t.formato, modo)));
            let pase = pase_compatible(d, &formatos, &cargas, &guardar, prof.map(|p| (p.textura.formato, p.cargas, p.guardar)), muestras, &resolver, prof_res)?;
            // vistas de un nivel y una capa (las de los attachments no pueden abarcar más)
            let mut vistas: Vec<vk::ImageView> = Vec::new();
            for c in colores {
                let sr = vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).base_mip_level(c.nivel).level_count(1).base_array_layer(c.capa).layer_count(1);
                let v = d
                    .create_image_view(&vk::ImageViewCreateInfo::default().image(c.textura.image).view_type(vk::ImageViewType::TYPE_2D).format(c.textura.formato).subresource_range(sr), None)
                    .map_err(err("vkCreateImageView"))?;
                vistas.push(v);
            }
            if let Some(p) = prof {
                let sr = vk::ImageSubresourceRange::default().aspect_mask(crate::formatos::aspecto(p.textura.formato)).base_mip_level(p.nivel).level_count(1).base_array_layer(p.capa).layer_count(1);
                let v = d
                    .create_image_view(&vk::ImageViewCreateInfo::default().image(p.textura.image).view_type(vk::ImageViewType::TYPE_2D).format(p.textura.formato).subresource_range(sr), None)
                    .map_err(err("vkCreateImageView"))?;
                vistas.push(v);
            }
            // colores resueltos, detrás (en el orden de los colores)
            for c in colores {
                if let Some((t, nivel, capa)) = c.resolver {
                    let sr = vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).base_mip_level(nivel).level_count(1).base_array_layer(capa).layer_count(1);
                    let v = d.create_image_view(&vk::ImageViewCreateInfo::default().image(t.image).view_type(vk::ImageViewType::TYPE_2D).format(t.formato).subresource_range(sr), None).map_err(err("vkCreateImageView"))?;
                    vistas.push(v);
                }
            }
            // profundidad resuelta, al final
            if let Some(p) = prof {
                if let Some((t, nivel, capa, _)) = p.resolver {
                    let sr = vk::ImageSubresourceRange::default().aspect_mask(crate::formatos::aspecto(t.formato)).base_mip_level(nivel).level_count(1).base_array_layer(capa).layer_count(1);
                    let v = d.create_image_view(&vk::ImageViewCreateInfo::default().image(t.image).view_type(vk::ImageViewType::TYPE_2D).format(t.formato).subresource_range(sr), None).map_err(err("vkCreateImageView"))?;
                    vistas.push(v);
                }
            }
            let (ancho, alto) = (ancho >> nivel0, alto >> nivel0);
            let (ancho, alto) = (ancho.max(1), alto.max(1));
            let fb = d.create_framebuffer(&vk::FramebufferCreateInfo::default().render_pass(pase).attachments(&vistas).width(ancho).height(alto).layers(1), None).map_err(err("vkCreateFramebuffer"))?;
            let mut limpiar: Vec<vk::ClearValue> = colores
                .iter()
                .map(|c| vk::ClearValue { color: vk::ClearColorValue { float32: if let Carga::Limpiar(v) = c.carga { v } else { [0.0; 4] } } })
                .collect();
            if let Some(p) = prof {
                limpiar.push(vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth: p.limpiar_prof, stencil: p.limpiar_estarcido } });
            }
            limpiar.resize(vistas.len(), vk::ClearValue::default());
            // descriptores: un set por etapa y dibujo
            let mut tam: HashMap<vk::DescriptorType, u32> = HashMap::new();
            for dib in dibujos {
                for e in dib.pipeline.enlaces.iter().flatten() {
                    *tam.entry(e.1).or_default() += e.2;
                }
            }
            let sizes: Vec<vk::DescriptorPoolSize> = tam.iter().map(|(&t, &n)| vk::DescriptorPoolSize::default().ty(t).descriptor_count(n)).collect();
            let pool = d
                .create_descriptor_pool(
                    &vk::DescriptorPoolCreateInfo::default().max_sets((dibujos.len() * 2).max(1) as u32).pool_sizes(if sizes.is_empty() { &[vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLER, descriptor_count: 1 }] } else { &sizes }),
                    None,
                )
                .map_err(err("pool"))?;
            let mut sets_por_dibujo = Vec::new();
            for dib in dibujos {
                let sets = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&dib.pipeline.sets)).map_err(err("set"))?;
                for k in 0..2 {
                    let mut binfos = Vec::new();
                    let mut iinfos = Vec::new();
                    for &(b, ty, n) in &dib.pipeline.enlaces[k] {
                        for i in 0..n {
                            match dib.recursos[k].get(&crate::motor::clave(b, i)) {
                                Some(Enlazado::Buffer(buf)) => binfos.push((b, i, ty, vk::DescriptorBufferInfo::default().buffer(buf.buf).range(vk::WHOLE_SIZE))),
                                Some(Enlazado::BufferDesde(buf, off)) => binfos.push((b, i, ty, vk::DescriptorBufferInfo::default().buffer(buf.buf).offset(*off).range(vk::WHOLE_SIZE))),
                                Some(Enlazado::Textura(t)) => iinfos.push((b, i, ty, vk::DescriptorImageInfo::default().image_view(if ty == vk::DescriptorType::STORAGE_IMAGE { t.vista } else { t.vista_muestreo }).image_layout(vk::ImageLayout::GENERAL))),
                                Some(Enlazado::Sampler(s)) => iinfos.push((b, i, ty, vk::DescriptorImageInfo::default().sampler(*s))),
                                Some(Enlazado::Destino(c)) if (*c as usize) < colores.len() => iinfos.push((b, i, ty, vk::DescriptorImageInfo::default().image_view(vistas[*c as usize]).image_layout(vk::ImageLayout::GENERAL))),
                                Some(Enlazado::Destino(_)) | None => {
                                    d.destroy_descriptor_pool(pool, None);
                                    d.destroy_framebuffer(fb, None);
                                    d.destroy_render_pass(pase, None);
                                    for v in &vistas {
                                        d.destroy_image_view(*v, None);
                                    }
                                    return Err(format!("falta el recurso del binding {b} ({})", if k == 0 { "vertex" } else { "fragment" }));
                                }
                            }
                        }
                    }
                    let mut writes = Vec::new();
                    for (b, i, ty, info) in &binfos {
                        writes.push(vk::WriteDescriptorSet::default().dst_set(sets[k]).dst_binding(*b).dst_array_element(*i).descriptor_type(*ty).buffer_info(std::slice::from_ref(info)));
                    }
                    for (b, i, ty, info) in &iinfos {
                        writes.push(vk::WriteDescriptorSet::default().dst_set(sets[k]).dst_binding(*b).dst_array_element(*i).descriptor_type(*ty).image_info(std::slice::from_ref(info)));
                    }
                    d.update_descriptor_sets(&writes, &[]);
                }
                sets_por_dibujo.push(sets);
            }
            let r = self.una_vez(|d, cb| {
                let bi = vk::RenderPassBeginInfo::default().render_pass(pase).framebuffer(fb).render_area(vk::Rect2D { offset: vk::Offset2D::default(), extent: vk::Extent2D { width: ancho, height: alto } }).clear_values(&limpiar);
                d.cmd_begin_render_pass(cb, &bi, vk::SubpassContents::INLINE);
                for (k, (dib, sets)) in dibujos.iter().zip(&sets_por_dibujo).enumerate() {
                    let p = dib.pipeline;
                    if p.lee_destino && k > 0 {
                        // lo que escribieron los dibujos anteriores, visible para el input attachment
                        let mb = [vk::MemoryBarrier::default().src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE).dst_access_mask(vk::AccessFlags::INPUT_ATTACHMENT_READ)];
                        d.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT, vk::PipelineStageFlags::FRAGMENT_SHADER, vk::DependencyFlags::BY_REGION, &mb, &[], &[]);
                    }
                    d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, p.pipeline);
                    d.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::GRAPHICS, p.layout, 0, sets, &[]);
                    if p.empuje {
                        let mut pc = [0u32; 32];
                        for (k, base) in [(0usize, 0usize), (1, 16)] {
                            for (j, &x) in dib.deltas[k].iter().take(16).enumerate() {
                                pc[base + j] = x;
                            }
                        }
                        let bytes: Vec<u8> = pc.iter().flat_map(|x| x.to_le_bytes()).collect();
                        d.cmd_push_constants(cb, p.layout, vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT, 0, &bytes);
                    }
                    let [x, y, w, h, zn, zf] = dib.viewport;
                    // Y de Metal hacia arriba: viewport con altura negativa
                    d.cmd_set_viewport(cb, 0, &[vk::Viewport { x, y: y + h, width: w, height: -h, min_depth: zn, max_depth: zf }]);
                    let t = dib.tijera.unwrap_or([0, 0, ancho as i32, alto as i32]);
                    d.cmd_set_scissor(cb, 0, &[vk::Rect2D { offset: vk::Offset2D { x: t[0].max(0), y: t[1].max(0) }, extent: vk::Extent2D { width: t[2].max(0) as u32, height: t[3].max(0) as u32 } }]);
                    d.cmd_set_stencil_reference(cb, vk::StencilFaceFlags::FRONT, dib.referencia[0]);
                    d.cmd_set_stencil_reference(cb, vk::StencilFaceFlags::BACK, dib.referencia[1]);
                    d.cmd_set_blend_constants(cb, &dib.color_mezcla);
                    d.cmd_set_depth_bias(cb, dib.sesgo[0], dib.sesgo[2], dib.sesgo[1]);
                    for &(b, buf, off) in &dib.vertices {
                        d.cmd_bind_vertex_buffers(cb, b, &[buf.buf], &[off]);
                    }
                    match dib.indices {
                        Some((buf, off, de32)) => {
                            d.cmd_bind_index_buffer(cb, buf.buf, off, if de32 { vk::IndexType::UINT32 } else { vk::IndexType::UINT16 });
                            d.cmd_draw_indexed(cb, dib.cuenta, dib.instancias.max(1), dib.primero, dib.base_vertice, dib.primera_instancia);
                        }
                        None => d.cmd_draw(cb, dib.cuenta, dib.instancias.max(1), dib.primero, dib.primera_instancia),
                    }
                }
                d.cmd_end_render_pass(cb);
                let mb = [vk::MemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::COLOR_ATTACHMENT_WRITE | vk::AccessFlags::DEPTH_STENCIL_ATTACHMENT_WRITE)
                    .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)];
                d.cmd_pipeline_barrier(
                    cb,
                    vk::PipelineStageFlags::COLOR_ATTACHMENT_OUTPUT | vk::PipelineStageFlags::LATE_FRAGMENT_TESTS,
                    vk::PipelineStageFlags::ALL_COMMANDS,
                    vk::DependencyFlags::empty(),
                    &mb,
                    &[],
                    &[],
                );
            });
            d.destroy_descriptor_pool(pool, None);
            d.destroy_framebuffer(fb, None);
            d.destroy_render_pass(pase, None);
            for v in vistas {
                d.destroy_image_view(v, None);
            }
            r
        }
    }
}

impl PipelineRender {
    pub fn destruir(self, m: &Motor) {
        let d = &m.gpu.device;
        // SAFETY: ya no se usa (las órdenes se esperan al ejecutarse).
        unsafe {
            d.destroy_pipeline(self.pipeline, None);
            d.destroy_pipeline_layout(self.layout, None);
            for s in self.sets {
                d.destroy_descriptor_set_layout(s, None);
            }
            d.destroy_render_pass(self.pase, None);
        }
    }
}
