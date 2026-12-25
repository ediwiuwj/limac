//! Dueños de carpetas de servicios de macOS que el sistema de archivos de Linux no guarda.
//!
//! Los archivos del sistema extraído son del usuario de Linux que corre tahoe-run, y macOS los ve como de `root`
//! (`guest_uid`). Algunos servicios que corren con su propio usuario comprueban, antes de abrir su base de datos, que
//! su carpeta sea suya: analyticsd mira con `stat` que `/private/var/db/analyticsd` tenga su UID y permisos rwx para el
//! dueño, y si no, lo reintenta 10 veces con `sleep(10)` (100 s). Mientras tanto no atiende
//! `com.apple.analyticsd.messagetracer`, así que todo programa que deja constancia de su uso (como `/usr/bin/ruby`)
//! se queda esperando su respuesta. Aquí se da a esas carpetas (y a lo que contienen) el dueño que tienen en macOS.

/// Carpeta (sin `/private` delante), UID y GID que tiene en macOS.
const CONOCIDOS: &[(&[u8], u32, u32)] = &[
    // _analyticsd:_analyticsd (263:263)
    (b"/var/db/analyticsd", 263, 263),
];

/// Dueño en macOS de `ruta` (ruta del invitado, absoluta) si está en una carpeta conocida.
pub fn dueno_conocido(ruta: &[u8]) -> Option<(u32, u32)> {
    let ruta = ruta.split(|&b| b == 0).next().unwrap_or(ruta);
    let r = ruta.strip_prefix(b"/private").filter(|r| r.starts_with(b"/")).unwrap_or(ruta);
    let r = match r.iter().rposition(|&b| b != b'/') {
        Some(i) => &r[..=i],
        None => r,
    };
    CONOCIDOS
        .iter()
        .find_map(|&(c, u, g)| (r.starts_with(c) && (r.len() == c.len() || r[c.len()] == b'/')).then_some((u, g)))
        .or_else(|| dueno_carpeta_usuario(r))
}

/// Alfabeto de 32 letras con que libsystem cifra el nombre de las carpetas de `/var/folders`.
const CIFRA: &[u8; 32] = b"0123456789_bcdfghjklmnpqrstvwxyz";

/// Dueño de `/var/folders/XX/YYYY…` (y de lo que contiene). libsystem (`__user_local_dirname`) nombra la carpeta de
/// cada usuario cifrando de 5 en 5 bits los 16 bytes de su UUID seguidos de su UID en big endian (20 bytes, 32
/// letras): las 2 primeras forman `XX` y las otras 30 `YYYY…`. El UID son los 32 bits más bajos de las 7 últimas
/// letras. `_dirhelper` (confstr `_CS_DARWIN_USER_TEMP_DIR` y `_CS_DARWIN_USER_CACHE_DIR`) se niega a usar la carpeta
/// si no es del usuario que la pide, y aquí todo el sistema de archivos es del usuario de Linux (macOS lo ve de root).
fn dueno_carpeta_usuario(r: &[u8]) -> Option<(u32, u32)> {
    let resto = r.strip_prefix(b"/var/folders/")?;
    let mut partes = resto.splitn(3, |&b| b == b'/');
    let xx = partes.next()?;
    let yy = partes.next()?;
    if xx.len() != 2 || yy.len() != 30 {
        return None;
    }
    let mut v: u64 = 0;
    for &b in &yy[23..] {
        let d = CIFRA.iter().position(|&c| c == b)? as u64;
        v = (v << 5) | d;
    }
    if !xx.iter().chain(yy.iter()).all(|b| CIFRA.contains(b)) {
        return None;
    }
    let uid = v as u32;
    // Los usuarios de la consola (501 en adelante) son del grupo staff (20); las cuentas de servicio, del suyo.
    let gid = if uid >= 500 { 20 } else { uid };
    Some((uid, gid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carpeta_de_analyticsd_y_su_contenido() {
        assert_eq!(dueno_conocido(b"/private/var/db/analyticsd"), Some((263, 263)));
        assert_eq!(dueno_conocido(b"/var/db/analyticsd/"), Some((263, 263)));
        assert_eq!(dueno_conocido(b"/private/var/db/analyticsd/Analytics.db"), Some((263, 263)));
        assert_eq!(dueno_conocido(b"/private/var/db/analyticsdx"), None);
        assert_eq!(dueno_conocido(b"/private/var/db"), None);
        assert_eq!(dueno_conocido(b"/privatevar/db/analyticsd"), None);
        assert_eq!(dueno_conocido(b"/"), None);
        assert_eq!(dueno_conocido(b"/private/var/db/analyticsd\0basura"), Some((263, 263)));
    }

    #[test]
    fn carpetas_de_usuario_de_var_folders() {
        assert_eq!(dueno_conocido(b"/private/var/folders/nk/6cnvbqr56hq9m25ww9l1f_y00000gn/T"), Some((501, 20)));
        assert_eq!(dueno_conocido(b"/var/folders/nk/6cnvbqr56hq9m25ww9l1f_y00000gn"), Some((501, 20)));
        assert_eq!(dueno_conocido(b"/var/folders/zz/zyxvpxvq6csfxvn_n0000000000000/C/x"), Some((0, 0)));
        assert_eq!(dueno_conocido(b"/var/folders/zz/zyxvpxvq6csfxvn_n000006w00001q/T"), Some((55, 55)));
        assert_eq!(dueno_conocido(b"/var/folders/zz"), None);
        assert_eq!(dueno_conocido(b"/var/folders/zz/corto"), None);
        assert_eq!(dueno_conocido(b"/var/folders/nk/6cnvbqr56hq9m25ww9l1f_y00000gN"), None);
    }
}
