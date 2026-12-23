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
    CONOCIDOS.iter().find_map(|&(c, u, g)| {
        (r.starts_with(c) && (r.len() == c.len() || r[c.len()] == b'/')).then_some((u, g))
    })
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
}
