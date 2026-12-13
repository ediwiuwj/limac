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

/// Nodo de un grafo `MTLFunctionStitchingGraph` ya en orden topológico.
pub struct NodoStitched {
    /// `0` = `FunctionNode`, `1` = `EarlyReturnNode`.
    pub tipo: u32,
    pub nombre: String,
    /// Cada argumento: `(clase, a, b, c)` (0=InputNode, 1=Node, 2=BufferAddr, 3=Texture, 4=Sampler, 5=ThreadPosInGrid).
    pub args: Vec<(u32, u32, u32, u32)>,
}

/// Grafo `MTLFunctionStitchingGraph` / `MTLFunctionStitchingGraphSPI` para sintetizar una función o kernel AIR.
pub struct GrafoStitched {
    pub nombre: String,
    pub es_kernel: bool,
    pub nodos: Vec<NodoStitched>,
}

fn asegurar_tipo(m: &mut Module, t: Type) -> ir::TypeId {
    m.types.iter().position(|x| *x == t).unwrap_or_else(|| {
        m.types.push(t);
        m.types.len() - 1
    })
}

/// Comparación estructural de tipos AIR (ignora nombres de structs al comparar campos SROA).
fn tipo_equiv_stitched(m: &Module, a: ir::TypeId, b: ir::TypeId) -> bool {
    if a == b {
        return true;
    }
    match (&m.types[a], &m.types[b]) {
        (Type::Struct { elems: ea, .. }, Type::Struct { elems: eb, .. }) => {
            ea.len() == eb.len() && ea.iter().zip(eb.iter()).all(|(&x, &y)| tipo_equiv_stitched(m, x, y))
        }
        (ta, tb) => ta == tb,
    }
}

/// Avanza el cursor `pi` sobre `params` según si `v_ty` coincide con `params[pi]` o es un `Struct` aplanado (SROA).
fn avanzar_params_stitched(m: &Module, v_ty: ir::TypeId, params: &[ir::TypeId], pi: &mut usize) {
    if *pi < params.len() && tipo_equiv_stitched(m, v_ty, params[*pi]) {
        *pi += 1;
        return;
    }
    if let Type::Struct { elems, .. } = &m.types[v_ty] {
        if !elems.is_empty() {
            for &ety in elems {
                avanzar_params_stitched(m, ety, params, pi);
            }
            return;
        }
    }
    *pi += 1;
}

/// Emite `ExtractVal` recursivamente cuando un argumento `Struct` de un nodo stitched se pasa aplanado en `params`.
#[allow(clippy::too_many_arguments)]
fn aplanar_valor_stitched(
    m: &Module,
    values: &mut Vec<ir::Value>,
    blocks: &mut [ir::BasicBlock],
    cur_bb: usize,
    v: ir::ValueId,
    params: &[ir::TypeId],
    pi: &mut usize,
    out: &mut Vec<ir::ValueId>,
) {
    let v_ty = values[v].ty;
    if *pi < params.len() && tipo_equiv_stitched(m, v_ty, params[*pi]) {
        out.push(v);
        *pi += 1;
        return;
    }
    if let Type::Struct { elems, .. } = m.types[v_ty].clone() {
        if !elems.is_empty() {
            for (fi, ety) in elems.into_iter().enumerate() {
                let ev = values.len();
                let pos = blocks[cur_bb].insts.len();
                values.push(ir::Value { ty: ety, kind: ValueKind::Inst(cur_bb, pos) });
                blocks[cur_bb].insts.push(ir::Instr {
                    inst: ir::Inst::ExtractVal { v, idx: vec![fi as u32] },
                    ty: ety,
                    val: Some(ev),
                });
                aplanar_valor_stitched(m, values, blocks, cur_bb, ev, params, pi, out);
            }
            return;
        }
    }
    out.push(v);
    *pi += 1;
}

/// Construye un `ir::Module` que define la función o kernel `grafo.nombre` enlazando los módulos de `fuentes`
/// y emitiendo las llamadas y `EarlyReturnNode`s en orden topológico.
pub fn construir_stitched(grafo: &GrafoStitched, fuentes: &std::collections::HashMap<String, Module>) -> Result<Module, String> {
    if grafo.nodos.is_empty() {
        return Err(format!("grafo stitched «{}» sin nodos", grafo.nombre));
    }
    let mut usados: Vec<&str> = Vec::new();
    for n in &grafo.nodos {
        if n.tipo == 0 && !usados.contains(&n.nombre.as_str()) {
            usados.push(&n.nombre);
        }
    }
    if usados.is_empty() {
        return Err(format!("grafo stitched «{}» sin llamadas", grafo.nombre));
    }
    let primero = fuentes.get(usados[0]).ok_or_else(|| format!("función stitchable «{}» no encontrada", usados[0]))?;
    let mut m = primero.clone();
    let vacio = std::collections::HashMap::new();
    for &u in &usados[1..] {
        let otro = fuentes.get(u).ok_or_else(|| format!("función stitchable «{u}» no encontrada"))?;
        let _ = m.enlazar(otro, &vacio);
    }
    // Resolver cada FunctionNode: Some((fn_idx, val_id, fn_ty_id, ret_ty, params))
    let mut callees: Vec<Option<(usize, ir::ValueId, ir::TypeId, ir::TypeId, Vec<ir::TypeId>)>> = Vec::with_capacity(grafo.nodos.len());
    for n in &grafo.nodos {
        if n.tipo != 0 {
            callees.push(None);
            continue;
        }
        let fn_idx = m.functions.iter().position(|f| !f.is_proto && f.name == n.nombre)
            .ok_or_else(|| format!("función «{}» sin definición en módulo stitched", n.nombre))?;
        let fn_ty = m.functions[fn_idx].ty;
        let (ret_ty, params) = match &m.types[fn_ty] {
            Type::Function { ret, params, .. } => (*ret, params.clone()),
            _ => return Err(format!("tipo no-función para «{}»", n.nombre)),
        };
        let val_id = m.values.iter().position(|v| matches!(v.kind, ValueKind::Function(i) if i == fn_idx))
            .ok_or_else(|| format!("sin ValueId para función «{}»", n.nombre))?;
        callees.push(Some((fn_idx, val_id, fn_ty, ret_ty, params)));
    }

    let void_ty = asegurar_tipo(&mut m, Type::Void);
    let i1_ty = asegurar_tipo(&mut m, Type::Int(1));
    let i8_ty = asegurar_tipo(&mut m, Type::Int(8));
    let i32_ty = asegurar_tipo(&mut m, Type::Int(32));
    let i64_ty = asegurar_tipo(&mut m, Type::Int(64));
    let ptr1_ty = asegurar_tipo(&mut m, Type::Ptr(1));

    // Recolectar argumentos de la función/kernel sintetizada
    // Clave de argumento: (clase, clave_id) -> índice en arg_tys
    let mut arg_tys: Vec<ir::TypeId> = Vec::new();
    let mut arg_meta: Vec<(u32, u32)> = Vec::new(); // (clase, bind_index)
    let mut arg_map: std::collections::HashMap<(u32, u32), usize> = std::collections::HashMap::new();

    if !grafo.es_kernel {
        let mut max_arg: Option<usize> = None;
        for n in &grafo.nodos {
            for &(clase, a, _, _) in &n.args {
                if clase == 0 {
                    max_arg = Some(max_arg.map_or(a as usize, |x| x.max(a as usize)));
                }
            }
        }
        let n_args = max_arg.map_or(0, |a| a + 1);
        arg_tys.resize(n_args, void_ty);
        for (ni, n) in grafo.nodos.iter().enumerate() {
            let Some((_, _, _, _, ref params)) = callees[ni] else { continue };
            let mut pi = 0usize;
            for &(clase, a, _, _) in &n.args {
                match clase {
                    0 => {
                        if let Some(&pt) = params.get(pi) {
                            arg_tys[a as usize] = pt;
                        }
                        arg_map.insert((0, a), a as usize);
                        pi += 1;
                    }
                    1 => {
                        if let Some(Some((_, _, _, c_ret_ty, _))) = callees.get(a as usize) {
                            avanzar_params_stitched(&m, *c_ret_ty, params, &mut pi);
                        } else {
                            pi += 1;
                        }
                    }
                    _ => {
                        pi += 1;
                    }
                }
            }
        }
    } else {
        for (ni, n) in grafo.nodos.iter().enumerate() {
            let Some((_, _, _, _, ref params)) = callees[ni] else { continue };
            let mut pi = 0usize;
            for &(clase, a, _b, _c) in &n.args {
                let pt = params.get(pi).copied().unwrap_or(ptr1_ty);
                match clase {
                    1 => {
                        if let Some(Some((_, _, _, c_ret_ty, _))) = callees.get(a as usize) {
                            avanzar_params_stitched(&m, *c_ret_ty, params, &mut pi);
                        } else {
                            pi += 1;
                        }
                    }
                    2 => {
                        arg_map.entry((2, a)).or_insert_with(|| {
                            let idx = arg_tys.len();
                            arg_tys.push(ptr1_ty);
                            arg_meta.push((2, a));
                            idx
                        });
                        pi += 1;
                    }
                    3 | 4 => {
                        arg_map.entry((clase, a)).or_insert_with(|| {
                            let idx = arg_tys.len();
                            arg_tys.push(pt);
                            arg_meta.push((clase, a));
                            idx
                        });
                        pi += 1;
                    }
                    5 => {
                        arg_map.entry((5, pt as u32)).or_insert_with(|| {
                            let idx = arg_tys.len();
                            arg_tys.push(pt);
                            arg_meta.push((5, 0));
                            idx
                        });
                        pi += 1;
                    }
                    _ => {
                        pi += 1;
                    }
                }
            }
        }
    }

    let ret_ty = if grafo.es_kernel {
        void_ty
    } else {
        callees.iter().rev().find_map(|c| c.as_ref().map(|x| x.3)).unwrap_or(void_ty)
    };
    let wrapper_ty = asegurar_tipo(&mut m, Type::Function { vararg: false, ret: ret_ty, params: arg_tys.clone() });

    let mut values = m.values.clone();
    let mut args = Vec::with_capacity(arg_tys.len());
    for (i, &ty) in arg_tys.iter().enumerate() {
        let vid = values.len();
        values.push(ir::Value { ty, kind: ValueKind::Arg(i) });
        args.push(vid);
    }

    let mut blocks: Vec<ir::BasicBlock> = vec![ir::BasicBlock::default()];
    let mut cur_bb: usize = 0;
    let mut node_vals: Vec<ir::ValueId> = Vec::with_capacity(grafo.nodos.len());

    for (ni, n) in grafo.nodos.iter().enumerate() {
        if n.tipo == 1 {
            // EarlyReturnNode
            let cond_v = match n.args.first() {
                Some(&(1, cidx, _, _)) => *node_vals.get(cidx as usize).ok_or_else(|| format!("cond nodo {cidx} fuera de rango"))?,
                _ => return Err("EarlyReturnNode sin condición".into()),
            };
            let cond_ty = values[cond_v].ty;
            let cond_i1 = if m.types[cond_ty] == Type::Int(1) {
                cond_v
            } else {
                let vid = values.len();
                let pos = blocks[cur_bb].insts.len();
                values.push(ir::Value { ty: i1_ty, kind: ValueKind::Inst(cur_bb, pos) });
                blocks[cur_bb].insts.push(ir::Instr {
                    inst: ir::Inst::Cast { op: ir::CastOp::Trunc, v: cond_v },
                    ty: i1_ty,
                    val: Some(vid),
                });
                vid
            };
            let ret_bb = blocks.len();
            blocks.push(ir::BasicBlock {
                insts: vec![ir::Instr { inst: ir::Inst::Ret(None), ty: void_ty, val: None }],
            });
            let cont_bb = blocks.len();
            blocks.push(ir::BasicBlock::default());
            blocks[cur_bb].insts.push(ir::Instr {
                inst: ir::Inst::CondBr { c: cond_i1, t: ret_bb, f: cont_bb },
                ty: void_ty,
                val: None,
            });
            cur_bb = cont_bb;
            node_vals.push(usize::MAX);
            continue;
        }
        let (_fn_idx, val_id, fn_ty, c_ret_ty, ref params) = callees[ni].as_ref().unwrap();
        let mut call_args = Vec::with_capacity(params.len());
        let mut pi = 0usize;
        for &(clase, a, b, c) in &n.args {
            if clase == 1 {
                let v = *node_vals.get(a as usize).ok_or_else(|| format!("nodo {a} fuera de rango"))?;
                aplanar_valor_stitched(&m, &mut values, &mut blocks, cur_bb, v, params, &mut pi, &mut call_args);
                continue;
            }
            let pt = params.get(pi).copied().unwrap_or(ptr1_ty);
            let v = match clase {
                0 => {
                    let ai = *arg_map.get(&(0, a)).ok_or_else(|| format!("arg {a} fuera de rango"))?;
                    args[ai]
                }
                2 => {
                    let ai = *arg_map.get(&(2, a)).ok_or_else(|| format!("buffer {a} fuera de rango"))?;
                    let base = args[ai];
                    let ptr_v = if b == 0 {
                        base
                    } else {
                        let off_v = values.len();
                        values.push(ir::Value { ty: i64_ty, kind: ValueKind::Const(Const::Int(b as i128)) });
                        let gv = values.len();
                        let pos = blocks[cur_bb].insts.len();
                        values.push(ir::Value { ty: ptr1_ty, kind: ValueKind::Inst(cur_bb, pos) });
                        blocks[cur_bb].insts.push(ir::Instr {
                            inst: ir::Inst::Gep { src_ty: i8_ty, ptr: base, idx: vec![off_v], inbounds: true },
                            ty: ptr1_ty,
                            val: Some(gv),
                        });
                        gv
                    };
                    if c != 0 {
                        let lv = values.len();
                        let pos = blocks[cur_bb].insts.len();
                        values.push(ir::Value { ty: pt, kind: ValueKind::Inst(cur_bb, pos) });
                        blocks[cur_bb].insts.push(ir::Instr {
                            inst: ir::Inst::Load { ptr: ptr_v, align: 4 },
                            ty: pt,
                            val: Some(lv),
                        });
                        lv
                    } else {
                        ptr_v
                    }
                }
                3 | 4 => {
                    let ai = *arg_map.get(&(clase, a)).ok_or_else(|| format!("recurso ({clase},{a}) fuera de rango"))?;
                    args[ai]
                }
                5 => {
                    let ai = *arg_map.get(&(5, pt as u32)).ok_or_else(|| "thread_position_in_grid fuera de rango".to_string())?;
                    args[ai]
                }
                _ => return Err(format!("clase de argumento stitched desconocida: {clase}")),
            };
            call_args.push(v);
            pi += 1;
        }
        if call_args.len() != params.len() {
            let ptys: Vec<String> = params.iter().map(|&t| tipo(&m, t)).collect();
            return Err(format!(
                "stitched «{}» nodo «{}»: {} args ({:?}) != {} params ({:?})",
                grafo.nombre, n.nombre, call_args.len(), n.args, params.len(), ptys
            ));
        }
        let inst = ir::Inst::Call { fnty: *fn_ty, callee: *val_id, args: call_args };
        if m.types[*c_ret_ty] == Type::Void {
            blocks[cur_bb].insts.push(ir::Instr { inst, ty: *c_ret_ty, val: None });
            node_vals.push(usize::MAX);
        } else {
            let vid = values.len();
            let pos = blocks[cur_bb].insts.len();
            values.push(ir::Value { ty: *c_ret_ty, kind: ValueKind::Inst(cur_bb, pos) });
            blocks[cur_bb].insts.push(ir::Instr { inst, ty: *c_ret_ty, val: Some(vid) });
            node_vals.push(vid);
        }
    }
    let ret_val = if grafo.es_kernel || m.types[ret_ty] == Type::Void {
        None
    } else {
        node_vals.iter().rev().copied().find(|&v| v != usize::MAX)
    };
    blocks[cur_bb].insts.push(ir::Instr { inst: ir::Inst::Ret(ret_val), ty: void_ty, val: None });

    let new_fn_idx = m.functions.len();
    m.functions.push(ir::Function {
        name: grafo.nombre.clone(),
        ty: wrapper_ty,
        is_proto: false,
        values,
        args,
        blocks,
    });

    if grafo.es_kernel {
        // Registrar !air.kernel con el ValueId de la nueva función y sus descriptores de argumento
        let fn_val_id = m.agregar_valor_modulo(ir::Value { ty: wrapper_ty, kind: ValueKind::Function(new_fn_idx) });
        let mut add_md = |md: Md| -> usize {
            let id = m.md.len();
            m.md.push(md);
            id
        };
        let mut md_int = |m: &mut Module, v: i64| -> usize {
            let vid = m.agregar_valor_modulo(ir::Value { ty: i32_ty, kind: ValueKind::Const(Const::Int(v as i128)) });
            let id = m.md.len();
            m.md.push(Md::Value(i32_ty, vid));
            id
        };
        let mut md_str = |m: &mut Module, s: &str| -> usize {
            let id = m.md.len();
            m.md.push(Md::Str(s.to_string()));
            id
        };
        let _ = add_md;
        let mut arg_nodes = Vec::with_capacity(arg_meta.len());
        for (idx, &(clase, bind)) in arg_meta.iter().enumerate() {
            let m_idx = md_int(&mut m, idx as i64);
            let ops = match clase {
                2 => {
                    let m_c = md_str(&mut m, "air.buffer");
                    let m_loc = md_str(&mut m, "air.location_index");
                    let m_b = md_int(&mut m, bind as i64);
                    let m_1 = md_int(&mut m, 1);
                    let m_rw = md_str(&mut m, "air.read_write");
                    vec![Some(m_idx), Some(m_c), Some(m_loc), Some(m_b), Some(m_1), Some(m_rw)]
                }
                3 => {
                    let m_c = md_str(&mut m, "air.texture");
                    let m_loc = md_str(&mut m, "air.location_index");
                    let m_b = md_int(&mut m, bind as i64);
                    let m_1 = md_int(&mut m, 1);
                    let m_rw = md_str(&mut m, "air.read_write");
                    vec![Some(m_idx), Some(m_c), Some(m_loc), Some(m_b), Some(m_1), Some(m_rw)]
                }
                4 => {
                    let m_c = md_str(&mut m, "air.sampler");
                    let m_loc = md_str(&mut m, "air.location_index");
                    let m_b = md_int(&mut m, bind as i64);
                    let m_1 = md_int(&mut m, 1);
                    vec![Some(m_idx), Some(m_c), Some(m_loc), Some(m_b), Some(m_1)]
                }
                5 => {
                    let m_c = md_str(&mut m, "air.thread_position_in_grid");
                    vec![Some(m_idx), Some(m_c)]
                }
                _ => continue,
            };
            let nid = m.md.len();
            m.md.push(Md::Node(ops));
            arg_nodes.push(Some(nid));
        }
        let m_fn = m.md.len();
        m.md.push(Md::Value(wrapper_ty, fn_val_id));
        let m_empty = m.md.len();
        m.md.push(Md::Node(Vec::new()));
        let m_args = m.md.len();
        m.md.push(Md::Node(arg_nodes));
        let m_entry = m.md.len();
        m.md.push(Md::Node(vec![Some(m_fn), Some(m_empty), Some(m_args)]));
        m.named_md.entry("air.kernel".to_string()).or_default().push(m_entry);
    }
    Ok(m)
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
