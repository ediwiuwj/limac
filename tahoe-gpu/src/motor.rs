//! Motor de ejecución sobre Vulkan: lo que hará con la GPU el driver Metal de macOS. Buffers en memoria compartida
//! (memfd importado sin copias), texturas, samplers, pipelines a partir de shaders traducidos (`air::spirv`) y
//! despachos de cómputo. Las órdenes se ejecutan una a una con espera (aún sin colas asíncronas).

use std::collections::HashMap;

use ash::vk;

use crate::air::spirv::{Recurso, Traduccion};
use crate::vk::{err, Gpu, Res};

pub struct Motor {
    pub gpu: Gpu,
    pub(crate) pool: vk::CommandPool,
    /// Samplers constantes de los shaders (constexpr), uno por estado de Metal.
    constantes: std::sync::Mutex<HashMap<[u64; 2], vk::Sampler>>,
    /// Texturas 1x1 a cero para las que un shader usa y nadie enlazó (Metal lo permite si el shader no llega a
    /// leerlas): una por forma y por si se escribe (ver `textura_vacia`).
    vacias: [std::sync::OnceLock<Textura>; 14],
}

/// Buffer de Metal: memoria compartida (memfd) que ven a la vez la CPU, macOS y la GPU.
pub struct Buffer {
    pub ptr: *mut u8,
    pub len: usize,
    pub(crate) buf: vk::Buffer,
    mem: vk::DeviceMemory,
}

/// Forma de una textura (los tipos de MTLTextureType que hay en Vulkan).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Forma {
    D1,
    D1Array,
    D2,
    D2Array,
    D3,
    Cubo,
    CuboArray,
}

impl Forma {
    /// La forma de una textura de un shader traducido.
    pub fn de_spirv(dim: rspirv::spirv::Dim, arreglo: bool) -> Forma {
        use rspirv::spirv::Dim;
        match (dim, arreglo) {
            (Dim::Dim1D, false) => Forma::D1,
            (Dim::Dim1D, true) => Forma::D1Array,
            (Dim::Dim3D, _) => Forma::D3,
            (Dim::DimCube, false) => Forma::Cubo,
            (Dim::DimCube, true) => Forma::CuboArray,
            (_, true) => Forma::D2Array,
            _ => Forma::D2,
        }
    }
}

pub struct Textura {
    pub ancho: u32,
    pub alto: u32,
    /// profundidad (3D) o 1
    pub prof: u32,
    /// capas (arrays; 6 por cubo) o 1
    pub capas: u32,
    pub formato: vk::Format,
    pub bpp: u32,
    /// muestras por píxel (MSAA; 1 normalmente)
    pub muestras: u32,
    /// niveles de mipmap (1 si no tiene)
    pub niveles: u32,
    /// true si esta textura es dueña de `image` y `mem` (false para vistas de otra textura)
    pub dueno: bool,
    pub(crate) image: vk::Image,
    mem: vk::DeviceMemory,
    pub vista: vk::ImageView,
    /// Vista para muestrear: igual que `vista`, salvo en `A8Unorm`, que en Metal se lee como (0, 0, 0, a) y aquí vive
    /// en `R8`: esta vista reordena los canales a (0, 0, 0, R). Las escrituras usan `vista`.
    pub vista_muestreo: vk::ImageView,
}

pub struct PipelineComputo {
    pipeline: vk::Pipeline,
    layout: vk::PipelineLayout,
    set_layout: vk::DescriptorSetLayout,
    enlaces: Vec<(u32, vk::DescriptorType, u32)>,
}

/// Clave de `recursos` del elemento `i` de un binding (los arreglos de recursos de argument buffers; el 0 es el
/// binding solo).
pub fn clave(b: u32, i: u32) -> u32 {
    b | (i << 16)
}

/// Lo que se enlaza en un despacho, por binding (`clave`).
pub enum Enlazado<'a> {
    Buffer(&'a Buffer),
    /// buffer desde un desplazamiento (setBuffer:offset:atIndex:); alineado a minStorageBufferOffsetAlignment
    BufferDesde(&'a Buffer, u64),
    Textura(&'a Textura),
    Sampler(vk::Sampler),
    /// el color n del pase que se está dibujando, como input attachment (solo en fragment)
    Destino(u32),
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

impl Motor {
    pub fn new() -> Res<Motor> {
        let gpu = Gpu::new()?;
        let ci = vk::CommandPoolCreateInfo::default().queue_family_index(gpu.queue_family).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER);
        // SAFETY: dispositivo válido.
        let pool = unsafe { gpu.device.create_command_pool(&ci, None) }.map_err(err("vkCreateCommandPool"))?;
        Ok(Motor { gpu, pool, constantes: Default::default(), vacias: Default::default() })
    }

    /// Graba y ejecuta órdenes, esperando a que acaben.
    pub fn una_vez(&self, f: impl FnOnce(&ash::Device, vk::CommandBuffer)) -> Res<()> {
        let d = &self.gpu.device;
        // SAFETY: objetos de este dispositivo; se espera a la valla antes de liberar el command buffer.
        unsafe {
            let cb = d.allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(self.pool).command_buffer_count(1)).map_err(err("cb"))?[0];
            d.begin_command_buffer(cb, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT)).map_err(err("begin"))?;
            f(d, cb);
            d.end_command_buffer(cb).map_err(err("end"))?;
            let fence = d.create_fence(&vk::FenceCreateInfo::default(), None).map_err(err("fence"))?;
            let cbs = [cb];
            d.queue_submit(self.gpu.queue, &[vk::SubmitInfo::default().command_buffers(&cbs)], fence).map_err(err("vkQueueSubmit"))?;
            let r = d.wait_for_fences(&[fence], true, 10_000_000_000).map_err(err("vkWaitForFences"));
            d.destroy_fence(fence, None);
            d.free_command_buffers(self.pool, &cbs);
            r
        }
    }

    /// Buffer sobre una memoria compartida ya proyectada (`ptr` alineado a página, `len` múltiplo de página).
    ///
    /// # Safety
    /// `ptr` debe apuntar a `len` bytes proyectados que vivan más que el Buffer.
    pub unsafe fn buffer_en(&self, ptr: *mut u8, len: usize) -> Res<Buffer> {
        let d = &self.gpu.device;
        let hm = self.gpu.host_memory.as_ref().ok_or("la GPU no puede importar memoria del anfitrión")?;
        // SAFETY: lo garantiza quien llama (ptr válido); objetos de este dispositivo.
        unsafe {
            let mut hp = vk::MemoryHostPointerPropertiesEXT::default();
            (hm.fp().get_memory_host_pointer_properties_ext)(d.handle(), vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT, ptr.cast(), &mut hp)
                .result()
                .map_err(err("vkGetMemoryHostPointerPropertiesEXT"))?;
            let mut ext = vk::ExternalMemoryBufferCreateInfo::default().handle_types(vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT);
            let usos = vk::BufferUsageFlags::STORAGE_BUFFER | vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST | vk::BufferUsageFlags::VERTEX_BUFFER | vk::BufferUsageFlags::INDEX_BUFFER | vk::BufferUsageFlags::INDIRECT_BUFFER | vk::BufferUsageFlags::UNIFORM_BUFFER;
            let buf = d.create_buffer(&vk::BufferCreateInfo::default().size(len as u64).usage(usos).push_next(&mut ext), None).map_err(err("vkCreateBuffer"))?;
            let req = d.get_buffer_memory_requirements(buf);
            let ty = self.gpu.memory_type(req.memory_type_bits & hp.memory_type_bits, vk::MemoryPropertyFlags::HOST_VISIBLE).ok_or("sin tipo de memoria para importar")?;
            let mut imp = vk::ImportMemoryHostPointerInfoEXT::default().handle_type(vk::ExternalMemoryHandleTypeFlags::HOST_ALLOCATION_EXT).host_pointer(ptr.cast());
            let mem = d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(len as u64).memory_type_index(ty).push_next(&mut imp), None).map_err(err("vkAllocateMemory"))?;
            d.bind_buffer_memory(buf, mem, 0).map_err(err("vkBindBufferMemory"))?;
            Ok(Buffer { ptr, len, buf, mem })
        }
    }

    /// Copia entre buffers (blit de Metal: copyFromBuffer:...toBuffer:...).
    pub fn copiar_buffer(&self, de: &Buffer, de_off: u64, a: &Buffer, a_off: u64, len: u64) -> Res<()> {
        let r = [vk::BufferCopy::default().src_offset(de_off).dst_offset(a_off).size(len)];
        self.una_vez(|d, cb| {
            // SAFETY: objetos válidos durante la grabación.
            unsafe { d.cmd_copy_buffer(cb, de.buf, a.buf, &r) }
        })
    }

    /// Sampler de un sampler constante del shader (`constexpr sampler`) con su estado de Metal decodificado (ver
    /// `formatos::sampler_constante`); uno por estado y por motor.
    pub fn sampler_constante(&self, estado: [u64; 2]) -> Res<vk::Sampler> {
        let mut cache = self.constantes.lock().unwrap();
        if let Some(s) = cache.get(&estado) {
            return Ok(*s);
        }
        let (c, desconocidos) = crate::formatos::sampler_constante(estado);
        if !desconocidos.is_empty() {
            eprintln!("tahoe-gpu: sampler constante {:#018x} {:#x}: {} (se usa lo más parecido)", estado[0], estado[1], desconocidos.join(", "));
        }
        let lim = &self.gpu.props.limits;
        let aniso = c.anisotropia > 1 && lim.max_sampler_anisotropy > 1.0 && c.normalizadas;
        let mut ci = vk::SamplerCreateInfo::default()
            .mag_filter(c.mag)
            .min_filter(c.min)
            .mipmap_mode(c.mip.unwrap_or(vk::SamplerMipmapMode::NEAREST))
            .address_mode_u(c.direccion[0])
            .address_mode_v(c.direccion[1])
            .address_mode_w(c.direccion[2])
            .mip_lod_bias(c.sesgo.clamp(-lim.max_sampler_lod_bias, lim.max_sampler_lod_bias))
            .anisotropy_enable(aniso)
            .max_anisotropy((c.anisotropia as f32).min(lim.max_sampler_anisotropy))
            .compare_enable(c.comparar.is_some())
            .compare_op(c.comparar.unwrap_or(vk::CompareOp::NEVER))
            .min_lod(c.lod[0])
            // sin mipmaps se lee solo el nivel 0 (como en Metal): maxLod 0,25 con mipmapMode nearest
            .max_lod(if c.mip.is_none() { c.lod[0].max(0.0).min(0.25) } else { c.lod[1] })
            .border_color(c.borde)
            .unnormalized_coordinates(!c.normalizadas);
        if !c.normalizadas {
            // coordenadas en píxeles: Vulkan pide un filtro para todo, nivel 0, sujetar al borde y nada más
            let sujetar = |a: vk::SamplerAddressMode| if a == vk::SamplerAddressMode::CLAMP_TO_BORDER { a } else { vk::SamplerAddressMode::CLAMP_TO_EDGE };
            ci = ci
                .min_filter(c.mag)
                .mipmap_mode(vk::SamplerMipmapMode::NEAREST)
                .min_lod(0.0)
                .max_lod(0.0)
                .mip_lod_bias(0.0)
                .anisotropy_enable(false)
                .compare_enable(false)
                .address_mode_u(sujetar(c.direccion[0]))
                .address_mode_v(sujetar(c.direccion[1]));
        }
        if c.reduccion != 0 {
            // min/max necesita samplerFilterMinmax, que el dispositivo aún no activa: media ponderada
            eprintln!("tahoe-gpu: sampler constante {:#018x}: reducción min/max sin soporte (se usa la media)", estado[0]);
        }
        // SAFETY: dispositivo válido.
        let s = unsafe { self.gpu.device.create_sampler(&ci, None) }.map_err(err("vkCreateSampler"))?;
        cache.insert(estado, s);
        Ok(s)
    }

    /// Alineación que piden los desplazamientos de un storage buffer.
    pub fn alineacion_buffer(&self) -> u64 {
        self.gpu.props.limits.min_storage_buffer_offset_alignment
    }

    /// Buffer nuevo en un memfd propio (para pruebas).
    pub fn buffer(&self, len: usize) -> Res<Buffer> {
        let len = len.next_multiple_of(4096).max(4096);
        // SAFETY: llamadas al sistema con argumentos válidos.
        let ptr = unsafe {
            let fd = libc::memfd_create(c"tahoe-buffer".as_ptr(), libc::MFD_CLOEXEC);
            if fd < 0 || libc::ftruncate(fd, len as libc::off_t) != 0 {
                return Err("memfd".into());
            }
            let p = libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0);
            libc::close(fd);
            if p == libc::MAP_FAILED {
                return Err("mmap".into());
            }
            p.cast::<u8>()
        };
        // SAFETY: proyección propia de len bytes que el Buffer no libera (vive lo que el proceso; es para pruebas).
        unsafe { self.buffer_en(ptr, len) }
    }

    /// Textura 1x1 a cero de esa forma para un recurso que el shader usa y el encoder no puso (Metal admite nil si el
    /// shader no lo lee): se crea la primera vez y se reutiliza.
    pub fn textura_vacia(&self, forma: Forma, escritura: bool) -> Res<&Textura> {
        let k = forma as usize * 2 + escritura as usize;
        if let Some(t) = self.vacias[k].get() {
            return Ok(t);
        }
        let t = self.textura_forma(forma, 1, 1, 1, 1, vk::Format::R8G8B8A8_UNORM)?;
        let sr = vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).level_count(1).layer_count(vk::REMAINING_ARRAY_LAYERS);
        self.una_vez(|d, cb| {
            // SAFETY: imagen de este dispositivo en GENERAL.
            unsafe { d.cmd_clear_color_image(cb, t.image, vk::ImageLayout::GENERAL, &vk::ClearColorValue { float32: [0.0; 4] }, &[sr]) }
        })?;
        if let Err(t) = self.vacias[k].set(t) {
            t.destruir(self);
        }
        Ok(self.vacias[k].get().unwrap())
    }

    pub fn textura(&self, ancho: u32, alto: u32, formato: vk::Format) -> Res<Textura> {
        self.textura_forma(Forma::D2, ancho, alto, 1, 1, formato)
    }

    /// Textura de cualquier forma: `prof` para 3D, `capas` para arrays (en cubos, número de cubos).
    pub fn textura_forma(&self, forma: Forma, ancho: u32, alto: u32, prof: u32, capas: u32, formato: vk::Format) -> Res<Textura> {
        self.textura_completa(forma, ancho, alto, prof, capas, 1, formato)
    }

    /// Usos que la GPU admite para un formato con tiling óptimo (sampled, storage, color attachment).
    fn usos_formato(&self, formato: vk::Format) -> vk::ImageUsageFlags {
        // SAFETY: dispositivo físico de esta instancia.
        let p = unsafe { self.gpu.instance.get_physical_device_format_properties(self.gpu.phys, formato) }.optimal_tiling_features;
        let mut u = vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST;
        if p.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE) {
            u |= vk::ImageUsageFlags::SAMPLED;
        }
        if p.contains(vk::FormatFeatureFlags::STORAGE_IMAGE) {
            u |= vk::ImageUsageFlags::STORAGE;
        }
        if p.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT) {
            // también input attachment: un fragment puede leer el color de destino (`[[color(n)]]` como argumento)
            u |= vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::INPUT_ATTACHMENT;
        }
        if p.contains(vk::FormatFeatureFlags::DEPTH_STENCIL_ATTACHMENT) {
            u |= vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT;
        }
        u
    }

    /// Textura de cualquier forma y con `niveles` niveles de mipmap; los usos, los que admita el formato.
    #[allow(clippy::too_many_arguments)]
    pub fn textura_completa(&self, forma: Forma, ancho: u32, alto: u32, prof: u32, capas: u32, niveles: u32, formato: vk::Format) -> Res<Textura> {
        self.textura_muestras(forma, ancho, alto, prof, capas, niveles, 1, formato)
    }

    /// Muestras por píxel que admite la GPU para un formato de color o de profundidad (como bits de SampleCountFlags).
    pub fn muestras_admitidas(&self, formato: vk::Format) -> vk::SampleCountFlags {
        let l = &self.gpu.props.limits;
        let a = crate::formatos::aspecto(formato);
        if a.contains(vk::ImageAspectFlags::DEPTH) && a.contains(vk::ImageAspectFlags::STENCIL) {
            l.framebuffer_depth_sample_counts & l.framebuffer_stencil_sample_counts
        } else if a.contains(vk::ImageAspectFlags::DEPTH) {
            l.framebuffer_depth_sample_counts
        } else if a.contains(vk::ImageAspectFlags::STENCIL) {
            l.framebuffer_stencil_sample_counts
        } else {
            l.framebuffer_color_sample_counts
        }
    }

    /// Las muestras que se usan de verdad para `n` pedidas: la menor cuenta admitida por colores y profundidad que no
    /// sea menor que `n` (llvmpipe solo tiene 1 y 4; Metal admite 2). Texturas y pipelines usan la misma, así que siguen
    /// siendo compatibles.
    pub fn ajustar_muestras(&self, n: u32) -> u32 {
        if n <= 1 {
            return 1;
        }
        let l = &self.gpu.props.limits;
        let ok = l.framebuffer_color_sample_counts & l.framebuffer_depth_sample_counts;
        [2u32, 4, 8, 16, 32, 64].into_iter().find(|&m| m >= n && ok.contains(vk::SampleCountFlags::from_raw(m))).unwrap_or(1)
    }

    /// Como `textura_completa`, con `muestras` muestras por píxel (MTLTextureType2DMultisample y su array): solo 2D, un
    /// nivel, y sin uso de almacenamiento (las imágenes multimuestra no se escriben desde shaders).
    #[allow(clippy::too_many_arguments)]
    pub fn textura_muestras(&self, forma: Forma, ancho: u32, alto: u32, prof: u32, capas: u32, niveles: u32, muestras: u32, formato: vk::Format) -> Res<Textura> {
        let d = &self.gpu.device;
        let muestras = self.ajustar_muestras(muestras);
        let flag_muestras = vk::SampleCountFlags::from_raw(muestras);
        if muestras > 1 && (!muestras.is_power_of_two() || !self.muestras_admitidas(formato).contains(flag_muestras)) {
            return Err(format!("{muestras} muestras por píxel sin soporte en {formato:?}"));
        }
        let bpp = match formato {
            vk::Format::R32G32B32A32_SFLOAT | vk::Format::R32G32B32A32_UINT | vk::Format::R32G32B32A32_SINT => 16,
            vk::Format::R16G16B16A16_SFLOAT => 8,
            vk::Format::R8G8B8A8_UNORM | vk::Format::B8G8R8A8_UNORM | vk::Format::R32_SFLOAT | vk::Format::R32_UINT => 4,
            vk::Format::R16_SFLOAT => 2,
            vk::Format::R8_UNORM => 1,
            f => crate::formatos::bytes_de(f).ok_or_else(|| format!("formato {f:?} sin tamaño conocido"))?,
        };
        let (tipo, vista_t) = match forma {
            Forma::D1 => (vk::ImageType::TYPE_1D, vk::ImageViewType::TYPE_1D),
            Forma::D1Array => (vk::ImageType::TYPE_1D, vk::ImageViewType::TYPE_1D_ARRAY),
            Forma::D2 => (vk::ImageType::TYPE_2D, vk::ImageViewType::TYPE_2D),
            Forma::D2Array => (vk::ImageType::TYPE_2D, vk::ImageViewType::TYPE_2D_ARRAY),
            Forma::D3 => (vk::ImageType::TYPE_3D, vk::ImageViewType::TYPE_3D),
            Forma::Cubo => (vk::ImageType::TYPE_2D, vk::ImageViewType::CUBE),
            Forma::CuboArray => (vk::ImageType::TYPE_2D, vk::ImageViewType::CUBE_ARRAY),
        };
        let cubo = matches!(forma, Forma::Cubo | Forma::CuboArray);
        let alto = if matches!(forma, Forma::D1 | Forma::D1Array) { 1 } else { alto };
        let prof = if forma == Forma::D3 { prof.max(1) } else { 1 };
        let capas = if cubo { capas.max(1) * 6 } else if matches!(forma, Forma::D1Array | Forma::D2Array) { capas.max(1) } else { 1 };
        // SAFETY: objetos de este dispositivo.
        unsafe {
            let mut flags = vk::ImageCreateFlags::MUTABLE_FORMAT;
            if cubo {
                flags |= vk::ImageCreateFlags::CUBE_COMPATIBLE;
            }
            let ci = vk::ImageCreateInfo::default()
                .flags(flags)
                .image_type(tipo)
                .format(formato)
                .extent(vk::Extent3D { width: ancho, height: alto, depth: prof })
                .mip_levels(if muestras > 1 { 1 } else { niveles.max(1) })
                .array_layers(capas)
                .samples(flag_muestras)
                .tiling(vk::ImageTiling::OPTIMAL)
                .usage(if muestras > 1 { self.usos_formato(formato) & !vk::ImageUsageFlags::STORAGE } else { self.usos_formato(formato) })
                .initial_layout(vk::ImageLayout::UNDEFINED);
            let image = d.create_image(&ci, None).map_err(err("vkCreateImage"))?;
            let req = d.get_image_memory_requirements(image);
            let ty = self.gpu.memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL).ok_or("sin memoria para la imagen")?;
            let mem = d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty), None).map_err(err("vkAllocateMemory"))?;
            d.bind_image_memory(image, mem, 0).map_err(err("vkBindImageMemory"))?;
            let aspecto = crate::formatos::aspecto(formato);
            let niveles_eff = if muestras > 1 { 1 } else { niveles.max(1) };
            let sr = vk::ImageSubresourceRange::default().aspect_mask(aspecto).level_count(niveles_eff).layer_count(capas);
            let vista = d.create_image_view(&vk::ImageViewCreateInfo::default().image(image).view_type(vista_t).format(formato).subresource_range(sr), None).map_err(err("vkCreateImageView"))?;
            let t = Textura { ancho, alto, prof, capas, formato, bpp, muestras, niveles: niveles_eff, dueno: true, image, mem, vista, vista_muestreo: vista };
            // todas las texturas viven en GENERAL (se leen, muestrean y escriben sin más transiciones)
            self.una_vez(|d, cb| {
                let b = [vk::ImageMemoryBarrier::default().image(image).subresource_range(sr).old_layout(vk::ImageLayout::UNDEFINED).new_layout(vk::ImageLayout::GENERAL).dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)];
                d.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TOP_OF_PIPE, vk::PipelineStageFlags::ALL_COMMANDS, vk::DependencyFlags::empty(), &[], &[], &b);
            })?;
            Ok(t)
        }
    }

    /// `A8Unorm`: en Metal se muestrea como `(0, 0, 0, a)`, pero en Vulkan vive en `R8_UNORM`. Crea una vista de
    /// muestreo con swizzle `(0, 0, 0, R)` dejando `vista` intacta para escrituras/adjuntos.
    pub fn muestrear_como_alfa(&self, t: &mut Textura) -> Res<()> {
        if t.vista_muestreo != t.vista {
            return Ok(());
        }
        let vista_t = match (t.prof > 1, t.capas > 1) {
            (true, _) => vk::ImageViewType::TYPE_3D,
            (false, true) => vk::ImageViewType::TYPE_2D_ARRAY,
            _ => vk::ImageViewType::TYPE_2D,
        };
        let sr = vk::ImageSubresourceRange::default()
            .aspect_mask(vk::ImageAspectFlags::COLOR)
            .level_count(t.niveles)
            .layer_count(t.capas);
        let c = vk::ComponentMapping {
            r: vk::ComponentSwizzle::ZERO,
            g: vk::ComponentSwizzle::ZERO,
            b: vk::ComponentSwizzle::ZERO,
            a: vk::ComponentSwizzle::R,
        };
        // SAFETY: `t.image` es una imagen viva de este dispositivo.
        t.vista_muestreo = unsafe {
            self.gpu.device.create_image_view(
                &vk::ImageViewCreateInfo::default().image(t.image).view_type(vista_t).format(t.formato).components(c).subresource_range(sr),
                None,
            )
        }
        .map_err(err("vkCreateImageView"))?;
        Ok(())
    }

    /// Vista sobre la misma `vk::Image` de otra textura (newTextureViewWithPixelFormat:...), con distinto formato,
    /// tipo o subrango de niveles/capas. No es dueña de `image` ni de `mem`.
    #[allow(clippy::too_many_arguments)]
    pub fn vista_textura(&self, orig: &Textura, forma: Forma, formato: vk::Format, nivel0: u32, niveles: u32, capa0: u32, capas: u32, como_alfa: bool) -> Res<Textura> {
        let bpp = crate::formatos::bytes_de(formato).unwrap_or(orig.bpp);
        let vista_t = match forma {
            Forma::D1 => vk::ImageViewType::TYPE_1D,
            Forma::D1Array => vk::ImageViewType::TYPE_1D_ARRAY,
            Forma::D2 => vk::ImageViewType::TYPE_2D,
            Forma::D2Array => vk::ImageViewType::TYPE_2D_ARRAY,
            Forma::D3 => vk::ImageViewType::TYPE_3D,
            Forma::Cubo => vk::ImageViewType::CUBE,
            Forma::CuboArray => vk::ImageViewType::CUBE_ARRAY,
        };
        let nivel0 = nivel0.min(orig.niveles.saturating_sub(1));
        let niveles_eff = niveles.max(1).min(orig.niveles.saturating_sub(nivel0)).max(1);
        let capa0 = capa0.min(orig.capas.saturating_sub(1));
        let capas_eff = capas.max(1).min(orig.capas.saturating_sub(capa0)).max(1);
        let aspecto = crate::formatos::aspecto(formato);
        let sr = vk::ImageSubresourceRange::default()
            .aspect_mask(aspecto)
            .base_mip_level(nivel0)
            .level_count(niveles_eff)
            .base_array_layer(capa0)
            .layer_count(capas_eff);
        // SAFETY: `orig.image` es una imagen viva creada con MUTABLE_FORMAT.
        let vista = unsafe {
            self.gpu.device.create_image_view(
                &vk::ImageViewCreateInfo::default().image(orig.image).view_type(vista_t).format(formato).subresource_range(sr),
                None,
            )
        }
        .map_err(err("vkCreateImageView(vista)"))?;
        let vista_muestreo = if como_alfa {
            let c = vk::ComponentMapping {
                r: vk::ComponentSwizzle::ZERO,
                g: vk::ComponentSwizzle::ZERO,
                b: vk::ComponentSwizzle::ZERO,
                a: vk::ComponentSwizzle::R,
            };
            unsafe {
                self.gpu.device.create_image_view(
                    &vk::ImageViewCreateInfo::default().image(orig.image).view_type(vista_t).format(formato).components(c).subresource_range(sr),
                    None,
                )
            }
            .map_err(err("vkCreateImageView(vista alfa)"))?
        } else {
            vista
        };
        Ok(Textura {
            ancho: (orig.ancho >> nivel0).max(1),
            alto: (orig.alto >> nivel0).max(1),
            prof: (orig.prof >> nivel0).max(1),
            capas: capas_eff,
            formato,
            bpp,
            muestras: orig.muestras,
            niveles: niveles_eff,
            dueno: false,
            image: orig.image,
            mem: orig.mem,
            vista,
            vista_muestreo,
        })
    }

    /// `generateMipmapsForTexture:`: cada nivel a partir del anterior con vkCmdBlitImage.
    pub fn mipmaps(&self, t: &Textura) -> Res<()> {
        if t.niveles <= 1 {
            return Ok(());
        }
        let aspecto = crate::formatos::aspecto(t.formato);
        if !aspecto.contains(vk::ImageAspectFlags::COLOR) {
            return Ok(());
        }
        // SAFETY: instancia y dispositivo físico válidos.
        let props = unsafe { self.gpu.instance.get_physical_device_format_properties(self.gpu.phys, t.formato) };
        let filtro = if props.optimal_tiling_features.contains(vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR) {
            vk::Filter::LINEAR
        } else {
            vk::Filter::NEAREST
        };
        let (image, capas) = (t.image, t.capas);
        let mut tam = [t.ancho as i32, t.alto as i32, t.prof as i32];
        self.una_vez(|d, cb| {
            for nivel in 1..t.niveles {
                let previo = tam;
                tam = [(tam[0] / 2).max(1), (tam[1] / 2).max(1), (tam[2] / 2).max(1)];
                let sr = |n| vk::ImageSubresourceLayers::default().aspect_mask(aspecto).mip_level(n).layer_count(capas);
                let b = [vk::ImageMemoryBarrier::default()
                    .image(image)
                    .old_layout(vk::ImageLayout::GENERAL)
                    .new_layout(vk::ImageLayout::GENERAL)
                    .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
                    .dst_access_mask(vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE)
                    .subresource_range(vk::ImageSubresourceRange::default().aspect_mask(aspecto).base_mip_level(nivel - 1).level_count(1).layer_count(capas))];
                let o = |v: [i32; 3]| [vk::Offset3D::default(), vk::Offset3D { x: v[0], y: v[1], z: v[2] }];
                let r = [vk::ImageBlit::default().src_subresource(sr(nivel - 1)).src_offsets(o(previo)).dst_subresource(sr(nivel)).dst_offsets(o(tam))];
                // SAFETY: órdenes sobre la imagen de esta textura, dentro del command buffer en grabación.
                unsafe {
                    d.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::ALL_COMMANDS, vk::PipelineStageFlags::TRANSFER, vk::DependencyFlags::empty(), &[], &[], &b);
                    d.cmd_blit_image(cb, image, vk::ImageLayout::GENERAL, image, vk::ImageLayout::GENERAL, &r, filtro);
                }
            }
        })
    }

    /// Copia de una región entre una textura y un buffer (subir: buffer → textura). `fila` en texeles (0: justa).
    #[allow(clippy::too_many_arguments)]
    pub fn copiar_region(&self, t: &Textura, b: &Buffer, b_off: u64, fila: u32, nivel: u32, capa: u32, origen: [i32; 3], tam: [u32; 3], subir: bool) -> Res<()> {
        let region = [vk::BufferImageCopy::default()
            .buffer_offset(b_off)
            .buffer_row_length(fila)
            .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(crate::formatos::aspecto(t.formato)).mip_level(nivel).base_array_layer(capa).layer_count(1))
            .image_offset(vk::Offset3D { x: origen[0], y: origen[1], z: origen[2] })
            .image_extent(vk::Extent3D { width: tam[0].max(1), height: tam[1].max(1), depth: tam[2].max(1) })];
        self.una_vez(|d, cb| {
            // SAFETY: objetos válidos durante la grabación.
            unsafe {
                if subir {
                    d.cmd_copy_buffer_to_image(cb, b.buf, t.image, vk::ImageLayout::GENERAL, &region);
                } else {
                    d.cmd_copy_image_to_buffer(cb, t.image, vk::ImageLayout::GENERAL, b.buf, &region);
                }
            }
        })
    }

    /// Sampler de un MTLSamplerDescriptor (ver protocolo::tipo::SAMPLER).
    #[allow(clippy::too_many_arguments)]
    pub fn sampler_desc(&self, min: u32, mag: u32, mip: u32, dir: [u32; 3], normalizadas: bool, aniso: u32, lod: [f32; 2], borde: u32) -> Res<vk::Sampler> {
        let filtro = |f: u32| if f == 1 { vk::Filter::LINEAR } else { vk::Filter::NEAREST };
        let a = |x: u32| crate::formatos::direccion(x);
        let aniso_ok = aniso > 1 && self.gpu.props.limits.max_sampler_anisotropy > 1.0;
        let mut ci = vk::SamplerCreateInfo::default()
            .min_filter(filtro(min))
            .mag_filter(filtro(mag))
            .mipmap_mode(if mip == 2 { vk::SamplerMipmapMode::LINEAR } else { vk::SamplerMipmapMode::NEAREST })
            .address_mode_u(a(dir[0]))
            .address_mode_v(a(dir[1]))
            .address_mode_w(a(dir[2]))
            .anisotropy_enable(aniso_ok)
            .max_anisotropy((aniso as f32).min(self.gpu.props.limits.max_sampler_anisotropy))
            .min_lod(lod[0])
            .max_lod(if mip == 0 { 0.25 } else { lod[1] })
            .unnormalized_coordinates(!normalizadas)
            .border_color(match borde {
                1 => vk::BorderColor::FLOAT_OPAQUE_BLACK,
                2 => vk::BorderColor::FLOAT_OPAQUE_WHITE,
                _ => vk::BorderColor::FLOAT_TRANSPARENT_BLACK,
            });
        if !normalizadas {
            // coordenadas sin normalizar: Vulkan pide un solo nivel y sujetar al borde
            ci = ci.min_lod(0.0).max_lod(0.0).mipmap_mode(vk::SamplerMipmapMode::NEAREST).anisotropy_enable(false).address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE).address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE);
        }
        // SAFETY: dispositivo válido.
        unsafe { self.gpu.device.create_sampler(&ci, None) }.map_err(err("vkCreateSampler"))
    }

    /// Copia entre una textura y un buffer (subir: buffer → textura).
    pub fn copiar(&self, t: &Textura, b: &Buffer, subir: bool) -> Res<()> {
        let region = [vk::BufferImageCopy::default()
            .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(t.capas))
            .image_extent(vk::Extent3D { width: t.ancho, height: t.alto, depth: t.prof })];
        self.una_vez(|d, cb| {
            // SAFETY: objetos válidos durante la grabación.
            unsafe {
                if subir {
                    d.cmd_copy_buffer_to_image(cb, b.buf, t.image, vk::ImageLayout::GENERAL, &region);
                } else {
                    d.cmd_copy_image_to_buffer(cb, t.image, vk::ImageLayout::GENERAL, b.buf, &region);
                }
            }
        })
    }

    /// Sampler: lineal y con las coordenadas sujetas al borde (el estado de los samplers constantes de Metal aún no se
    /// interpreta).
    pub fn sampler(&self, lineal: bool) -> Res<vk::Sampler> {
        let f = if lineal { vk::Filter::LINEAR } else { vk::Filter::NEAREST };
        let ci = vk::SamplerCreateInfo::default()
            .mag_filter(f)
            .min_filter(f)
            .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE)
            .max_lod(vk::LOD_CLAMP_NONE);
        // SAFETY: dispositivo válido.
        unsafe { self.gpu.device.create_sampler(&ci, None) }.map_err(err("vkCreateSampler"))
    }

    pub fn pipeline_computo(&self, t: &Traduccion, grupo: [u32; 3]) -> Res<PipelineComputo> {
        let d = &self.gpu.device;
        let enlaces: Vec<(u32, vk::DescriptorType, u32)> = t.enlaces.iter().map(|e| (e.binding, tipo_descriptor(&e.recurso), crate::air::spirv::cuenta_de(t, e))).collect();
        let binds: Vec<vk::DescriptorSetLayoutBinding> =
            enlaces.iter().map(|&(b, ty, n)| vk::DescriptorSetLayoutBinding::default().binding(b).descriptor_type(ty).descriptor_count(n).stage_flags(vk::ShaderStageFlags::COMPUTE)).collect();
        // SAFETY: objetos de este dispositivo; el SPIR-V viene del traductor (validado con spirv-val en las pruebas).
        unsafe {
            let set_layout = d.create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&binds), None).map_err(err("dsl"))?;
            let sls = [set_layout];
            // rejilla (16 bytes) y, en la variante con desplazamientos de buffer, sus 28 ranuras
            let tam_pc = if t.desplazamientos.is_empty() { 16 } else { 128 };
            let pc = [vk::PushConstantRange::default().stage_flags(vk::ShaderStageFlags::COMPUTE).offset(0).size(tam_pc)];
            let layout = d.create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&sls).push_constant_ranges(&pc), None).map_err(err("pl"))?;
            let sm = d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&t.spirv), None).map_err(err("vkCreateShaderModule"))?;
            let mapas: Vec<vk::SpecializationMapEntry> = (0..3).map(|k| vk::SpecializationMapEntry::default().constant_id(k).offset(k * 4).size(4)).collect();
            let datos: Vec<u8> = grupo.iter().flat_map(|x| x.to_le_bytes()).collect();
            let spec = vk::SpecializationInfo::default().map_entries(&mapas).data(&datos);
            let mut stage = vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::COMPUTE).module(sm).name(c"main").specialization_info(&spec);
            // SIMD-groups de Metal: 32 hilos
            let mut req = vk::PipelineShaderStageRequiredSubgroupSizeCreateInfo::default().required_subgroup_size(32);
            if t.subgrupos && self.gpu.subgrupo_fijo {
                stage = stage.push_next(&mut req);
            }
            let ci = [vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout)];
            let r = d.create_compute_pipelines(vk::PipelineCache::null(), &ci, None);
            d.destroy_shader_module(sm, None);
            let pipeline = r.map_err(|(_, e)| format!("vkCreateComputePipelines: {e:?}"))?[0];
            Ok(PipelineComputo { pipeline, layout, set_layout, enlaces })
        }
    }

    /// Despacha `grid` hilos (como dispatchThreads de Metal; los grupos de los bordes se recortan en el shader).
    /// `deltas`: los desplazamientos de buffer de la variante con desplazamientos (vacío en la normal).
    pub fn despachar(&self, p: &PipelineComputo, recursos: &HashMap<u32, Enlazado>, grid: [u32; 3], grupo: [u32; 3], deltas: &[u32]) -> Res<()> {
        let d = &self.gpu.device;
        // SAFETY: objetos de este dispositivo; los recursos viven durante la llamada (se espera al final).
        unsafe {
            let mut tam: HashMap<vk::DescriptorType, u32> = HashMap::new();
            for &(_, t, n) in &p.enlaces {
                *tam.entry(t).or_default() += n;
            }
            let sizes: Vec<vk::DescriptorPoolSize> = tam.iter().map(|(&t, &n)| vk::DescriptorPoolSize::default().ty(t).descriptor_count(n)).collect();
            let pool = d.create_descriptor_pool(&vk::DescriptorPoolCreateInfo::default().max_sets(1).pool_sizes(if sizes.is_empty() { &[vk::DescriptorPoolSize { ty: vk::DescriptorType::SAMPLER, descriptor_count: 1 }] } else { &sizes }), None).map_err(err("pool"))?;
            let sls = [p.set_layout];
            let set = d.allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(pool).set_layouts(&sls)).map_err(err("set"))?[0];
            let mut binfos = Vec::new();
            let mut iinfos = Vec::new();
            for &(b, ty, n) in &p.enlaces {
                for i in 0..n {
                    match recursos.get(&crate::motor::clave(b, i)) {
                        Some(Enlazado::Buffer(buf)) => binfos.push((b, i, ty, vk::DescriptorBufferInfo::default().buffer(buf.buf).range(vk::WHOLE_SIZE))),
                        Some(Enlazado::BufferDesde(buf, off)) => binfos.push((b, i, ty, vk::DescriptorBufferInfo::default().buffer(buf.buf).offset(*off).range(vk::WHOLE_SIZE))),
                        Some(Enlazado::Textura(t)) => iinfos.push((b, i, ty, vk::DescriptorImageInfo::default().image_view(if ty == vk::DescriptorType::STORAGE_IMAGE { t.vista } else { t.vista_muestreo }).image_layout(vk::ImageLayout::GENERAL))),
                        Some(Enlazado::Sampler(s)) => iinfos.push((b, i, ty, vk::DescriptorImageInfo::default().sampler(*s))),
                        Some(Enlazado::Destino(_)) => {
                            d.destroy_descriptor_pool(pool, None);
                            return Err(format!("binding {b}: color de destino en un kernel"));
                        }
                        None => return Err(format!("falta el recurso del binding {b}")),
                    }
                }
            }
            let mut writes = Vec::new();
            for (b, i, ty, info) in &binfos {
                writes.push(vk::WriteDescriptorSet::default().dst_set(set).dst_binding(*b).dst_array_element(*i).descriptor_type(*ty).buffer_info(std::slice::from_ref(info)));
            }
            for (b, i, ty, info) in &iinfos {
                writes.push(vk::WriteDescriptorSet::default().dst_set(set).dst_binding(*b).dst_array_element(*i).descriptor_type(*ty).image_info(std::slice::from_ref(info)));
            }
            d.update_descriptor_sets(&writes, &[]);
            let grupos = [grid[0].div_ceil(grupo[0]), grid[1].div_ceil(grupo[1]), grid[2].div_ceil(grupo[2])];
            let pc: Vec<u8> = grid.iter().chain(&[0u32]).chain(deltas).flat_map(|x| x.to_le_bytes()).collect();
            let r = self.una_vez(|d, cb| {
                d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::COMPUTE, p.pipeline);
                d.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::COMPUTE, p.layout, 0, &[set], &[]);
                d.cmd_push_constants(cb, p.layout, vk::ShaderStageFlags::COMPUTE, 0, &pc);
                d.cmd_dispatch(cb, grupos[0], grupos[1], grupos[2]);
                let mb = [vk::MemoryBarrier::default().src_access_mask(vk::AccessFlags::SHADER_WRITE).dst_access_mask(vk::AccessFlags::HOST_READ | vk::AccessFlags::TRANSFER_READ)];
                d.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::COMPUTE_SHADER, vk::PipelineStageFlags::HOST | vk::PipelineStageFlags::TRANSFER, vk::DependencyFlags::empty(), &mb, &[], &[]);
            });
            d.destroy_descriptor_pool(pool, None);
            r
        }
    }
}

impl Drop for Motor {
    fn drop(&mut self) {
        // SAFETY: se espera a que la GPU termine antes de destruir.
        unsafe {
            let _ = self.gpu.device.device_wait_idle();
            let vacias: Vec<Textura> = self.vacias.iter_mut().filter_map(|v| v.take()).collect();
            for t in vacias {
                t.destruir(self);
            }
            for (_, s) in self.constantes.get_mut().unwrap().drain() {
                self.gpu.device.destroy_sampler(s, None);
            }
            self.gpu.device.destroy_command_pool(self.pool, None);
        }
    }
}

impl Buffer {
    pub fn bytes(&self) -> &mut [u8] {
        // SAFETY: proyección de len bytes que vive lo que el Buffer.
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

#[allow(dead_code)]
impl Textura {
    pub fn destruir(self, m: &Motor) {
        // SAFETY: nadie usa ya la textura.
        unsafe {
            if self.vista_muestreo != self.vista {
                m.gpu.device.destroy_image_view(self.vista_muestreo, None);
            }
            m.gpu.device.destroy_image_view(self.vista, None);
            if self.dueno {
                m.gpu.device.destroy_image(self.image, None);
                m.gpu.device.free_memory(self.mem, None);
            }
        }
    }
}

#[allow(dead_code)]
impl Buffer {
    pub fn destruir(self, m: &Motor) {
        // SAFETY: nadie usa ya el buffer.
        unsafe {
            m.gpu.device.destroy_buffer(self.buf, None);
            m.gpu.device.free_memory(self.mem, None);
        }
    }
}
