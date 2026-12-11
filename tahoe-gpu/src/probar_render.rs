//! `tahoe-gpu probar-render <metallib de QuartzCore>`: prueba del render del motor con shaders de macOS. std_vert0_lpf
//! (posición = matriz × posición, atributos 0, 1 y 3) y attachment_clear_frag_lpf (escribe 0): se limpia un BGRA8 de
//! 64×64 a rojo y se dibuja el triángulo (-1,-1) (1,-1) (-1,1), que en Metal (Y hacia arriba) cubre la mitad de abajo a
//! la izquierda. Comprueba pipeline, atributos, buffers por etapa y la orientación.

use std::collections::HashMap;

use ash::vk;

use crate::air::{self, spirv};
use crate::metallib;
use crate::motor::{Enlazado, Motor};
use crate::render::{Atributo, Carga, ColorPase, DescRender, Dibujo, EnlaceVertices, Mezcla};
use crate::vk::Res;

fn traducir(b: &metallib::Biblioteca, nombre: &str, op: &spirv::Opciones) -> Res<spirv::Traduccion> {
    let f = b.funciones.iter().find(|f| f.nombre == nombre).ok_or_else(|| format!("no está {nombre}"))?;
    let m = air::ir::leer(b.bitcode(f)?)?;
    let e = air::entradas(&m).into_iter().next().ok_or("sin entrada")?;
    spirv::traducir(&m, &e, op)
}

/// `probar-render vert.bc frag.bc` (pruebas/vert.ll y pruebas/frag.ll): el vertex lee las posiciones de un storage
/// buffer y el fragment devuelve el color de destino con rojo y azul cambiados (`[[color(0)]]` como argumento). Sobre
/// rojo, un dibujo deja azul la mitad de abajo a la izquierda; dos dibujos seguidos la dejan roja otra vez (el segundo
/// tiene que ver lo que escribió el primero). Con TAHOE_GPU_DESPLAZAR=n el buffer de posiciones va n bytes dentro.
/// Con más archivos, son las funciones que el pipeline enlaza al fragment (`linkedFunctions`; pruebas/frag_externa.ll
/// llama a una función externa y pruebas/cambiar_rb.ll la da, con otro nombre).
fn probar_destino(rv: &str, rf: &str, enlazadas: &[String]) -> Res<()> {
    let modulo = |ruta: &str| -> Res<air::ir::Module> { air::ir::leer(&std::fs::read(ruta).map_err(|e| format!("{ruta}: {e}"))?) };
    let mut otras = Vec::new();
    for ruta in enlazadas {
        let m = modulo(ruta)?;
        let nombre = m.functions.iter().find(|f| !f.is_proto).map(|f| f.name.clone()).ok_or_else(|| format!("{ruta}: sin funciones"))?;
        otras.push((nombre, m));
    }
    let leer = |ruta: &str, op: &spirv::Opciones| -> Res<spirv::Traduccion> {
        let mut m = modulo(ruta)?;
        air::enlazar_externas(&mut m, &otras)?;
        let e = air::entradas(&m).into_iter().next().ok_or("sin entrada")?;
        spirv::traducir(&m, &e, op)
    };
    let desplazar: u64 = std::env::var("TAHOE_GPU_DESPLAZAR").ok().and_then(|x| x.parse().ok()).unwrap_or(0);
    let v = leer(rv, &spirv::Opciones { set: 0, desplazamientos: desplazar > 0, ..Default::default() })?;
    let f = leer(rf, &spirv::Opciones { set: 1, ..Default::default() })?;
    println!("vertex: enlaces {:?}, desplazamientos {:?}; fragment: enlaces {:?}", v.enlaces, v.desplazamientos, f.enlaces);
    let m = Motor::new()?;
    let alin = m.alineacion_buffer();
    let fmt = vk::Format::B8G8R8A8_UNORM;
    let p = m.pipeline_render(&DescRender {
        vertex: &v,
        fragment: Some(&f),
        atributos: Vec::new(),
        enlaces_vertices: Vec::new(),
        colores: vec![(fmt, Mezcla::default())],
        topologia: vk::PrimitiveTopology::TRIANGLE_LIST,
        formato_prof: vk::Format::UNDEFINED,
        prof: Default::default(),
        cull: vk::CullModeFlags::NONE,
        horario: true,
        relleno: 0,
        sesgo: false,
        muestras: 1,
    })?;
    let pos = m.buffer(4096)?;
    let vs: [[f32; 4]; 3] = [[-1.0, -1.0, 0.0, 1.0], [1.0, -1.0, 0.0, 1.0], [-1.0, 1.0, 0.0, 1.0]];
    let o = desplazar as usize;
    for (i, x) in vs.iter().flatten().enumerate() {
        pos.bytes()[o + i * 4..o + i * 4 + 4].copy_from_slice(&x.to_le_bytes());
    }
    let mut bien = true;
    for veces in [1usize, 2] {
        let tx = m.textura(64, 64, fmt)?;
        let colores = [ColorPase { textura: &tx, nivel: 0, capa: 0, carga: Carga::Limpiar([1.0, 0.0, 0.0, 1.0]), guardar: true, resolver: None }];
        let dibujo = || {
            let mut rv: HashMap<u32, Enlazado> = HashMap::new();
            rv.insert(0, Enlazado::BufferDesde(&pos, desplazar - desplazar % alin));
            let mut rf: HashMap<u32, Enlazado> = HashMap::new();
            for e in &f.enlaces {
                if let spirv::Recurso::Destino { color } = e.recurso {
                    rf.insert(e.binding, Enlazado::Destino(color));
                }
            }
            Dibujo {
                pipeline: &p,
                recursos: [rv, rf],
                vertices: Vec::new(),
                indices: None,
                primero: 0,
                cuenta: 3,
                instancias: 1,
                primera_instancia: 0,
                base_vertice: 0,
                viewport: [0.0, 0.0, 64.0, 64.0, 0.0, 1.0],
                deltas: [v.desplazamientos.iter().map(|_| (desplazar % alin) as u32).collect(), Vec::new()],
                tijera: None,
                referencia: [0, 0],
                color_mezcla: [0.0; 4],
                sesgo: [0.0; 3],
            }
        };
        let dibujos: Vec<Dibujo> = (0..veces).map(|_| dibujo()).collect();
        m.pase_render(&colores, None, &dibujos)?;
        let down = m.buffer(64 * 64 * 4)?;
        m.copiar(&tx, &down, false)?;
        let px = |x: usize, y: usize| -> [u8; 4] { down.bytes()[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4].try_into().unwrap() };
        let (abajo_izq, arriba_der) = (px(8, 56), px(56, 8));
        // BGRA: rojo [0, 0, 255, 255], azul [255, 0, 0, 255]
        let esperado: [u8; 4] = if veces == 1 { [255, 0, 0, 255] } else { [0, 0, 255, 255] };
        let ok = abajo_izq == esperado && arriba_der == [0, 0, 255, 255];
        println!("{veces} dibujo(s): abajo a la izquierda {abajo_izq:?} (esperado {esperado:?}), arriba a la derecha {arriba_der:?}: {}", if ok { "CORRECTO" } else { "MAL" });
        bien &= ok;
    }
    p.destruir(&m);
    if bien {
        Ok(())
    } else {
        Err("el render con el color de destino no da lo esperado".into())
    }
}

pub fn probar_render(a: Vec<String>) -> Res<()> {
    if a.len() >= 2 && a[0].ends_with(".bc") {
        return probar_destino(&a[0], &a[1], &a[2..]);
    }
    let ruta = a.first().ok_or("uso: tahoe-gpu probar-render <default.metallib de QuartzCore> | <vert.bc> <frag.bc>")?;
    let d = std::fs::read(ruta).map_err(|e| format!("{ruta}: {e}"))?;
    let b = metallib::Biblioteca::leer(&d)?;
    let v = traducir(&b, "std_vert0_lpf", &spirv::Opciones { set: 0, ..Default::default() })?;
    let varyings: HashMap<String, u32> = v.varyings.iter().cloned().collect();
    let f = traducir(&b, "attachment_clear_frag_lpf", &spirv::Opciones { set: 1, varyings, ..Default::default() })?;
    println!("vertex: atributos {:?}, enlaces {:?}; fragment: colores {:?}", v.atributos, v.enlaces.iter().map(|e| e.binding).collect::<Vec<_>>(), f.colores);
    let m = Motor::new()?;
    let fmt = vk::Format::B8G8R8A8_UNORM;
    let atributos: Vec<Atributo> = v
        .atributos
        .iter()
        .map(|&(attr, _, ref t)| Atributo {
            location: attr,
            buffer: 0,
            formato: if t.contains("2 x") { vk::Format::R32G32_SFLOAT } else { vk::Format::R32G32B32A32_SFLOAT },
            offset: if attr == 3 { 16 } else { 0 },
        })
        .collect();
    let p = m.pipeline_render(&DescRender {
        vertex: &v,
        fragment: Some(&f),
        atributos,
        enlaces_vertices: vec![EnlaceVertices { buffer: 0, paso: 32, por_instancia: false }],
        colores: f.colores.iter().map(|_| (fmt, Mezcla::default())).collect(),
        topologia: vk::PrimitiveTopology::TRIANGLE_LIST,
        formato_prof: vk::Format::UNDEFINED,
        prof: Default::default(),
        cull: vk::CullModeFlags::NONE,
        horario: true,
        relleno: 0,
        sesgo: false,
        muestras: 1,
    })?;
    // vértices: posición (float4) y color (float4)
    let vb = m.buffer(4096)?;
    let vs: [[f32; 8]; 3] = [[-1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0], [1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0], [-1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0]];
    for (i, x) in vs.iter().flatten().enumerate() {
        vb.bytes()[i * 4..i * 4 + 4].copy_from_slice(&x.to_le_bytes());
    }
    // matriz identidad en el buffer 2 del vertex shader
    let mb = m.buffer(4096)?;
    for i in 0..4 {
        mb.bytes()[(i * 4 + i) * 4..(i * 4 + i) * 4 + 4].copy_from_slice(&1.0f32.to_le_bytes());
    }
    let otro = m.buffer(4096)?;
    let mut rv: HashMap<u32, Enlazado> = HashMap::new();
    for e in &v.enlaces {
        rv.insert(e.binding, Enlazado::Buffer(if e.binding == 2 { &mb } else { &otro }));
    }
    let n_colores = f.colores.len().max(1);
    let texturas: Vec<_> = (0..n_colores).map(|_| m.textura(64, 64, fmt)).collect::<Res<_>>()?;
    let colores: Vec<ColorPase> = texturas.iter().map(|t| ColorPase { textura: t, nivel: 0, capa: 0, carga: Carga::Limpiar([1.0, 0.0, 0.0, 1.0]), guardar: true, resolver: None }).collect();
    let dib = Dibujo {
        pipeline: &p,
        recursos: [rv, HashMap::new()],
        vertices: vec![(0, &vb, 0)],
        indices: None,
        primero: 0,
        cuenta: 3,
        instancias: 1,
        primera_instancia: 0,
        base_vertice: 0,
        viewport: [0.0, 0.0, 64.0, 64.0, 0.0, 1.0],
        deltas: Default::default(),
        tijera: None,
        referencia: [0, 0],
        color_mezcla: [0.0; 4],
        sesgo: [0.0; 3],
    };
    m.pase_render(&colores, None, &[dib])?;
    let down = m.buffer(64 * 64 * 4)?;
    m.copiar(&texturas[0], &down, false)?;
    let px = |x: usize, y: usize| -> [u8; 4] { down.bytes()[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4].try_into().unwrap() };
    let (abajo_izq, arriba_der) = (px(8, 56), px(56, 8));
    println!("píxel abajo a la izquierda (8,56) BGRA = {abajo_izq:?}; arriba a la derecha (56,8) = {arriba_der:?}");
    let bien = abajo_izq == [0, 0, 0, 0] && arriba_der == [0, 0, 255, 255];
    println!("render: {}", if bien { "CORRECTO" } else { "MAL" });
    if bien {
        Ok(())
    } else {
        Err("el render no da lo esperado".into())
    }
}
