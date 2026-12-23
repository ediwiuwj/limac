//! Parche en memoria del Bash 3.2.57 de Apple (`/bin/bash`, rebanada x86_64) para el fallo de traps cruzados.
//!
//! `run_pending_traps` (trap.c de Apple, bash-3.2) ejecuta el cuerpo de un trap con `parse_and_execute` y solo
//! después borra `pending_traps[sig]`. Si el cuerpo manda otra señal a la shell (`trap '... kill -USR2 $$' USR1`), la
//! nueva pasada por los traps pendientes ve el de USR1 todavía marcado y lo vuelve a correr, sin fin, hasta agotar la
//! pila (código 139). Ver `docs/diagnostico-trap-cruzado.md`.
//!
//! El parche reordena el bloque que copia el cuerpo del trap (`savestring`) para borrar `pending_traps[sig]` antes de
//! `parse_and_execute`, como si la línea 331 de trap.c estuviera antes de la 326. No cambia de tamaño ni de destino
//! ninguna llamada: solo usa `%r12` (que el bucle recarga al final de cada vuelta) para guardar el cuerpo, `xchg` en
//! lugar de `mov`, y `push 5; pop %rdx` en lugar de `mov $5, %edx`. El borrado original, después de la llamada, se
//! queda y ya no hace nada.
//!
//! Solo se aplica si los bytes coinciden exactamente, contexto incluido; con cualquier otra compilación de bash no se
//! toca nada. `TAHOE_SIN_PARCHE_BASH=1` lo desactiva.

/// Desplazamiento del bloque dentro de `__TEXT` (vmaddr 0x10003e810 con `__TEXT` en 0x100000000).
pub const DESPLAZAMIENTO: usize = 0x3e810;

/// `call save_token_state; mov %rax, %r14`, justo antes del bloque.
const ANTES: [u8; 8] = [0xe8, 0x45, 0x70, 0x00, 0x00, 0x49, 0x89, 0xc6];

/// `call parse_and_execute; mov %r14, %rdi`, justo después del bloque.
const DESPUES: [u8; 8] = [0xe8, 0x26, 0x20, 0xfd, 0xff, 0x4c, 0x89, 0xf7];

/// El bloque original: `savestring(trap_list[sig])` y los argumentos `"trap"` y `SEVAL_NONINT|SEVAL_NOHIST`.
pub const ORIGINAL: [u8; 54] = [
    0x4b, 0x8b, 0x7c, 0xfc, 0x10, // mov 0x10(%r12,%r15,8), %rdi      trap_list[sig]
    0xe8, 0xf0, 0xf4, 0x02, 0x00, // call strlen
    0x48, 0x8d, 0x78, 0x01, // lea 1(%rax), %rdi
    0xe8, 0x20, 0x57, 0x00, 0x00, // call xmalloc
    0x49, 0x89, 0xc5, // mov %rax, %r13
    0x4b, 0x8b, 0x74, 0xfc, 0x10, // mov 0x10(%r12,%r15,8), %rsi
    0x48, 0x89, 0xc7, // mov %rax, %rdi
    0xe8, 0xbf, 0xf4, 0x02, 0x00, // call strcpy
    0x4c, 0x89, 0xef, // mov %r13, %rdi
    0x4c, 0x8d, 0x6d, 0xd4, // lea -0x2c(%rbp), %r13
    0x48, 0x8d, 0x35, 0x80, 0x2b, 0x03, 0x00, // lea "trap"(%rip), %rsi
    0xba, 0x05, 0x00, 0x00, 0x00, // mov $5, %edx
];

/// El mismo bloque con `pending_traps[sig] = 0` antes de la llamada. Mismos destinos de `call` y de `lea`.
pub const PARCHEADO: [u8; 54] = [
    0x4f, 0x8b, 0x64, 0xfc, 0x10, // mov 0x10(%r12,%r15,8), %r12      trap_list[sig]
    0x4c, 0x89, 0xe7, // mov %r12, %rdi
    0xe8, 0xed, 0xf4, 0x02, 0x00, // call strlen
    0x48, 0x8d, 0x78, 0x01, // lea 1(%rax), %rdi
    0xe8, 0x1d, 0x57, 0x00, 0x00, // call xmalloc
    0x4c, 0x89, 0xe6, // mov %r12, %rsi
    0x48, 0x97, // xchg %rax, %rdi
    0xe8, 0xc2, 0xf4, 0x02, 0x00, // call strcpy (devuelve el destino)
    0x48, 0x97, // xchg %rax, %rdi
    0x42, 0x83, 0x64, 0xbb, 0x08, 0x00, // andl $0, 0x8(%rbx,%r15,4)   pending_traps[sig] = 0
    0x4c, 0x8d, 0x6d, 0xd4, // lea -0x2c(%rbp), %r13
    0x48, 0x8d, 0x35, 0x7e, 0x2b, 0x03, 0x00, // lea "trap"(%rip), %rsi
    0x6a, 0x05, // push $5
    0x5a, // pop %rdx
];

/// Aplica el parche a `texto` (el segmento `__TEXT` mapeado desde el desplazamiento 0 del Mach-O) si encuentra el
/// bloque exacto con su contexto. Devuelve si lo aplicó.
pub fn parchear_trap(texto: &mut [u8]) -> bool {
    let ini = DESPLAZAMIENTO - ANTES.len();
    let fin = DESPLAZAMIENTO + ORIGINAL.len() + DESPUES.len();
    if texto.len() < fin {
        return false;
    }
    let bloque = DESPLAZAMIENTO..DESPLAZAMIENTO + ORIGINAL.len();
    if texto[ini..DESPLAZAMIENTO] != ANTES || texto[bloque.clone()] != ORIGINAL || texto[bloque.end..fin] != DESPUES {
        return false;
    }
    texto[bloque].copy_from_slice(&PARCHEADO);
    true
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn texto_con_bloque() -> Vec<u8> {
        let mut t = vec![0xccu8; DESPLAZAMIENTO + 0x100];
        t[DESPLAZAMIENTO - 8..DESPLAZAMIENTO].copy_from_slice(&ANTES);
        t[DESPLAZAMIENTO..DESPLAZAMIENTO + 54].copy_from_slice(&ORIGINAL);
        t[DESPLAZAMIENTO + 54..DESPLAZAMIENTO + 62].copy_from_slice(&DESPUES);
        t
    }

    /// Destinos de las `call rel32` y del `lea rip` de un bloque que empieza en `base`.
    fn destinos(b: &[u8], base: i64) -> Vec<i64> {
        let mut v = Vec::new();
        let mut i = 0;
        while i < b.len() {
            if b[i] == 0xe8 {
                let rel = i32::from_le_bytes(b[i + 1..i + 5].try_into().unwrap());
                v.push(base + i as i64 + 5 + i64::from(rel));
                i += 5;
            } else if b[i..].starts_with(&[0x48, 0x8d, 0x35]) {
                let rel = i32::from_le_bytes(b[i + 3..i + 7].try_into().unwrap());
                v.push(base + i as i64 + 7 + i64::from(rel));
                i += 7;
            } else {
                i += 1;
            }
        }
        v
    }

    #[test]
    fn aplica_solo_con_los_bytes_exactos() {
        let mut t = texto_con_bloque();
        assert!(parchear_trap(&mut t));
        assert_eq!(t[DESPLAZAMIENTO..DESPLAZAMIENTO + 54], PARCHEADO);
        assert_eq!(t[DESPLAZAMIENTO - 8..DESPLAZAMIENTO], ANTES);
        assert_eq!(t[DESPLAZAMIENTO + 54..DESPLAZAMIENTO + 62], DESPUES);
        // Ya parcheado: no vuelve a coincidir.
        assert!(!parchear_trap(&mut t));
    }

    #[test]
    fn no_toca_otro_binario() {
        let mut t = texto_con_bloque();
        t[DESPLAZAMIENTO + 20] ^= 1;
        let copia = t.clone();
        assert!(!parchear_trap(&mut t));
        assert_eq!(t, copia);
        let mut corto = vec![0u8; DESPLAZAMIENTO];
        assert!(!parchear_trap(&mut corto));
    }

    #[test]
    fn mismos_destinos_que_el_original() {
        let base = 0x1_0003_e810;
        // strlen, xmalloc, strcpy y la cadena "trap".
        let esperado = vec![0x1_0006_dd0a, 0x1_0004_3f43, 0x1_0006_dcf2, 0x1_0007_13c1];
        assert_eq!(destinos(&ORIGINAL, base), esperado);
        assert_eq!(destinos(&PARCHEADO, base), esperado);
    }
}
