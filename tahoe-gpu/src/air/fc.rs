//! Function constants de Metal. En AIR son globales del espacio constant (`@..MTL_FC_INIT_<índice>_<tipo>`) listadas en
//! `!air.function_constants` como `!{ptr @global, !"tipo", !"nombre", i32 índice, i1 obligatoria}`. Además, un
//! constructor global (en `@llvm.global_ctors`) calcula a partir de ellas otras globales (los predicados
//! `__metal_implicit_fc_pred_N` que deciden qué argumentos y salidas existen, y constantes derivadas). Al crear un
//! pipeline se especializa: se escriben los valores dados, se ejecuta el constructor con el intérprete y la memoria
//! resultante hace de constante en la traducción (las ramas que dependen de ella se pliegan).

use std::collections::HashMap;

use super::interp::{self, Memoria, Mem, V};
use super::ir::{Const, Md, Module, Type, ValueKind};

pub type Res<T> = Result<T, String>;

#[derive(Debug, Clone)]
pub struct FuncConst {
    pub global: usize,
    pub tipo: String,
    pub nombre: String,
    pub indice: u32,
}

fn md_global(m: &Module, i: Option<usize>) -> Option<usize> {
    match m.md.get(i?)? {
        Md::Value(_, v) => match &m.values.get(*v)?.kind {
            ValueKind::Global(g) => Some(*g),
            _ => None,
        },
        _ => None,
    }
}

fn md_int(m: &Module, i: Option<usize>) -> Option<i64> {
    match m.md.get(i?)? {
        Md::Value(_, v) => match &m.values.get(*v)?.kind {
            ValueKind::Const(Const::Int(n)) => Some(*n as i64),
            ValueKind::Const(Const::Null) => Some(0),
            _ => None,
        },
        _ => None,
    }
}

/// Las function constants declaradas en el módulo.
pub fn constantes(m: &Module) -> Vec<FuncConst> {
    let Some(nodos) = m.named_md.get("air.function_constants") else { return Vec::new() };
    nodos
        .iter()
        .filter_map(|&n| {
            let o = m.md_node(n)?;
            Some(FuncConst {
                global: md_global(m, o.first().copied().flatten())?,
                tipo: o.get(1).copied().flatten().and_then(|i| m.md_str(i)).unwrap_or("").to_string(),
                nombre: o.get(2).copied().flatten().and_then(|i| m.md_str(i)).unwrap_or("").to_string(),
                indice: md_int(m, o.get(3).copied().flatten())? as u32,
            })
        })
        .collect()
}

/// Resultado de especializar: la memoria de las globales tras el constructor y qué constantes se dieron.
pub struct Especializacion {
    pub memoria: Memoria,
    pub definidas: Vec<usize>,
}

fn bits_tipo_air(ty: &str) -> Option<u32> {
    let base = if let Some(rest) = ty.strip_prefix('v') {
        rest.trim_start_matches(|c: char| c.is_ascii_digit())
    } else {
        ty
    };
    match base {
        "bf16" => Some(interp::BF16),
        "f16" => Some(16),
        "f32" => Some(32),
        "f64" => Some(64),
        s if s.starts_with('i') => s[1..].parse::<u32>().ok(),
        _ => None,
    }
}

fn mask_bits(bits: u32) -> u64 {
    if bits >= 64 { u64::MAX } else { (1u64 << bits) - 1 }
}

fn sext_bits(bits: u32, v: u64) -> i64 {
    if bits == 0 || bits >= 64 {
        return v as i64;
    }
    let s = 64 - bits;
    ((v << s) as i64) >> s
}

/// Evalúa `air.convert.<a_kind>.<a_ty>.<de_kind>.<de_ty>` (escalar o vector) en constructores de function constants.
fn convertir_air_val(a_kind: &str, to_bits: u32, de_kind: &str, v: &V) -> Option<V> {
    match v {
        V::Undef => Some(V::Undef),
        V::Vec(es) => Some(V::Vec(es.iter().map(|e| convertir_air_val(a_kind, to_bits, de_kind, e)).collect::<Option<Vec<_>>>()?)),
        V::Int(from_bits, raw) => {
            let m = *raw & mask_bits(*from_bits);
            match a_kind {
                "f" => {
                    let f = if de_kind == "s" { sext_bits(*from_bits, m) as f64 } else { m as f64 };
                    let r = match to_bits {
                        16 => interp::f16_a_f32(interp::f32_a_f16(f as f32)) as f64,
                        interp::BF16 => interp::bf16_a_f32(interp::f32_a_bf16(f as f32)) as f64,
                        32 => f as f32 as f64,
                        _ => f,
                    };
                    Some(V::Real(to_bits, r))
                }
                "u" | "s" => {
                    let res = if de_kind == "s" { sext_bits(*from_bits, m) as u64 } else { m };
                    Some(V::Int(to_bits, res & mask_bits(to_bits)))
                }
                _ => None,
            }
        }
        V::Real(_, x) => match a_kind {
            "f" => {
                let r = match to_bits {
                    16 => interp::f16_a_f32(interp::f32_a_f16(*x as f32)) as f64,
                    interp::BF16 => interp::bf16_a_f32(interp::f32_a_bf16(*x as f32)) as f64,
                    32 => *x as f32 as f64,
                    _ => *x,
                };
                Some(V::Real(to_bits, r))
            }
            "u" => Some(V::Int(to_bits, (*x as u64) & mask_bits(to_bits))),
            "s" => Some(V::Int(to_bits, (*x as i64 as u64) & mask_bits(to_bits))),
            _ => None,
        },
        _ => None,
    }
}

fn convertir_air(nombre: &str, args: &[V]) -> Option<V> {
    let resto = nombre.strip_prefix("air.convert.")?;
    let p: Vec<&str> = resto.split('.').collect();
    if p.len() < 4 {
        return None;
    }
    let to_bits = bits_tipo_air(p[1])?;
    convertir_air_val(p[0], to_bits, p[2], args.first()?)
}

/// Especializa con `valores` (índice de la function constant → valor). Las que no se den quedan sin definir
/// (air.is_function_constant_defined da falso).
pub fn especializar(m: &Module, valores: &HashMap<u32, V>) -> Res<Especializacion> {
    let mut mem = Memoria::nueva(m);
    let mut definidas = Vec::new();
    for fc in constantes(m) {
        if let Some(v) = valores.get(&fc.indice) {
            let ty = m.globals[fc.global].ty;
            // un bool de Metal es un i8 en memoria
            let v = match (&m.types[ty], v) {
                (Type::Int(8), V::Int(1, x)) => V::Int(8, *x),
                (_, v) => v.clone(),
            };
            mem.guardar(m, &V::Ptr(Mem::Global(fc.global), 0), ty, &v).map_err(|e| format!("constante {}: {e}", fc.nombre))?;
            definidas.push(fc.global);
        }
    }
    // constructores globales: @llvm.global_ctors = [{ i32 prioridad, ptr función, ptr datos }]
    let ctores: Vec<usize> = m
        .globals
        .iter()
        .find(|g| g.name == "llvm.global_ctors")
        .and_then(|g| g.init)
        .and_then(|i| match &m.values.get(i)?.kind {
            ValueKind::Const(Const::Aggregate(es)) => Some(es.clone()),
            _ => None,
        })
        .unwrap_or_default()
        .into_iter()
        .filter_map(|e| match &m.values.get(e)?.kind {
            ValueKind::Const(Const::Aggregate(campos)) => match &m.values.get(*campos.get(1)?)?.kind {
                ValueKind::Function(f) => Some(*f),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let def = definidas.clone();
    let mut externas = move |nombre: &str, args: &[V]| -> Option<Option<V>> {
        match nombre {
            "air.is_function_constant_defined" => match args.first()? {
                V::Ptr(Mem::Global(g), _) => Some(Some(V::Int(1, def.contains(g) as u64))),
                _ => None,
            },
            // un bool de function constant normalizado a 0/1
            n if n.starts_with("air.normalize_function_constant_predicate") => match args.first()? {
                V::Int(w, x) => Some(Some(V::Int(*w, (*x != 0) as u64))),
                V::Undef => Some(Some(V::Int(8, 0))),
                _ => None,
            },
            n if n.starts_with("air.convert.") => convertir_air(n, args).map(Some),
            n if n.starts_with("llvm.lifetime") || n.starts_with("llvm.dbg") => Some(None),
            _ => None,
        }
    };
    for f in ctores {
        let mut pasos = 0;
        interp::ejecutar(m, f, &[], &mut mem, &mut externas, &mut pasos).map_err(|e| format!("constructor {}: {e}", m.functions[f].name))?;
    }
    Ok(Especializacion { memoria: mem, definidas })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn convertir_air_entero_y_real() {
        assert_eq!(convertir_air("air.convert.f.f32.u.i1", &[V::Int(1, 1)]), Some(V::Real(32, 1.0)));
        assert_eq!(convertir_air("air.convert.f.f32.u.i1", &[V::Int(1, 0)]), Some(V::Real(32, 0.0)));
        assert_eq!(convertir_air("air.convert.f.f32.s.i8", &[V::Int(8, 0xff)]), Some(V::Real(32, -1.0)));
        assert_eq!(convertir_air("air.convert.u.i32.f.f32", &[V::Real(32, 7.9)]), Some(V::Int(32, 7)));
        assert_eq!(
            convertir_air("air.convert.f.v2f32.u.v2i8", &[V::Vec(vec![V::Int(8, 2), V::Int(8, 5)])]),
            Some(V::Vec(vec![V::Real(32, 2.0), V::Real(32, 5.0)]))
        );
    }
}
