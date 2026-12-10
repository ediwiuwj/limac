//! AIR (el formato intermedio de los shaders de Metal): un módulo LLVM (ver `ir`) cuyos metadatos con nombre
//! `!air.kernel`, `!air.vertex` y `!air.fragment` dicen qué funciones son puntos de entrada y qué es cada argumento:
//! `!{i32 índice, !"air.buffer", !"air.location_index", i32 0, i32 1, !"air.read", ...}`.

pub mod fc;
pub mod inline;
pub mod interp;
pub mod ir;
pub mod layout;
pub mod sccp;
pub mod spirv;

use ir::{Const, Md, Module, Type, ValueKind};

/// Enlaza las funciones externas de `m` (`extern` de Metal, `<nombre>.MTL_VISIBLE_FN_REF`) con las funciones que el
/// pipeline da para enlazar (`linkedFunctions`: nombre y módulo de cada una). Si una externa no tiene una enlazada con
/// su nombre y el pipeline da una sola, se usa esa (las funciones «stitchable» suelen tener otro nombre).
/// El orden de las funciones visibles (linkedFunctions del pipeline): el número de cada una en una tabla es 1 + su
/// posición aquí. Una que no se pudo enlazar queda sin función (nunca se llama).
pub fn fijar_visibles(m: &mut Module, nombres: &[String]) {
    m.visibles = nombres.iter().map(|n| m.functions.iter().position(|f| !f.is_proto && f.name == *n).unwrap_or(usize::MAX)).collect();
}

pub fn enlazar_externas(m: &mut Module, enlazadas: &[(String, Module)]) -> Result<(), String> {
    let externas = m.externas();
    // con tablas de funciones visibles, el shader llama a las enlazadas sin nombrarlas
    let tablas = m.functions.iter().any(|f| f.name.starts_with("air.get_function_pointer_visible_function_table"));
    if externas.is_empty() && !tablas {
        return Ok(());
    }
    let mut alias = std::collections::HashMap::new();
    if let [(unica, _)] = enlazadas {
        for x in &externas {
            if !enlazadas.iter().any(|(n, _)| n == x) {
                alias.insert(x.clone(), unica.clone());
            }
        }
    }
    let mut faltan = externas.clone();
    for (_, otro) in enlazadas {
        faltan = m.enlazar(otro, &alias);
    }
    // el número de cada una es su posición en la lista (usize::MAX si no está)
    let nombres: Vec<String> = enlazadas.iter().map(|(n, _)| n.clone()).collect();
    fijar_visibles(m, &nombres);
    if faltan.is_empty() {
        Ok(())
    } else {
        let dadas: Vec<&str> = enlazadas.iter().map(|(n, _)| n.as_str()).collect();
        Err(format!("funciones externas sin enlazar: {faltan:?} (el pipeline enlaza {dadas:?})"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Etapa {
    Kernel,
    Vertex,
    Fragment,
}

/// Un elemento de la descripción de un argumento o de una salida: texto o entero.
#[derive(Debug, Clone, PartialEq)]
pub enum Dato {
    Txt(String),
    Int(i64),
    /// La global de un predicado de function constant (`!{ptr @__metal_implicit_fc_pred_N, !"bool", !"nombre"}`).
    Pred(usize),
    /// Otro nodo de metadatos (p. ej. `air.struct_type_info`).
    Nodo(usize),
    Otro,
}

#[derive(Debug, Clone)]
pub struct Descripcion {
    /// Índice del argumento (o de la salida).
    pub indice: i64,
    /// Lo que es: "air.buffer", "air.texture", "air.thread_position_in_grid", "air.position"...
    pub clase: String,
    pub datos: Vec<Dato>,
}

impl Descripcion {
    /// El valor que sigue a la etiqueta `clave` (p. ej. "air.location_index" → índice de binding).
    pub fn tras(&self, clave: &str) -> Option<&Dato> {
        let i = self.datos.iter().position(|d| *d == Dato::Txt(clave.to_string()))?;
        self.datos.get(i + 1)
    }
    pub fn int_tras(&self, clave: &str) -> Option<i64> {
        match self.tras(clave)? {
            Dato::Int(v) => Some(*v),
            _ => None,
        }
    }
    pub fn txt_tras(&self, clave: &str) -> Option<&str> {
        match self.tras(clave)? {
            Dato::Txt(s) => Some(s),
            _ => None,
        }
    }
    /// Los datos sin el predicado de function constant del principio (si lo hay).
    pub fn propios(&self) -> &[Dato] {
        match self.datos.first() {
            Some(Dato::Txt(t)) if t == "air.function_constant" => self.datos.get(2..).unwrap_or(&[]),
            _ => &self.datos,
        }
    }
    pub fn tiene(&self, clave: &str) -> bool {
        self.datos.iter().any(|d| *d == Dato::Txt(clave.to_string()))
    }
}

#[derive(Debug, Clone)]
pub struct Entrada {
    pub etapa: Etapa,
    /// Índice de la función en `Module::functions`.
    pub funcion: usize,
    pub argumentos: Vec<Descripcion>,
    pub salidas: Vec<Descripcion>,
}

fn dato(m: &Module, i: Option<usize>) -> Dato {
    let Some(i) = i else { return Dato::Otro };
    match m.md.get(i) {
        Some(Md::Str(s)) => Dato::Txt(s.clone()),
        Some(Md::Value(_, v)) => match m.values.get(*v).map(|x| &x.kind) {
            Some(ValueKind::Const(Const::Int(n))) => Dato::Int(*n as i64),
            Some(ValueKind::Const(Const::Null)) => Dato::Int(0),
            Some(ValueKind::Global(g)) => Dato::Pred(*g),
            _ => Dato::Otro,
        },
        Some(Md::Node(ops)) => match ops.first().copied().flatten().map(|o| dato(m, Some(o))) {
            Some(Dato::Pred(g)) => Dato::Pred(g),
            _ => Dato::Nodo(i),
        },
        _ => Dato::Otro,
    }
}

fn descripciones(m: &Module, nodo: Option<usize>) -> Vec<Descripcion> {
    let Some(lista) = nodo.and_then(|n| m.md_node(n)) else { return Vec::new() };
    lista
        .iter()
        .filter_map(|&d| {
            let ops = m.md_node(d?)?;
            let datos: Vec<Dato> = ops.iter().map(|&o| dato(m, o)).collect();
            let indice = match datos.first() {
                Some(Dato::Int(v)) => *v,
                _ => -1,
            };
            let (mut clase, mut resto) = match (datos.first(), datos.get(1)) {
                (Some(Dato::Int(_)), Some(Dato::Txt(c))) => (c.clone(), datos[2..].to_vec()),
                (Some(Dato::Txt(c)), _) => (c.clone(), datos[1..].to_vec()),
                _ => (String::new(), datos.clone()),
            };
            // !"air.function_constant", !{predicado}, !"air.<clase real>", ...: la clase es la real y el predicado
            // queda en los datos (como Pred)
            if clase == "air.function_constant" {
                if let Some(Dato::Txt(c)) = resto.get(1).cloned() {
                    clase = c;
                    let pred = resto[0].clone();
                    resto = std::iter::once(Dato::Txt("air.function_constant".into())).chain(std::iter::once(pred)).chain(resto[2..].iter().cloned()).collect();
                }
            }
            Some(Descripcion { indice, clase, datos: resto })
        })
        .collect()
}

/// Los puntos de entrada del módulo, según `!air.kernel`, `!air.vertex` y `!air.fragment`.
pub fn entradas(m: &Module) -> Vec<Entrada> {
    let mut v = Vec::new();
    for (nombre, etapa) in [("air.kernel", Etapa::Kernel), ("air.vertex", Etapa::Vertex), ("air.fragment", Etapa::Fragment)] {
        let Some(nodos) = m.named_md.get(nombre) else { continue };
        for &n in nodos {
            let Some(ops) = m.md_node(n) else { continue };
            let funcion = match ops.first().copied().flatten().and_then(|i| m.md.get(i)) {
                Some(Md::Value(_, val)) => match m.values.get(*val).map(|x| &x.kind) {
                    Some(ValueKind::Function(f)) => *f,
                    _ => continue,
                },
                _ => continue,
            };
            // kernel: !{fn, !{}, !{args}}; vertex/fragment: !{fn, !{salidas}, !{args}}
            let salidas = descripciones(m, ops.get(1).copied().flatten());
            let argumentos = descripciones(m, ops.get(2).copied().flatten());
            v.push(Entrada { etapa, funcion, argumentos, salidas });
        }
    }
    v
}

/// Resumen de una función para `tahoe-gpu air`: bloques, instrucciones y llamadas a air.* y llvm.*.
pub fn resumen(m: &Module, f: usize) -> String {
    let fun = &m.functions[f];
    let n: usize = fun.blocks.iter().map(|b| b.insts.len()).sum();
    let mut llamadas: Vec<String> = Vec::new();
    for b in &fun.blocks {
        for i in &b.insts {
            if let ir::Inst::Call { callee, .. } = &i.inst {
                if let Some(ValueKind::Function(c)) = fun.values.get(*callee).map(|v| &v.kind) {
                    let nom = &m.functions[*c].name;
                    if !llamadas.contains(nom) {
                        llamadas.push(nom.clone());
                    }
                }
            }
        }
    }
    llamadas.sort();
    format!("{} bloques, {} instrucciones; llama a: {}", fun.blocks.len(), n, llamadas.join(" "))
}

/// Nombre legible de un tipo (para mensajes).
pub fn tipo(m: &Module, t: ir::TypeId) -> String {
    match m.types.get(t) {
        Some(Type::Int(w)) => format!("i{w}"),
        Some(Type::Float) => "float".into(),
        Some(Type::Half) => "half".into(),
        Some(Type::Double) => "double".into(),
        Some(Type::Void) => "void".into(),
        Some(Type::Ptr(a)) => format!("ptr({a})"),
        Some(Type::Vector(n, e)) => format!("<{n} x {}>", tipo(m, *e)),
        Some(Type::Array(n, e)) => format!("[{n} x {}]", tipo(m, *e)),
        Some(Type::Struct { elems, .. }) => format!("{{{}}}", elems.iter().map(|&e| tipo(m, e)).collect::<Vec<_>>().join(", ")),
        Some(t) => format!("{t:?}"),
        None => "?".into(),
    }
}

/// Un recurso o dato de un argument buffer, como lo describe `air.struct_type_info` (para MTLArgumentEncoder).
#[derive(Debug, Clone, PartialEq)]
pub struct CampoArgumento {
    /// `[[id(n)]]` del campo.
    pub id: u32,
    pub desplazamiento: u32,
    /// Bytes del campo entero (todos los elementos si es un arreglo).
    pub tamano: u32,
    /// Elementos si es un arreglo (0 si no).
    pub cuenta: u32,
    /// 0 dato (`air.indirect_constant`), 1 textura, 2 sampler, 3 buffer, 4 otro (command buffer indirecto,
    /// pipeline...).
    pub clase: u32,
}

/// La forma del argument buffer que el punto de entrada `e` recibe en el buffer `buffer`: (tamaño, alineación,
/// campos). `air.struct_type_info` es una lista plana de grupos `desplazamiento, tamaño, elementos, tipo, nombre` y
/// pares `clave, valor`; cada recurso lleva `"air.indirect_argument", !{id, clase, "air.location_index", id, ...}`.
pub fn campos_argumentos(m: &Module, e: &Entrada, buffer: u32) -> Option<(u32, u32, Vec<CampoArgumento>)> {
    campos_argumentos_ruta(m, e, buffer, &[])
}

/// Como `campos_argumentos`, de un argument buffer anidado: `ruta` son los ids de los campos de buffer que se siguen
/// desde el argumento (newArgumentEncoderForBufferAtIndex:).
pub fn campos_argumentos_ruta(m: &Module, e: &Entrada, buffer: u32, ruta: &[u32]) -> Option<(u32, u32, Vec<CampoArgumento>)> {
    let d = e.argumentos.iter().find(|d| matches!(d.clase.as_str(), "air.indirect_buffer" | "air.buffer") && d.int_tras("air.location_index") == Some(buffer as i64))?;
    let mut d = Descripcion { indice: d.indice, clase: d.clase.clone(), datos: d.datos.clone() };
    for &id in ruta {
        let (_, _, _, subs) = forma_argumentos(m, &d)?;
        d = subs.into_iter().find(|(i, _)| *i == id)?.1;
    }
    let (tam, alin, campos, _) = forma_argumentos(m, &d)?;
    Some((tam, alin, campos))
}

/// Tamaño, alineación y campos del struct de un argument buffer (de su `air.struct_type_info`), y la descripción de
/// cada campo de buffer (con la suya, si es otro argument buffer).
fn forma_argumentos(m: &Module, d: &Descripcion) -> Option<(u32, u32, Vec<CampoArgumento>, Vec<(u32, Descripcion)>)> {
    let Some(Dato::Nodo(n)) = d.tras("air.struct_type_info") else { return None };
    let tam = d.int_tras("air.arg_type_size").unwrap_or(0) as u32;
    let alin = d.int_tras("air.arg_type_align_size").unwrap_or(8) as u32;
    let ops: Vec<Dato> = m.md_node(*n)?.iter().map(|&o| dato(m, o)).collect();
    let mut campos = Vec::new();
    let mut subs = Vec::new();
    let mut k = 0;
    while k + 4 < ops.len() {
        let (Dato::Int(off), Dato::Int(tm), Dato::Int(cu)) = (&ops[k], &ops[k + 1], &ops[k + 2]) else {
            k += 1;
            continue;
        };
        let (off, tm, cu) = (*off as u32, *tm as u32, *cu as u32);
        k += 5;
        let mut ind = None;
        while k + 1 < ops.len() && matches!(ops[k], Dato::Txt(_)) {
            if let (Dato::Txt(c), Dato::Nodo(x)) = (&ops[k], &ops[k + 1]) {
                if c == "air.indirect_argument" {
                    ind = Some(*x);
                }
            }
            k += 2;
        }
        let Some(x) = ind else { continue };
        let sub: Vec<Dato> = m.md_node(x).unwrap_or(&[]).iter().map(|&o| dato(m, o)).collect();
        let sd = Descripcion { indice: 0, clase: String::new(), datos: sub.clone() };
        let clase = match sub.get(1) {
            Some(Dato::Txt(c)) => match c.as_str() {
                "air.indirect_constant" => 0,
                "air.texture" => 1,
                "air.sampler" => 2,
                "air.buffer" | "air.indirect_buffer" => 3,
                _ => 4,
            },
            _ => 4,
        };
        let id = sd.int_tras("air.location_index").unwrap_or(0) as u32;
        campos.push(CampoArgumento { id, desplazamiento: off, tamano: tm, cuenta: cu, clase });
        if clase == 3 {
            subs.push((id, sd));
        }
    }
    Some((tam, alin, campos, subs))
}
