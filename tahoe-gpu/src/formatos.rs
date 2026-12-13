//! Correspondencias de Metal a Vulkan: formatos de píxel y de vértice, mezcla, topologías y samplers (con los valores
//! numéricos de los enums de Metal).

use ash::vk;

/// MTLPixelFormat → (formato de Vulkan, bytes por píxel). None: sin soporte.
pub fn pixel(f: u32) -> Option<(vk::Format, u32)> {
    use vk::Format as F;
    Some(match f {
        1 => (F::R8_UNORM, 1), // A8Unorm (el alfa en el canal rojo: el shader lo lee como .r)
        10 => (F::R8_UNORM, 1),
        11 => (F::R8_SRGB, 1),
        12 => (F::R8_SNORM, 1),
        13 => (F::R8_UINT, 1),
        14 => (F::R8_SINT, 1),
        20 => (F::R16_UNORM, 2),
        22 => (F::R16_SNORM, 2),
        23 => (F::R16_UINT, 2),
        24 => (F::R16_SINT, 2),
        25 => (F::R16_SFLOAT, 2),
        30 => (F::R8G8_UNORM, 2),
        31 => (F::R8G8_SRGB, 2),
        32 => (F::R8G8_SNORM, 2),
        33 => (F::R8G8_UINT, 2),
        34 => (F::R8G8_SINT, 2),
        40 => (F::B5G6R5_UNORM_PACK16, 2),
        53 => (F::R32_UINT, 4),
        54 => (F::R32_SINT, 4),
        55 => (F::R32_SFLOAT, 4),
        60 => (F::R16G16_UNORM, 4),
        62 => (F::R16G16_SNORM, 4),
        63 => (F::R16G16_UINT, 4),
        64 => (F::R16G16_SINT, 4),
        65 => (F::R16G16_SFLOAT, 4),
        70 => (F::R8G8B8A8_UNORM, 4),
        71 => (F::R8G8B8A8_SRGB, 4),
        72 => (F::R8G8B8A8_SNORM, 4),
        73 => (F::R8G8B8A8_UINT, 4),
        74 => (F::R8G8B8A8_SINT, 4),
        80 => (F::B8G8R8A8_UNORM, 4),
        81 => (F::B8G8R8A8_SRGB, 4),
        90 => (F::A2B10G10R10_UNORM_PACK32, 4),
        91 => (F::A2B10G10R10_UINT_PACK32, 4),
        92 => (F::B10G11R11_UFLOAT_PACK32, 4),
        93 => (F::E5B9G9R9_UFLOAT_PACK32, 4),
        94 => (F::A2R10G10B10_UNORM_PACK32, 4),
        103 => (F::R32G32_UINT, 8),
        104 => (F::R32G32_SINT, 8),
        105 => (F::R32G32_SFLOAT, 8),
        110 => (F::R16G16B16A16_UNORM, 8),
        112 => (F::R16G16B16A16_SNORM, 8),
        113 => (F::R16G16B16A16_UINT, 8),
        114 => (F::R16G16B16A16_SINT, 8),
        115 => (F::R16G16B16A16_SFLOAT, 8),
        123 => (F::R32G32B32A32_UINT, 16),
        124 => (F::R32G32B32A32_SINT, 16),
        125 => (F::R32G32B32A32_SFLOAT, 16),
        250 => (F::D16_UNORM, 2),
        252 => (F::D32_SFLOAT, 4),
        253 => (F::S8_UINT, 1),
        255 => (F::D24_UNORM_S8_UINT, 4),
        260 => (F::D32_SFLOAT_S8_UINT, 8),
        _ => return None,
    })
}

/// MTLVertexFormat → formato de Vulkan.
pub fn vertice(f: u32) -> Option<vk::Format> {
    use vk::Format as F;
    Some(match f {
        1 => F::R8G8_UINT,
        2 => F::R8G8B8_UINT,
        3 => F::R8G8B8A8_UINT,
        4 => F::R8G8_SINT,
        5 => F::R8G8B8_SINT,
        6 => F::R8G8B8A8_SINT,
        7 => F::R8G8_UNORM,
        8 => F::R8G8B8_UNORM,
        9 => F::R8G8B8A8_UNORM,
        10 => F::R8G8_SNORM,
        11 => F::R8G8B8_SNORM,
        12 => F::R8G8B8A8_SNORM,
        13 => F::R16G16_UINT,
        14 => F::R16G16B16_UINT,
        15 => F::R16G16B16A16_UINT,
        16 => F::R16G16_SINT,
        17 => F::R16G16B16_SINT,
        18 => F::R16G16B16A16_SINT,
        19 => F::R16G16_UNORM,
        20 => F::R16G16B16_UNORM,
        21 => F::R16G16B16A16_UNORM,
        22 => F::R16G16_SNORM,
        23 => F::R16G16B16_SNORM,
        24 => F::R16G16B16A16_SNORM,
        25 => F::R16G16_SFLOAT,
        26 => F::R16G16B16_SFLOAT,
        27 => F::R16G16B16A16_SFLOAT,
        28 => F::R32_SFLOAT,
        29 => F::R32G32_SFLOAT,
        30 => F::R32G32B32_SFLOAT,
        31 => F::R32G32B32A32_SFLOAT,
        32 => F::R32_SINT,
        33 => F::R32G32_SINT,
        34 => F::R32G32B32_SINT,
        35 => F::R32G32B32A32_SINT,
        36 => F::R32_UINT,
        37 => F::R32G32_UINT,
        38 => F::R32G32B32_UINT,
        39 => F::R32G32B32A32_UINT,
        40 => F::A2B10G10R10_SNORM_PACK32,
        41 => F::A2B10G10R10_UNORM_PACK32,
        42 => F::B8G8R8A8_UNORM,
        45 => F::R8_UINT,
        46 => F::R8_SINT,
        47 => F::R8_UNORM,
        48 => F::R8_SNORM,
        49 => F::R16_UINT,
        50 => F::R16_SINT,
        51 => F::R16_UNORM,
        52 => F::R16_SNORM,
        53 => F::R16_SFLOAT,
        54 => F::B10G11R11_UFLOAT_PACK32,
        55 => F::E5B9G9R9_UFLOAT_PACK32,
        _ => return None,
    })
}

/// MTLBlendFactor
pub fn factor(f: u32) -> vk::BlendFactor {
    use vk::BlendFactor as B;
    match f {
        0 => B::ZERO,
        1 => B::ONE,
        2 => B::SRC_COLOR,
        3 => B::ONE_MINUS_SRC_COLOR,
        4 => B::SRC_ALPHA,
        5 => B::ONE_MINUS_SRC_ALPHA,
        6 => B::DST_COLOR,
        7 => B::ONE_MINUS_DST_COLOR,
        8 => B::DST_ALPHA,
        9 => B::ONE_MINUS_DST_ALPHA,
        10 => B::SRC_ALPHA_SATURATE,
        11 => B::CONSTANT_COLOR,
        12 => B::ONE_MINUS_CONSTANT_COLOR,
        13 => B::CONSTANT_ALPHA,
        14 => B::ONE_MINUS_CONSTANT_ALPHA,
        15 => B::SRC1_COLOR,
        16 => B::ONE_MINUS_SRC1_COLOR,
        17 => B::SRC1_ALPHA,
        18 => B::ONE_MINUS_SRC1_ALPHA,
        _ => B::ONE,
    }
}

/// MTLBlendOperation
pub fn operacion(o: u32) -> vk::BlendOp {
    match o {
        1 => vk::BlendOp::SUBTRACT,
        2 => vk::BlendOp::REVERSE_SUBTRACT,
        3 => vk::BlendOp::MIN,
        4 => vk::BlendOp::MAX,
        _ => vk::BlendOp::ADD,
    }
}

/// MTLColorWriteMask (rojo 8, verde 4, azul 2, alfa 1)
pub fn mascara(m: u32) -> vk::ColorComponentFlags {
    let mut r = vk::ColorComponentFlags::empty();
    if m & 8 != 0 {
        r |= vk::ColorComponentFlags::R;
    }
    if m & 4 != 0 {
        r |= vk::ColorComponentFlags::G;
    }
    if m & 2 != 0 {
        r |= vk::ColorComponentFlags::B;
    }
    if m & 1 != 0 {
        r |= vk::ColorComponentFlags::A;
    }
    r
}

/// MTLPrimitiveType → topología de Vulkan (punto 0, línea 1, tira de líneas 2, triángulo 3, tira de triángulos 4).
pub fn topologia(p: u32) -> vk::PrimitiveTopology {
    match p {
        0 => vk::PrimitiveTopology::POINT_LIST,
        1 => vk::PrimitiveTopology::LINE_LIST,
        2 => vk::PrimitiveTopology::LINE_STRIP,
        4 => vk::PrimitiveTopology::TRIANGLE_STRIP,
        _ => vk::PrimitiveTopology::TRIANGLE_LIST,
    }
}

/// MTLSamplerAddressMode
pub fn direccion(a: u32) -> vk::SamplerAddressMode {
    match a {
        1 => vk::SamplerAddressMode::MIRROR_CLAMP_TO_EDGE,
        2 => vk::SamplerAddressMode::REPEAT,
        3 => vk::SamplerAddressMode::MIRRORED_REPEAT,
        4 | 5 => vk::SamplerAddressMode::CLAMP_TO_BORDER,
        _ => vk::SamplerAddressMode::CLAMP_TO_EDGE,
    }
}

/// MTLTextureType → forma del motor
pub fn forma(t: u32) -> Option<crate::motor::Forma> {
    use crate::motor::Forma;
    Some(match t {
        0 => Forma::D1,
        1 => Forma::D1Array,
        2 | 4 => Forma::D2,
        3 | 8 => Forma::D2Array,
        5 => Forma::Cubo,
        6 => Forma::CuboArray,
        7 => Forma::D3,
        _ => return None,
    })
}

/// Bytes por texel de un formato de Vulkan (los que salen de `pixel`).
pub fn bytes_de(f: vk::Format) -> Option<u32> {
    (1..=600).find_map(|m| pixel(m).filter(|(g, _)| *g == f).map(|(_, b)| b))
}

/// Aspecto de un formato (color, profundidad o estarcido).
pub fn aspecto(f: vk::Format) -> vk::ImageAspectFlags {
    match f {
        vk::Format::D16_UNORM | vk::Format::D32_SFLOAT => vk::ImageAspectFlags::DEPTH,
        vk::Format::S8_UINT => vk::ImageAspectFlags::STENCIL,
        vk::Format::D24_UNORM_S8_UINT | vk::Format::D32_SFLOAT_S8_UINT => vk::ImageAspectFlags::DEPTH | vk::ImageAspectFlags::STENCIL,
        _ => vk::ImageAspectFlags::COLOR,
    }
}

/// Swizzle identidad de Metal (`[Red=2, Green=3, Blue=4, Alpha=5]` en little-endian).
pub const SWIZZLE_IDENTIDAD: u32 = u32::from_le_bytes([2, 3, 4, 5]);

/// `MTLTextureSwizzleChannels` → `vk::ComponentMapping` para la vista de muestreo.
/// Devuelve `None` si coincide con la identidad de Vulkan (no hace falta una segunda `VkImageView`).
/// Para `A8Unorm` (`mtl_fmt == 1`), Metal almacena el único canal como alfa `(0, 0, 0, a)`, pero en
/// Vulkan vive en `R8_UNORM` (canal `R`), así que `Alpha (5)` se mapea a `R` y `R/G/B` a `ZERO`.
pub fn swizzle_componentes(swizzle: u32, mtl_fmt: u32) -> Option<vk::ComponentMapping> {
    let [r, g, b, a] = swizzle.to_le_bytes();
    let es_alfa = mtl_fmt == 1;
    if !es_alfa && swizzle == SWIZZLE_IDENTIDAD {
        return None;
    }
    let comp = |c: u8| {
        if es_alfa {
            match c {
                0 => vk::ComponentSwizzle::ZERO,
                1 => vk::ComponentSwizzle::ONE,
                5 => vk::ComponentSwizzle::R,
                _ => vk::ComponentSwizzle::ZERO,
            }
        } else {
            match c {
                0 => vk::ComponentSwizzle::ZERO,
                1 => vk::ComponentSwizzle::ONE,
                2 => vk::ComponentSwizzle::R,
                3 => vk::ComponentSwizzle::G,
                4 => vk::ComponentSwizzle::B,
                5 => vk::ComponentSwizzle::A,
                _ => vk::ComponentSwizzle::IDENTITY,
            }
        }
    };
    Some(vk::ComponentMapping { r: comp(r), g: comp(g), b: comp(b), a: comp(a) })
}

/// Estado de un sampler constante del shader (`constexpr sampler` de MSL), ya en términos de Vulkan.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SamplerConstante {
    /// s, t, r
    pub direccion: [vk::SamplerAddressMode; 3],
    pub mag: vk::Filter,
    pub min: vk::Filter,
    /// None: sin mipmaps (solo el nivel 0)
    pub mip: Option<vk::SamplerMipmapMode>,
    pub normalizadas: bool,
    /// None: sin comparación de profundidad
    pub comparar: Option<vk::CompareOp>,
    pub anisotropia: u32,
    /// LOD mínimo y máximo
    pub lod: [f32; 2],
    pub sesgo: f32,
    pub borde: vk::BorderColor,
    /// 0 media ponderada, 1 mínimo, 2 máximo (VK_EXT_sampler_filter_minmax)
    pub reduccion: u32,
}

/// Decodifica las palabras de un `constexpr sampler` de AIR: un `i64` (AIR 2.5/2.6) o `[2 x i64]` (AIR 2.7 y
/// posteriores; en la forma de una palabra, `estado[1]` es 0). Disposición de los bits de la palabra 0:
///
/// | bits | campo |
/// |---|---|
/// | 0-2, 3-5, 6-8 | dirección s / t / r (0 sujetar a cero o al borde, 1 al borde, 2 repetir, 3 repetir en espejo) |
/// | 9-10, 11-12, 13-14 | filtro mag / min (0 nearest, 1 linear, 2 bicúbico) y mip (0 ninguno, 1 nearest, 2 linear) |
/// | 15 | coordenadas (0 normalizadas, 1 en píxeles) |
/// | 16-19 | comparación (1 less ... 7 always, 8 never; 0 ninguna) |
/// | 20-23 | anisotropía máxima − 1 |
/// | 24-39, 40-55 | LOD mínimo / máximo (half) |
/// | 56-57, 58-59 | color de borde (0 negro transparente, 1 negro, 2 blanco) / reducción |
/// | 63 | se ignora (lo pone la forma de una palabra) |
///
/// La palabra 1 lleva el sesgo de LOD (half) en los bits 0-15. Un código desconocido no falla: se usa lo más
/// parecido (bicúbico → lineal; dirección desconocida → sujetar al borde), para que el dibujo siga y lo diga el
/// registro (`desconocidos`).
pub fn sampler_constante(estado: [u64; 2]) -> (SamplerConstante, Vec<&'static str>) {
    use crate::air::interp::f16_a_f32;
    let [w, w1] = estado;
    let campo = |desde: u32, mascara: u64| ((w >> desde) & mascara) as u32;
    let mut desconocidos = Vec::new();
    let borde = match campo(56, 0x3) {
        1 => vk::BorderColor::FLOAT_OPAQUE_BLACK,
        2 => vk::BorderColor::FLOAT_OPAQUE_WHITE,
        0 => vk::BorderColor::FLOAT_TRANSPARENT_BLACK,
        _ => {
            desconocidos.push("color de borde");
            vk::BorderColor::FLOAT_TRANSPARENT_BLACK
        }
    };
    let mut dir = |desde: u32| match campo(desde, 0x7) {
        // clamp_to_zero es el borde negro transparente; clamp_to_border, el color de borde
        0 => vk::SamplerAddressMode::CLAMP_TO_BORDER,
        1 => vk::SamplerAddressMode::CLAMP_TO_EDGE,
        2 => vk::SamplerAddressMode::REPEAT,
        3 => vk::SamplerAddressMode::MIRRORED_REPEAT,
        4 => vk::SamplerAddressMode::MIRROR_CLAMP_TO_EDGE,
        _ => {
            desconocidos.push("dirección");
            vk::SamplerAddressMode::CLAMP_TO_EDGE
        }
    };
    let direccion = [dir(0), dir(3), dir(6)];
    let mut filtro = |desde: u32| match campo(desde, 0x3) {
        0 => vk::Filter::NEAREST,
        1 => vk::Filter::LINEAR,
        2 => {
            desconocidos.push("filtro bicúbico (se usa lineal)");
            vk::Filter::LINEAR
        }
        _ => {
            desconocidos.push("filtro");
            vk::Filter::LINEAR
        }
    };
    let (mag, min) = (filtro(9), filtro(11));
    let mip = match campo(13, 0x3) {
        0 => None,
        1 => Some(vk::SamplerMipmapMode::NEAREST),
        2 => Some(vk::SamplerMipmapMode::LINEAR),
        _ => {
            desconocidos.push("filtro de mipmaps");
            None
        }
    };
    let comparar = match campo(16, 0xf) {
        1 => Some(vk::CompareOp::LESS),
        2 => Some(vk::CompareOp::LESS_OR_EQUAL),
        3 => Some(vk::CompareOp::GREATER),
        4 => Some(vk::CompareOp::GREATER_OR_EQUAL),
        5 => Some(vk::CompareOp::EQUAL),
        6 => Some(vk::CompareOp::NOT_EQUAL),
        7 => Some(vk::CompareOp::ALWAYS),
        // never es también «sin comparación indicada»: solo cuenta en sample_compare, donde nunca pasa
        0 | 8 => None,
        _ => {
            desconocidos.push("comparación");
            None
        }
    };
    let reduccion = campo(58, 0x3);
    if reduccion == 3 {
        desconocidos.push("reducción");
    }
    if (w >> 60) & 0x7 != 0 || w1 >> 16 != 0 {
        desconocidos.push("bits reservados");
    }
    let lod = [f16_a_f32(campo(24, 0xffff) as u16), f16_a_f32(campo(40, 0xffff) as u16)];
    let s = SamplerConstante {
        direccion,
        mag,
        min,
        mip,
        normalizadas: campo(15, 0x1) == 0,
        comparar,
        anisotropia: campo(20, 0xf) + 1,
        lod,
        sesgo: f16_a_f32((w1 & 0xffff) as u16),
        borde,
        reduccion: reduccion.min(2),
    };
    (s, desconocidos)
}

#[cfg(test)]
mod pruebas_sampler {
    use super::*;

    const LOD_MAX_HALF: u64 = 0x7bff; // 65504.0, el lod_max_clamp por omisión de MSL

    #[test]
    fn por_omision_de_msl() {
        // constexpr sampler s; → nearest, clamp_to_edge, normalizadas, sin mipmaps, lod [0, 65504]
        let w = 0b001_001_001 | (8 << 16) | (LOD_MAX_HALF << 40);
        let (s, d) = sampler_constante([w, 0]);
        assert!(d.is_empty(), "{d:?}");
        assert_eq!(s.direccion, [vk::SamplerAddressMode::CLAMP_TO_EDGE; 3]);
        assert_eq!((s.mag, s.min, s.mip), (vk::Filter::NEAREST, vk::Filter::NEAREST, None));
        assert!(s.normalizadas);
        assert_eq!(s.comparar, None);
        assert_eq!(s.anisotropia, 1);
        assert_eq!(s.lod, [0.0, 65504.0]);
    }

    #[test]
    fn lineal_repetir_y_mipmaps() {
        let w = (2 | (3 << 3) | (1 << 6)) | (1 << 9) | (1 << 11) | (2 << 13) | (3 << 20) | (LOD_MAX_HALF << 40);
        let (s, d) = sampler_constante([w, 0x3c00]); // sesgo 1.0
        assert!(d.is_empty());
        assert_eq!(s.direccion, [vk::SamplerAddressMode::REPEAT, vk::SamplerAddressMode::MIRRORED_REPEAT, vk::SamplerAddressMode::CLAMP_TO_EDGE]);
        assert_eq!((s.mag, s.min, s.mip), (vk::Filter::LINEAR, vk::Filter::LINEAR, Some(vk::SamplerMipmapMode::LINEAR)));
        assert_eq!(s.anisotropia, 4);
        assert_eq!(s.sesgo, 1.0);
    }

    #[test]
    fn pixeles_comparacion_y_borde() {
        // coord::pixel, compare_func::less_equal, border_color::opaque_white con clamp_to_border, forma de una palabra
        let w = (1 << 15) | (2 << 16) | (2 << 56) | (1 << 63);
        let (s, d) = sampler_constante([w, 0]);
        assert!(d.is_empty(), "{d:?}");
        assert!(!s.normalizadas);
        assert_eq!(s.comparar, Some(vk::CompareOp::LESS_OR_EQUAL));
        assert_eq!(s.borde, vk::BorderColor::FLOAT_OPAQUE_WHITE);
        assert_eq!(s.direccion[0], vk::SamplerAddressMode::CLAMP_TO_BORDER);
    }

    #[test]
    fn desconocidos_no_fallan() {
        let (s, d) = sampler_constante([(7 << 0) | (2 << 9) | (1 << 61), 1 << 20]);
        assert_eq!(s.direccion[0], vk::SamplerAddressMode::CLAMP_TO_EDGE);
        assert_eq!(s.mag, vk::Filter::LINEAR);
        assert_eq!(d.len(), 3);
    }

    #[test]
    fn swizzle_identidad_y_la8() {
        assert!(swizzle_componentes(SWIZZLE_IDENTIDAD, 80).is_none());
        // RG8Unorm con swizzle (R, R, R, G) — luminancia + alfa (p. ej. máscara del ícono de App Store)
        let la = u32::from_le_bytes([2, 2, 2, 3]);
        let m = swizzle_componentes(la, 30).unwrap();
        assert_eq!((m.r, m.g, m.b, m.a), (vk::ComponentSwizzle::R, vk::ComponentSwizzle::R, vk::ComponentSwizzle::R, vk::ComponentSwizzle::G));
        // A8Unorm por omisión → (0, 0, 0, R)
        let a8 = swizzle_componentes(SWIZZLE_IDENTIDAD, 1).unwrap();
        assert_eq!((a8.r, a8.g, a8.b, a8.a), (vk::ComponentSwizzle::ZERO, vk::ComponentSwizzle::ZERO, vk::ComponentSwizzle::ZERO, vk::ComponentSwizzle::R));
        // A8Unorm con swizzle (A, A, A, 1) → (R, R, R, 1)
        let a8_rep = swizzle_componentes(u32::from_le_bytes([5, 5, 5, 1]), 1).unwrap();
        assert_eq!((a8_rep.r, a8_rep.g, a8_rep.b, a8_rep.a), (vk::ComponentSwizzle::R, vk::ComponentSwizzle::R, vk::ComponentSwizzle::R, vk::ComponentSwizzle::ONE));
    }
}
