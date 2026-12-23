//! Lógica de la memoria de Metal sin Objective-C (se prueba en Linux con `rustc --test`): tamaños de recursos en un
//! heap, la cuenta de un heap y el valor de un evento con sus oyentes.

/// Alineación de un buffer en un heap.
pub const ALIN_BUFFER: u64 = 256;
/// Alineación de una textura en un heap.
pub const ALIN_TEXTURA: u64 = 4096;

fn redondear(x: u64, a: u64) -> u64 {
    let a = a.max(1);
    x.div_ceil(a).saturating_mul(a)
}

/// heapBufferSizeAndAlignWithLength:options: (tamaño, alineación).
pub fn buffer_en_heap(largo: u64) -> (u64, u64) {
    (redondear(largo.max(1), ALIN_BUFFER), ALIN_BUFFER)
}

/// heapTextureSizeAndAlignWithDescriptor: (tamaño, alineación). `tipo` es MTLTextureType (5 cubo, 6 arreglo de
/// cubos: 6 caras por capa).
#[allow(clippy::too_many_arguments)]
pub fn textura_en_heap(bpp: u64, tipo: u64, ancho: u64, alto: u64, prof: u64, niveles: u64, capas: u64, muestras: u64) -> (u64, u64) {
    let caras = if matches!(tipo, 5 | 6) { 6 } else { 1 };
    let mut total = 0u64;
    for l in 0..niveles.clamp(1, 32) {
        let (w, h, d) = ((ancho >> l).max(1), (alto >> l).max(1), (prof >> l).max(1));
        total = total.saturating_add(w.saturating_mul(h).saturating_mul(d).saturating_mul(bpp.max(1)));
    }
    let total = total.saturating_mul(capas.max(1)).saturating_mul(caras).saturating_mul(muestras.max(1));
    (redondear(total.max(1), ALIN_TEXTURA), ALIN_TEXTURA)
}

/// MTLHeapType como lo define Metal: 0 automático, 1 de colocación (placement), 2 disperso (sparse).
pub const HEAP_AUTOMATICO: u64 = 0;
pub const HEAP_COLOCACION: u64 = 1;
pub const HEAP_DISPERSO: u64 = 2;

/// Dónde pide el programa un recurso: solo un heap de colocación respeta el sitio (sin sitio, va en 0); los demás
/// reparten solos.
pub fn sitio_pedido(tipo: u64, en: Option<u64>) -> Option<u64> {
    (tipo == HEAP_COLOCACION).then(|| en.unwrap_or(0))
}

/// Lo ocupado de un heap. Un heap automático reparte en orden (lo liberado solo vuelve a la cuenta); uno de
/// colocación (placement) pone cada recurso donde dice el programa. Nunca se niega un recurso: si no cabe, se apunta
/// igual (la memoria de cada recurso es suya en el servidor) y `excedido` lo dice.
#[derive(Debug, Default, Clone)]
pub struct Cuenta {
    pub tam: u64,
    pub usado: u64,
    siguiente: u64,
}

impl Cuenta {
    pub fn nueva(tam: u64) -> Cuenta {
        Cuenta { tam, usado: 0, siguiente: 0 }
    }
    /// Reserva `tam` bytes alineados a `alin` (en `en` si es de colocación); da el desplazamiento.
    pub fn reservar(&mut self, tam: u64, alin: u64, en: Option<u64>) -> u64 {
        let off = match en {
            Some(o) => o,
            None => {
                let o = redondear(self.siguiente, alin);
                self.siguiente = o.saturating_add(tam);
                o
            }
        };
        self.usado = self.usado.saturating_add(tam);
        off
    }
    pub fn liberar(&mut self, tam: u64) {
        self.usado = self.usado.saturating_sub(tam);
        if self.usado == 0 {
            self.siguiente = 0;
        }
    }
    pub fn excedido(&self) -> bool {
        self.usado > self.tam
    }
    /// maxAvailableSizeWithAlignment:
    pub fn disponible(&self, alin: u64) -> u64 {
        let ocupado = redondear(self.usado, alin.max(1));
        self.tam.saturating_sub(ocupado) / alin.max(1) * alin.max(1)
    }
}

/// El valor de un MTLEvent/MTLSharedEvent y los oyentes (notifyListener:atValue:block:) que esperan uno.
#[derive(Debug)]
pub struct Evento<T> {
    pub valor: u64,
    oyentes: Vec<(u64, T)>,
}

impl<T> Default for Evento<T> {
    fn default() -> Self {
        Evento { valor: 0, oyentes: Vec::new() }
    }
}

impl<T> Evento<T> {
    /// Apunta un oyente; si el valor ya llegó, lo devuelve para avisarle ya.
    pub fn escuchar(&mut self, en: u64, o: T) -> Option<T> {
        if self.valor >= en {
            Some(o)
        } else {
            self.oyentes.push((en, o));
            None
        }
    }
    /// Pone el valor (setSignaledValue: o una señal de un command buffer) y da los oyentes a los que les llegó.
    pub fn senalar(&mut self, v: u64) -> Vec<(u64, T)> {
        self.valor = v;
        let (listos, resto): (Vec<_>, Vec<_>) = std::mem::take(&mut self.oyentes).into_iter().partition(|(en, _)| *en <= v);
        self.oyentes = resto;
        listos
    }
    pub fn pendientes(&self) -> usize {
        self.oyentes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffers_alineados() {
        assert_eq!(buffer_en_heap(1), (256, 256));
        assert_eq!(buffer_en_heap(256), (256, 256));
        assert_eq!(buffer_en_heap(257), (512, 256));
        assert_eq!(buffer_en_heap(0), (256, 256));
    }

    #[test]
    fn texturas_con_mipmaps_y_cubos() {
        // 256×256 RGBA8 sin mipmaps: 256 KiB exactos
        assert_eq!(textura_en_heap(4, 2, 256, 256, 1, 1, 1, 1), (262_144, 4096));
        // con la cadena entera de mipmaps (9 niveles): 4 × (65536 + 16384 + ... + 1) = 349524 -> 352256
        assert_eq!(textura_en_heap(4, 2, 256, 256, 1, 9, 1, 1).0, 352_256);
        // un cubo de 16×16 RGBA8: 6 caras de 1 KiB, redondeado a 4096 -> 8192
        assert_eq!(textura_en_heap(4, 5, 16, 16, 1, 1, 1, 1).0, 8192);
        // nunca cero
        assert_eq!(textura_en_heap(1, 2, 1, 1, 1, 1, 1, 1).0, 4096);
    }

    #[test]
    fn cuenta_de_un_heap() {
        let mut c = Cuenta::nueva(4096);
        assert_eq!(c.reservar(256, 256, None), 0);
        assert_eq!(c.reservar(100, 256, None), 256);
        assert_eq!(c.usado, 356);
        assert_eq!(c.disponible(256), 4096 - 512);
        assert!(!c.excedido());
        assert_eq!(c.reservar(8192, 256, None), 512);
        assert!(c.excedido());
        assert_eq!(c.disponible(256), 0);
        c.liberar(8192);
        c.liberar(100);
        c.liberar(256);
        assert_eq!(c.usado, 0);
        // vacío: vuelve a empezar desde 0
        assert_eq!(c.reservar(16, 256, None), 0);
        // de colocación: donde diga el programa
        assert_eq!(c.reservar(16, 256, Some(1024)), 1024);
    }

    #[test]
    fn tipos_de_heap() {
        assert_eq!(sitio_pedido(HEAP_COLOCACION, Some(1024)), Some(1024));
        assert_eq!(sitio_pedido(HEAP_COLOCACION, None), Some(0));
        assert_eq!(sitio_pedido(HEAP_AUTOMATICO, Some(1024)), None);
        assert_eq!(sitio_pedido(HEAP_DISPERSO, Some(1024)), None);
    }

    #[test]
    fn oyentes_de_un_evento() {
        let mut e: Evento<&str> = Evento::default();
        assert_eq!(e.escuchar(2, "a"), None);
        assert_eq!(e.escuchar(5, "b"), None);
        assert_eq!(e.senalar(1).len(), 0);
        let l = e.senalar(3);
        assert_eq!(l, vec![(2, "a")]);
        assert_eq!(e.pendientes(), 1);
        // ya pasado: se avisa en el momento
        assert_eq!(e.escuchar(3, "c"), Some("c"));
        assert_eq!(e.senalar(10), vec![(5, "b")]);
        assert_eq!(e.pendientes(), 0);
    }
}
