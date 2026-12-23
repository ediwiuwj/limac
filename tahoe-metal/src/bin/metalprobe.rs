//! metalprobe: prueba de Metal dentro del macOS de tahoe-run. Lista los MTLDevice (MTLCopyAllDevices) y crea el de
//! por omisión (MTLCreateSystemDefaultDevice), con su clase y su nombre.

use std::ffi::{c_char, c_int, c_void, CStr};

#[path = "../objc.rs"]
#[allow(dead_code)]
mod objc;

use objc::Id;

extern "C" {
    fn dlopen(p: *const c_char, modo: c_int) -> *mut c_void;
    fn dlsym(h: *mut c_void, s: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
}

fn describir(d: Id) -> String {
    if d.is_null() {
        return "(nil)".into();
    }
    // SAFETY: d es un MTLDevice.
    unsafe { format!("{} «{}»", objc::nombre_clase(objc::object_getClass(d)), objc::texto(objc::m0::<Id>(d, "name"))) }
}

fn main() {
    // SAFETY: Metal.framework está en la caché de dyld; los símbolos tienen esas firmas.
    unsafe {
        if std::env::args().nth(1).as_deref() == Some("diag") {
            diag();
        }
        let h = dlopen(c"/System/Library/Frameworks/Metal.framework/Metal".as_ptr(), 2);
        if h.is_null() {
            eprintln!("dlopen de Metal: {}", CStr::from_ptr(dlerror()).to_string_lossy());
            std::process::exit(1);
        }
        let todos = dlsym(h, c"MTLCopyAllDevices".as_ptr());
        let defecto = dlsym(h, c"MTLCreateSystemDefaultDevice".as_ptr());
        let todos: extern "C" fn() -> Id = std::mem::transmute(todos);
        let defecto: extern "C" fn() -> Id = std::mem::transmute(defecto);
        let lista = todos();
        let n: usize = if lista.is_null() { 0 } else { objc::m0(lista, "count") };
        println!("MTLCopyAllDevices: {n} dispositivos");
        for i in 0..n {
            let d: Id = objc::m1(lista, "objectAtIndex:", i);
            println!("  {i}: {}", describir(d));
        }
        let d = defecto();
        println!("MTLCreateSystemDefaultDevice: {}", describir(d));
        if d.is_null() {
            std::process::exit(2);
        }
        if std::env::args().nth(1).as_deref() == Some("computo") {
            std::process::exit(computo(d));
        }
        if std::env::args().nth(1).as_deref() == Some("render") {
            std::process::exit(render(d));
        }
        if std::env::args().nth(1).as_deref() == Some("memoria") {
            std::process::exit(memoria(d));
        }
        if std::env::args().nth(1).as_deref() == Some("profundidad") {
            std::process::exit(profundidad(d));
        }
        if std::env::args().nth(1).as_deref() == Some("msaa") {
            std::process::exit(msaa(d));
        }
        if std::env::args().nth(1).as_deref() == Some("nsxpc") {
            std::process::exit(nsxpc(d));
        }
        if std::env::args().nth(1).as_deref() == Some("nsxpc-hijo") {
            std::process::exit(nsxpc_hijo(d));
        }
        if std::env::args().nth(1).as_deref() == Some("evento-hijo") {
            std::process::exit(evento_hijo(d));
        }
        if std::env::args().nth(1).as_deref() == Some("senalar-handle") {
            let ruta = std::env::args().nth(2).unwrap_or_default();
            let val: u64 = std::env::args().nth(3).and_then(|s| s.parse().ok()).unwrap_or(0);
            std::process::exit(senalar_handle(d, &ruta, val));
        }
        std::process::exit(0);
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MTLSize {
    w: u64,
    h: u64,
    d: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MTLOrigin {
    x: u64,
    y: u64,
    z: u64,
}

/// Prueba de cómputo de punta a punta: SetValueFloat (de un metallib de macOS) llena un buffer, y una copia (blit) lo
/// pasa a otro.
fn computo(d: Id) -> i32 {
    const RUTA: &str = "/System/Library/PrivateFrameworks/CoreRE3DGSFoundation.framework/Versions/A/Resources/default.metallib";
    const N: usize = 1024;
    const TAM: u32 = 1000;
    // SAFETY: d es un MTLDevice; las firmas son las del protocolo.
    unsafe {
        let mut err: Id = std::ptr::null_mut();
        let lib: Id = objc::m2(d, "newLibraryWithFile:error:", objc::nsstring(RUTA), &mut err as *mut Id);
        if lib.is_null() {
            println!("newLibraryWithFile: nil ({})", objc::texto(if err.is_null() { err } else { objc::m0(err, "localizedDescription") }));
            return 3;
        }
        let f: Id = objc::m1(lib, "newFunctionWithName:", objc::nsstring("SetValueFloat"));
        println!("función: {}", if f.is_null() { "nil".into() } else { objc::texto(objc::m0(f, "name")) });
        let p: Id = objc::m2(d, "newComputePipelineStateWithFunction:error:", f, &mut err as *mut Id);
        if p.is_null() {
            println!("pipeline: nil ({})", objc::texto(if err.is_null() { err } else { objc::m0(err, "localizedDescription") }));
            return 4;
        }
        let w: u64 = objc::m0(p, "threadExecutionWidth");
        println!("pipeline: ancho SIMD {w}");
        let buf: Id = objc::m2(d, "newBufferWithLength:options:", (N * 4) as u64, 0u64);
        let copia: Id = objc::m2(d, "newBufferWithLength:options:", (N * 4) as u64, 0u64);
        let q: Id = objc::m0(d, "newCommandQueue");
        let cb: Id = objc::m0(q, "commandBuffer");
        let enc: Id = objc::m0(cb, "computeCommandEncoder");
        objc::m1::<Id, ()>(enc, "setComputePipelineState:", p);
        objc::m3::<Id, u64, u64, ()>(enc, "setBuffer:offset:atIndex:", buf, 0, 0);
        let valor: f32 = 3.5;
        objc::m3::<*const f32, u64, u64, ()>(enc, "setBytes:length:atIndex:", &valor, 4, 1);
        objc::m3::<*const u32, u64, u64, ()>(enc, "setBytes:length:atIndex:", &TAM, 4, 2);
        objc::m2::<MTLSize, MTLSize, ()>(enc, "dispatchThreads:threadsPerThreadgroup:", MTLSize { w: N as u64, h: 1, d: 1 }, MTLSize { w: 64, h: 1, d: 1 });
        objc::m0::<()>(enc, "endEncoding");
        let blit: Id = objc::m0(cb, "blitCommandEncoder");
        let f5: Id = std::ptr::null_mut();
        let _ = f5;
        let cp: unsafe extern "C" fn(Id, objc::Sel, Id, u64, Id, u64, u64) = std::mem::transmute(objc::objc_msgSend as *const ());
        cp(blit, objc::sel("copyFromBuffer:sourceOffset:toBuffer:destinationOffset:size:"), buf, 0, copia, 0, (N * 4) as u64);
        objc::m0::<()>(blit, "endEncoding");
        objc::m0::<()>(cb, "commit");
        objc::m0::<()>(cb, "waitUntilCompleted");
        let st: u64 = objc::m0(cb, "status");
        let v = std::slice::from_raw_parts(objc::m0::<*const f32>(buf, "contents"), N);
        let c = std::slice::from_raw_parts(objc::m0::<*const f32>(copia, "contents"), N);
        let bien = v[..TAM as usize].iter().all(|&x| x == 3.5) && v[TAM as usize..].iter().all(|&x| x == 0.0);
        let bien_copia = v == c;
        println!("command buffer: estado {st}; valores[0]={} valores[999]={} valores[1000]={}", v[0], v[999], v[1000]);
        println!("cómputo: {}; copia (blit): {}", if bien { "CORRECTO" } else { "MAL" }, if bien_copia { "CORRECTA" } else { "MAL" });
        if bien && bien_copia { 0 } else { 5 }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MTLClearColor {
    r: f64,
    g: f64,
    b: f64,
    a: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct MTLRegion {
    x: u64,
    y: u64,
    z: u64,
    w: u64,
    h: u64,
    d: u64,
}

/// Render de punta a punta con la API de Metal y shaders de QuartzCore: se limpia a rojo un BGRA8 de 64×64 y se dibuja el
/// triángulo (-1,-1) (1,-1) (-1,1) con std_vert0_lpf y attachment_clear_frag_lpf (escribe 0): abajo a la izquierda debe
/// quedar 0 y arriba a la derecha, rojo.
fn render(d: Id) -> i32 {
    const RUTA: &str = "/System/Library/Frameworks/QuartzCore.framework/Versions/A/Resources/default.metallib";
    // SAFETY: d es un MTLDevice; las clases de descriptores son las de Metal; firmas del protocolo.
    unsafe {
        let mut err: Id = std::ptr::null_mut();
        eprintln!("render: biblioteca...");
        let lib: Id = objc::m2(d, "newLibraryWithFile:error:", objc::nsstring(RUTA), &mut err as *mut Id);
        if lib.is_null() {
            println!("biblioteca: nil");
            return 3;
        }
        eprintln!("render: funciones...");
        let vf: Id = objc::m1(lib, "newFunctionWithName:", objc::nsstring("std_vert0_lpf"));
        let ff: Id = objc::m1(lib, "newFunctionWithName:", objc::nsstring("attachment_clear_frag_lpf"));
        let pd: Id = objc::m0(objc::m0::<Id>(objc::clase("MTLRenderPipelineDescriptor"), "alloc"), "init");
        objc::m1::<Id, ()>(pd, "setVertexFunction:", vf);
        objc::m1::<Id, ()>(pd, "setFragmentFunction:", ff);
        let ca0: Id = objc::m1(objc::m0::<Id>(pd, "colorAttachments"), "objectAtIndexedSubscript:", 0u64);
        objc::m1::<u64, ()>(ca0, "setPixelFormat:", 80);
        let vd: Id = objc::m0(objc::clase("MTLVertexDescriptor"), "vertexDescriptor");
        let attrs: Id = objc::m0(vd, "attributes");
        for (i, f, o) in [(0u64, 31u64, 0u64), (1, 29, 0), (3, 31, 16)] {
            let a: Id = objc::m1(attrs, "objectAtIndexedSubscript:", i);
            objc::m1::<u64, ()>(a, "setFormat:", f);
            objc::m1::<u64, ()>(a, "setOffset:", o);
            objc::m1::<u64, ()>(a, "setBufferIndex:", 0);
        }
        let lo: Id = objc::m1(objc::m0::<Id>(vd, "layouts"), "objectAtIndexedSubscript:", 0u64);
        objc::m1::<u64, ()>(lo, "setStride:", 32);
        objc::m1::<Id, ()>(pd, "setVertexDescriptor:", vd);
        eprintln!("render: pipeline...");
        let p: Id = objc::m2(d, "newRenderPipelineStateWithDescriptor:error:", pd, &mut err as *mut Id);
        if p.is_null() {
            println!("pipeline de render: nil ({})", objc::texto(if err.is_null() { err } else { objc::m0(err, "localizedDescription") }));
            return 4;
        }
        println!("pipeline de render: bien");
        let td: Id = {
            let f: unsafe extern "C" fn(Id, objc::Sel, u64, u64, u64, i8) -> Id = std::mem::transmute(objc::objc_msgSend as *const ());
            f(objc::clase("MTLTextureDescriptor"), objc::sel("texture2DDescriptorWithPixelFormat:width:height:mipmapped:"), 80, 64, 64, 0)
        };
        objc::m1::<u64, ()>(td, "setUsage:", 5);
        eprintln!("render: textura...");
        let tex: Id = objc::m1(d, "newTextureWithDescriptor:", td);
        if tex.is_null() {
            println!("textura: nil");
            return 5;
        }
        let vs: [f32; 24] = [-1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, -1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0];
        let vb: Id = objc::m3(d, "newBufferWithBytes:length:options:", vs.as_ptr(), 96u64, 0u64);
        let mut ident = [0f32; 16];
        for i in 0..4 {
            ident[i * 4 + i] = 1.0;
        }
        let rp: Id = objc::m0(objc::clase("MTLRenderPassDescriptor"), "renderPassDescriptor");
        let a0: Id = objc::m1(objc::m0::<Id>(rp, "colorAttachments"), "objectAtIndexedSubscript:", 0u64);
        objc::m1::<Id, ()>(a0, "setTexture:", tex);
        objc::m1::<u64, ()>(a0, "setLoadAction:", 2);
        objc::m1::<u64, ()>(a0, "setStoreAction:", 1);
        objc::m1::<MTLClearColor, ()>(a0, "setClearColor:", MTLClearColor { r: 1.0, g: 0.0, b: 0.0, a: 1.0 });
        eprintln!("render: cola...");
        let q: Id = objc::m0(d, "newCommandQueue");
        let cb: Id = objc::m0(q, "commandBuffer");
        eprintln!("render: encoder...");
        let enc: Id = objc::m1(cb, "renderCommandEncoderWithDescriptor:", rp);
        objc::m1::<Id, ()>(enc, "setRenderPipelineState:", p);
        objc::m3::<Id, u64, u64, ()>(enc, "setVertexBuffer:offset:atIndex:", vb, 0, 0);
        objc::m3::<*const f32, u64, u64, ()>(enc, "setVertexBytes:length:atIndex:", ident.as_ptr(), 64, 2);
        objc::m3::<u64, u64, u64, ()>(enc, "drawPrimitives:vertexStart:vertexCount:", 3, 0, 3);
        objc::m0::<()>(enc, "endEncoding");
        eprintln!("render: commit...");
        objc::m0::<()>(cb, "commit");
        objc::m0::<()>(cb, "waitUntilCompleted");
        eprintln!("render: leer...");
        let st: u64 = objc::m0(cb, "status");
        let mut px = vec![0u8; 64 * 64 * 4];
        {
            let f: unsafe extern "C" fn(Id, objc::Sel, *mut u8, u64, MTLRegion, u64) = std::mem::transmute(objc::objc_msgSend as *const ());
            f(tex, objc::sel("getBytes:bytesPerRow:fromRegion:mipmapLevel:"), px.as_mut_ptr(), 256, MTLRegion { x: 0, y: 0, z: 0, w: 64, h: 64, d: 1 }, 0);
        }
        let p = |x: usize, y: usize| -> [u8; 4] { px[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4].try_into().unwrap() };
        let (ai, ad) = (p(8, 56), p(56, 8));
        println!("command buffer: estado {st}; abajo a la izquierda BGRA {ai:?}; arriba a la derecha {ad:?}");
        let bien = ai == [0, 0, 0, 0] && ad == [0, 0, 255, 255];
        println!("render: {}", if bien { "CORRECTO" } else { "MAL" });
        if bien { 0 } else { 6 }
    }
}


#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct MTLSizeAndAlign {
    size: u64,
    align: u64,
}

extern "C" {
    static _NSConcreteGlobalBlock: [*const c_void; 32];
}

/// Un bloque global `void (^)(id<MTLSharedEvent>, uint64_t)` que apunta el valor recibido en OIDO.
#[repr(C)]
struct Bloque {
    isa: *const c_void,
    flags: i32,
    reservado: i32,
    invoke: extern "C" fn(*mut Bloque, Id, u64),
    desc: *const DescBloque,
}
#[repr(C)]
struct DescBloque {
    reservado: u64,
    tam: u64,
}
static OIDO: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
extern "C" fn al_oir(_b: *mut Bloque, _ev: Id, v: u64) {
    OIDO.store(v, std::sync::atomic::Ordering::SeqCst);
}
static DESC_BLOQUE: DescBloque = DescBloque { reservado: 0, tam: std::mem::size_of::<Bloque>() as u64 };

/// Heaps y recursos: la cuenta de un heap automático (buffers y una textura, makeAliasable, liberar), los sitios de un
/// heap de colocación, fences entre dos blits, un MTLSharedEvent (señal de un command buffer, setSignaledValue:, espera,
/// oyente) y un residency set.
fn memoria(d: Id) -> i32 {
    let fallos = std::cell::Cell::new(0);
    let pendientes = std::cell::Cell::new(0);
    let ver = |ok: bool, que: &str| {
        println!("  {} {que}", if ok { "ok   " } else { "FALLO" });
        if !ok {
            fallos.set(fallos.get() + 1);
        }
    };
    // Lo que el driver no da a propósito (ver «Pendientes conocidos» en rgfx/LEEME.md): solo si `conocido`, no es un fallo.
    let ver_o_pend = |ok: bool, conocido: bool, que: &str| {
        if ok || !conocido {
            ver(ok, que);
        } else {
            println!("  PEND  {que}");
            pendientes.set(pendientes.get() + 1);
        }
    };
    // SAFETY: d es un MTLDevice; las clases de descriptores son las de Metal; firmas del protocolo.
    unsafe {
        let nuevo = |c: &str| -> Id { objc::m0(objc::m0::<Id>(objc::clase(c), "alloc"), "init") };
        let clase_d = describir(d);
        let rgfx = clase_d.starts_with("Rgfx");
        let tahoe = clase_d.starts_with("Tahoe");
        let apple6 = objc::m1::<i64, i8>(d, "supportsFamily:", 1006) != 0; // MTLGPUFamilyApple6
        let pot2 = |a: u64| a != 0 && a & (a - 1) == 0;
        let subir = |x: u64, a: u64| x.div_ceil(a.max(1)) * a.max(1);

        // Las medidas cambian de una GPU a otra: solo se piden las reglas que valen en todas. Heap, buffers y textura van
        // en Private (MTLStorageModePrivate = 2), el único modo que admite un heap en cualquier GPU de macOS.
        const PRIVATE: u64 = 2;
        const OPC_PRIVATE: u64 = PRIVATE << 4; // MTLResourceStorageModePrivate
        let sa: MTLSizeAndAlign = objc::m2(d, "heapBufferSizeAndAlignWithLength:options:", 1000u64, OPC_PRIVATE);
        ver(pot2(sa.align) && sa.size >= 1000, &format!("heapBufferSizeAndAlign(1000) = {sa:?}"));
        ver_o_pend(sa.size % sa.align.max(1) == 0, rgfx, &format!("heapBufferSizeAndAlign: tamaño múltiplo de la alineación ({sa:?})"));
        let td: Id = nuevo("MTLTextureDescriptor");
        objc::m1::<u64, ()>(td, "setTextureType:", 2);
        objc::m1::<u64, ()>(td, "setPixelFormat:", 70);
        objc::m1::<u64, ()>(td, "setWidth:", 64);
        objc::m1::<u64, ()>(td, "setHeight:", 64);
        objc::m1::<u64, ()>(td, "setStorageMode:", PRIVATE);
        let st: MTLSizeAndAlign = objc::m1(d, "heapTextureSizeAndAlignWithDescriptor:", td);
        ver(
            pot2(st.align) && st.size >= 64 * 64 * 4 && st.size % st.align == 0,
            &format!("heapTextureSizeAndAlign(64×64 RGBA8) = {st:?}"),
        );
        let al_lin: u64 = objc::m1(d, "minimumLinearTextureAlignmentForPixelFormat:", 80u64);
        let al_tb: u64 = objc::m1(d, "minimumTextureBufferAlignmentForPixelFormat:", 80u64);
        ver(pot2(al_lin), &format!("minimumLinearTextureAlignmentForPixelFormat(BGRA8) = {al_lin}"));
        ver(pot2(al_tb), &format!("minimumTextureBufferAlignmentForPixelFormat(BGRA8) = {al_tb}"));

        // Sitio de sobra para tres buffers y la textura, con lo que el dispositivo dijo que ocupan.
        let paso_b = subir(sa.size, sa.align);
        let tam_heap = subir(4 * paso_b + st.align + st.size, 65536);
        let hd: Id = nuevo("MTLHeapDescriptor");
        objc::m1::<u64, ()>(hd, "setSize:", tam_heap);
        objc::m1::<u64, ()>(hd, "setStorageMode:", PRIVATE);
        let heap: Id = objc::m1(d, "newHeapWithDescriptor:", hd);
        if heap.is_null() {
            println!("newHeapWithDescriptor: nil");
            return 3;
        }
        let prot: u64 = objc::m0(heap, "protectionOptions");
        ver(prot == 0, &format!("heap.protectionOptions = {prot}"));
        let usado = |h: Id| -> u64 { objc::m0(h, "usedSize") };
        let b1: Id = objc::m2(heap, "newBufferWithLength:options:", 1000u64, OPC_PRIVATE);
        let b2: Id = objc::m2(heap, "newBufferWithLength:options:", 1000u64, OPC_PRIVATE);
        ver(!b1.is_null() && !b2.is_null(), "dos buffers del heap");
        if b1.is_null() || b2.is_null() {
            return 3;
        }
        ver(objc::m0::<Id>(b1, "heap") == heap, "-[buffer heap] es el heap");
        // En un heap automático el sitio lo elige Metal y heapOffset da 0 (así contesta una Mac real); si un driver da el
        // sitio de verdad, debe estar alineado y dentro del heap.
        let sitio_auto = |o: u64, m: MTLSizeAndAlign| o == 0 || (o % m.align.max(1) == 0 && o + m.size <= tam_heap);
        let (o1, o2): (u64, u64) = (objc::m0(b1, "heapOffset"), objc::m0(b2, "heapOffset"));
        ver(sitio_auto(o1, sa) && sitio_auto(o2, sa), &format!("heap automático: heapOffset {o1} y {o2}"));
        let usado_bufs = usado(heap);
        ver((2000..=tam_heap).contains(&usado_bufs), &format!("usedSize {usado_bufs}"));
        let disp: u64 = objc::m1(heap, "maxAvailableSizeWithAlignment:", 256u64);
        ver(disp > 0 && disp <= tam_heap.saturating_sub(usado_bufs), &format!("maxAvailableSizeWithAlignment: {disp}"));
        let tex: Id = objc::m1(heap, "newTextureWithDescriptor:", td);
        let otex: u64 = if tex.is_null() { 1 } else { objc::m0(tex, "heapOffset") };
        ver(
            !tex.is_null() && sitio_auto(otex, st) && objc::m0::<Id>(tex, "heap") == heap,
            &format!("textura del heap (heapOffset {otex})"),
        );
        let usado_tex = usado(heap);
        ver(usado_tex >= usado_bufs + 64 * 64 * 4 && usado_tex <= tam_heap, &format!("usedSize con la textura {usado_tex}"));
        let b4: Id = objc::m2(heap, "newBufferWithLength:options:", 100u64, OPC_PRIVATE);
        let antes = usado(heap);
        objc::m0::<()>(b4, "release");
        ver(
            !b4.is_null() && antes >= usado_tex + 100 && usado(heap) == usado_tex,
            &format!("soltar un buffer libera su sitio ({antes} -> {})", usado(heap)),
        );
        let libre: Id = objc::m2(d, "newBufferWithLength:options:", 1000u64, 0u64);
        ver(objc::m0::<Id>(libre, "heap").is_null(), "un buffer del dispositivo no tiene heap");
        let asignado: u64 = objc::m0(d, "currentAllocatedSize");
        ver(asignado > 0, &format!("currentAllocatedSize {asignado}"));

        // Heap de colocación (MTLHeapTypePlacement = 1): el sitio lo dice el programa y heapOffset debe devolverlo.
        let hdc: Id = nuevo("MTLHeapDescriptor");
        objc::m1::<i64, ()>(hdc, "setType:", 1);
        objc::m1::<u64, ()>(hdc, "setSize:", tam_heap);
        objc::m1::<u64, ()>(hdc, "setStorageMode:", PRIVATE);
        let heap_c: Id = objc::m1(d, "newHeapWithDescriptor:", hdc);
        ver(!heap_c.is_null(), "heap de colocación");
        if !heap_c.is_null() {
            // El segundo sitio se pide primero: un heap que repartiera solo lo pondría en 0 y se notaría.
            let c2: Id = objc::m3(heap_c, "newBufferWithLength:options:offset:", 1000u64, OPC_PRIVATE, paso_b);
            let c1: Id = objc::m3(heap_c, "newBufferWithLength:options:offset:", 1000u64, OPC_PRIVATE, 0u64);
            let sitio_t = subir(2 * paso_b, st.align);
            let ct: Id = objc::m2(heap_c, "newTextureWithDescriptor:offset:", td, sitio_t);
            for (r, sitio, que) in [(c1, 0, "buffer"), (c2, paso_b, "buffer"), (ct, sitio_t, "textura")] {
                let da: Option<u64> = if r.is_null() { None } else { Some(objc::m0(r, "heapOffset")) };
                ver(da == Some(sitio), &format!("heap de colocación: {que} en {sitio} (heapOffset {da:?})"));
                objc::m0::<()>(r, "release");
            }
            objc::m0::<()>(heap_c, "release");
        }

        // fence entre dos blits: b1 -> b2 y luego b2 -> libre.
        // Un buffer Private no tiene contents: los datos entran desde un buffer Shared del dispositivo.
        let copiar: unsafe extern "C" fn(Id, objc::Sel, Id, u64, Id, u64, u64) = std::mem::transmute(objc::objc_msgSend as *const ());
        let origen: Id = objc::m2(d, "newBufferWithLength:options:", 1000u64, 0u64);
        let datos = objc::m0::<*mut u8>(origen, "contents");
        if !datos.is_null() {
            for i in 0..1000 {
                *datos.add(i) = (i * 7 % 251) as u8;
            }
        }
        let cola_llena: Id = objc::m0(d, "newCommandQueue");
        let cbf: Id = objc::m0(cola_llena, "commandBuffer");
        let ef: Id = objc::m0(cbf, "blitCommandEncoder");
        copiar(ef, objc::sel("copyFromBuffer:sourceOffset:toBuffer:destinationOffset:size:"), origen, 0, b1, 0, 1000);
        objc::m0::<()>(ef, "endEncoding");
        objc::m0::<()>(cbf, "commit");
        objc::m0::<()>(cbf, "waitUntilCompleted");
        let fence: Id = objc::m0(d, "newFence");
        ver(!fence.is_null(), "newFence");
        objc::m1::<Id, ()>(fence, "setLabel:", objc::nsstring("valla"));
        let cola: Id = objc::m0(d, "newCommandQueue");
        let ev: Id = objc::m0(d, "newSharedEvent");
        ver(!ev.is_null(), "newSharedEvent");
        let cb: Id = objc::m0(cola, "commandBuffer");
        let e1: Id = objc::m0(cb, "blitCommandEncoder");
        copiar(e1, objc::sel("copyFromBuffer:sourceOffset:toBuffer:destinationOffset:size:"), b1, 0, b2, 0, 1000);
        objc::m1::<Id, ()>(e1, "updateFence:", fence);
        objc::m0::<()>(e1, "endEncoding");
        let e2: Id = objc::m0(cb, "blitCommandEncoder");
        objc::m1::<Id, ()>(e2, "waitForFence:", fence);
        copiar(e2, objc::sel("copyFromBuffer:sourceOffset:toBuffer:destinationOffset:size:"), b2, 0, libre, 0, 1000);
        objc::m0::<()>(e2, "endEncoding");
        objc::m2::<Id, u64, ()>(cb, "encodeSignalEvent:value:", ev, 5);
        objc::m0::<()>(cb, "commit");
        objc::m0::<()>(cb, "waitUntilCompleted");
        let fin = objc::m0::<*const u8>(libre, "contents");
        let iguales = (0..1000).all(|i| *fin.add(i) == (i * 7 % 251) as u8);
        ver(objc::m0::<u64>(cb, "status") == 4 && iguales, "dos blits con fence: los datos llegan");
        ver(objc::m0::<u64>(ev, "signaledValue") == 5, &format!("encodeSignalEvent: deja {}", objc::m0::<u64>(ev, "signaledValue")));

        // oyente y esperas del evento
        let oyente: Id = nuevo("MTLSharedEventListener");
        let bloque = Bloque { isa: _NSConcreteGlobalBlock.as_ptr().cast(), flags: 1 << 28, reservado: 0, invoke: al_oir, desc: &DESC_BLOQUE };
        objc::m3::<Id, u64, *const Bloque, ()>(ev, "notifyListener:atValue:block:", oyente, 9, &bloque);
        objc::m1::<u64, ()>(ev, "setSignaledValue:", 7);
        ver(OIDO.load(std::sync::atomic::Ordering::SeqCst) == 0, "el oyente de 9 no oye 7");
        ver(objc::m2::<u64, u64, i8>(ev, "waitUntilSignaledValue:timeoutMS:", 7, 10) != 0, "waitUntilSignaledValue:7");
        ver(objc::m2::<u64, u64, i8>(ev, "waitUntilSignaledValue:timeoutMS:", 8, 10) == 0, "waitUntilSignaledValue:8 se agota");
        objc::m1::<u64, ()>(ev, "setSignaledValue:", 9);
        let t0 = std::time::Instant::now();
        while OIDO.load(std::sync::atomic::Ordering::SeqCst) == 0 && t0.elapsed().as_millis() < 2000 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        ver(OIDO.load(std::sync::atomic::Ordering::SeqCst) == 9, &format!("el oyente oye 9 ({})", OIDO.load(std::sync::atomic::Ordering::SeqCst)));
        let cb3: Id = objc::m0(cola, "commandBuffer");
        objc::m2::<Id, u64, ()>(cb3, "encodeWaitForEvent:value:", ev, 9);
        objc::m0::<()>(cb3, "commit");
        // El commit del bundle deja el buffer en Committed y el Completed llega cuando el
        // anfitrión contesta. Leer status aquí, sin esperar, es una carrera (también en Apple).
        objc::m0::<()>(cb3, "waitUntilCompleted");
        ver(objc::m0::<u64>(cb3, "status") == 4, "encodeWaitForEvent: con el valor ya puesto");

        // newSharedEventHandle + newSharedEventWithHandle: (mismo proceso y entre procesos con NSSecureCoding)
        objc::m1::<Id, ()>(ev, "setLabel:", objc::nsstring("ev-comp"));
        let handle: Id = objc::m0(ev, "newSharedEventHandle");
        ver(!handle.is_null(), "newSharedEventHandle");
        if !handle.is_null() {
            let ev2: Id = objc::m1(d, "newSharedEventWithHandle:", handle);
            ver(!ev2.is_null() && objc::m0::<u64>(ev2, "signaledValue") == 9, "newSharedEventWithHandle: hereda valor (9)");
            if !ev2.is_null() {
                objc::m1::<u64, ()>(ev2, "setSignaledValue:", 15);
                ver(objc::m0::<u64>(ev, "signaledValue") == 15, "señalar por el handle se ve en el evento original (15)");
            }
            let ruta_h = format!("/private/tmp/metalprobe-handle-{}.bin", std::process::id());
            let mut aerr: Id = std::ptr::null_mut();
            let data: Id = objc::m3(
                objc::clase("NSKeyedArchiver"),
                "archivedDataWithRootObject:requiringSecureCoding:error:",
                handle,
                1i8,
                &mut aerr as *mut Id,
            );
            let ok_arch = !data.is_null() && objc::m2::<Id, i8, i8>(data, "writeToFile:atomically:", objc::nsstring(&ruta_h), 1i8) != 0;
            // El handle de Apple solo se codifica por NSXPC; el de TahoeMetal sí admite NSKeyedArchiver.
            ver_o_pend(ok_arch, !tahoe, "NSKeyedArchiver de MTLSharedEventHandle (sin él no se prueba entre procesos)");
            if ok_arch {
                OIDO.store(0, std::sync::atomic::Ordering::SeqCst);
                objc::m3::<Id, u64, *const Bloque, ()>(ev, "notifyListener:atValue:block:", oyente, 42, &bloque);
                let exe = std::env::current_exe().unwrap_or_else(|_| "/private/var/tmp/metalprobe".into());
                let mut hijo = std::process::Command::new(exe)
                    .args(["senalar-handle", &ruta_h, "42"])
                    .spawn();
                let mut ok_esp = false;
                if let Ok(ref mut h) = hijo {
                    ok_esp = objc::m2::<u64, u64, i8>(ev, "waitUntilSignaledValue:timeoutMS:", 42, 5000) != 0;
                    let _ = h.wait();
                }
                let t1 = std::time::Instant::now();
                while OIDO.load(std::sync::atomic::Ordering::SeqCst) == 0 && t1.elapsed().as_millis() < 2000 {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                let _ = std::fs::remove_file(&ruta_h);
                ver(ok_esp && objc::m0::<u64>(ev, "signaledValue") == 42, "newSharedEventHandle entre procesos: waitUntilSignaledValue:42");
                ver(OIDO.load(std::sync::atomic::Ordering::SeqCst) == 42, &format!("oyente entre procesos oye 42 ({})", OIDO.load(std::sync::atomic::Ordering::SeqCst)));
            }
        }

        // El puerto del evento (SPI eventPort) mandado a otro proceso en un mensaje Mach, como lo hace NSXPC con el handle.
        let responde = |o: Id, s: &str| objc::m1::<objc::Sel, i8>(o, "respondsToSelector:", objc::sel(s)) != 0;
        if responde(ev, "eventPort") && responde(d, "newSharedEventWithMachPort:") {
            objc::m1::<u64, ()>(ev, "setSignaledValue:", 100);
            OIDO.store(0, std::sync::atomic::Ordering::SeqCst);
            objc::m3::<Id, u64, *const Bloque, ()>(ev, "notifyListener:atValue:block:", oyente, 142, &bloque);
            let (hijo, mandado) = lanzar_con_puerto(objc::m0(ev, "eventPort"), "evento-hijo");
            ver(mandado, "otro proceso recibe el puerto del evento");
            let visto = objc::m2::<u64, u64, i8>(ev, "waitUntilSignaledValue:timeoutMS:", 142, 10000) != 0;
            ver(visto, &format!("evento entre procesos: el otro proceso señala 142 ({})", objc::m0::<u64>(ev, "signaledValue")));
            let t2 = std::time::Instant::now();
            while OIDO.load(std::sync::atomic::Ordering::SeqCst) == 0 && t2.elapsed().as_millis() < 2000 {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            ver(OIDO.load(std::sync::atomic::Ordering::SeqCst) == 142, "evento entre procesos: el oyente oye 142");
            objc::m1::<u64, ()>(ev, "setSignaledValue:", 143);
            let salida = hijo.and_then(|mut h| h.wait().ok()).and_then(|s| s.code());
            ver(salida == Some(0), &format!("evento entre procesos: el otro proceso hereda 100 y ve 143 (salida {salida:?})"));

            // Al soltar el evento, su puerto muere con él.
            let suelto: Id = objc::m0(d, "newSharedEvent");
            let p: u32 = objc::m0(suelto, "eventPort");
            let mut tipo = 0u32;
            let vivo = mach_port_type(mach_task_self_, p, &mut tipo) == 0;
            objc::m0::<()>(suelto, "release");
            ver_o_pend(vivo && mach_port_type(mach_task_self_, p, &mut tipo) != 0, !rgfx, "soltar un evento suelta su puerto");
        } else {
            ver_o_pend(false, !rgfx, "eventPort y newSharedEventWithMachPort: (sin ellos no se prueba entre procesos)");
        }

        // makeAliasable
        let antes = usado(heap);
        objc::m0::<()>(b2, "makeAliasable");
        ver(
            objc::m0::<i8>(b2, "isAliasable") != 0 && usado(heap) + 1000 <= antes,
            &format!("makeAliasable libera su sitio ({antes} -> {})", usado(heap)),
        );

        // residency set
        let rd: Id = nuevo("MTLResidencySetDescriptor");
        let mut err: Id = std::ptr::null_mut();
        let rs: Id = objc::m2(d, "newResidencySetWithDescriptor:error:", rd, &mut err as *mut Id);
        // También contestan nil las Mac con GPU AMD o Intel y la GPU de una Mac virtual (familia Apple5).
        ver_o_pend(!rs.is_null(), !apple6 && !tahoe, "newResidencySetWithDescriptor:error:");
        if !rs.is_null() {
            objc::m1::<Id, ()>(rs, "addAllocation:", libre);
            objc::m1::<Id, ()>(rs, "addAllocation:", heap);
            ver(objc::m0::<u64>(rs, "allocationCount") == 2 && objc::m1::<Id, i8>(rs, "containsAllocation:", heap) != 0, "addAllocation: (2)");
            objc::m0::<()>(rs, "commit");
            let tam: u64 = objc::m0(rs, "allocatedSize");
            ver(tam >= tam_heap, &format!("allocatedSize tras commit {tam}"));
            objc::m1::<Id, ()>(cola, "addResidencySet:", rs);
            let cb4: Id = objc::m0(cola, "commandBuffer");
            objc::m1::<Id, ()>(cb4, "useResidencySet:", rs);
            objc::m0::<()>(cb4, "commit");
            objc::m0::<()>(cb4, "waitUntilCompleted");
            ver(objc::m0::<u64>(cb4, "status") == 4, "command buffer con residency set");
            let todas: Id = objc::m0(rs, "allAllocations");
            ver(objc::m0::<u64>(todas, "count") == 2, "allAllocations");
            objc::m0::<()>(rs, "removeAllAllocations");
            ver(objc::m0::<u64>(rs, "allocationCount") == 0, "removeAllAllocations");
            objc::m1::<Id, ()>(cola, "removeResidencySet:", rs);
        }
    }
    let (fallos, pendientes) = (fallos.get(), pendientes.get());
    println!(
        "memoria: {}, {pendientes} pendientes conocidos",
        if fallos == 0 { "CORRECTO".to_string() } else { format!("{fallos} fallos") }
    );
    if fallos == 0 { 0 } else { 6 }
}

/// Proceso hijo de prueba: desarchiva un MTLSharedEventHandle y señala el evento compartido.
extern "C" {
    static mach_task_self_: u32;
    fn mach_port_allocate(tarea: u32, derecho: u32, nombre: *mut u32) -> c_int;
    fn mach_port_insert_right(tarea: u32, nombre: u32, derecho: u32, disposicion: u32) -> c_int;
    fn mach_port_type(tarea: u32, nombre: u32, tipo: *mut u32) -> c_int;
    fn mach_ports_register(tarea: u32, puertos: *const u32, n: u32) -> c_int;
    fn mach_ports_lookup(tarea: u32, puertos: *mut *mut u32, n: *mut u32) -> c_int;
    fn mach_msg(m: *mut u32, opciones: i32, envia: u32, recibe: u32, puerto: u32, ms: u32, aviso: u32) -> c_int;
}

/// Identificador de los mensajes entre `lanzar_con_puerto` y `evento_hijo`.
const MSG_EVENTO: u32 = 0x4c4d_4556;

/// Lanza este mismo programa en modo `modo` (`evento-hijo` o `nsxpc-hijo`) y le manda un derecho de envío de `puerto`. El hijo hereda un puerto
/// registrado (`mach_ports_register`), pide por él y recibe el derecho en la respuesta. Devuelve si se mandó.
///
/// # Safety
/// `puerto` es un derecho de envío de esta tarea.
unsafe fn lanzar_con_puerto(puerto: u32, modo: &str) -> (Option<std::process::Child>, bool) {
    let mut buzon = 0u32;
    if mach_port_allocate(mach_task_self_, 1, &mut buzon) != 0 || mach_port_insert_right(mach_task_self_, buzon, buzon, 20) != 0 {
        return (None, false);
    }
    if mach_ports_register(mach_task_self_, [0, 0, buzon].as_ptr(), 3) != 0 {
        return (None, false);
    }
    let exe = std::env::current_exe().unwrap_or_else(|_| "/private/var/tmp/metalprobe".into());
    let hijo = std::process::Command::new(exe).arg(modo).spawn().ok();
    mach_ports_register(mach_task_self_, [0u32; 3].as_ptr(), 3);
    // Cabecera: bits, tamaño, destino, respuesta, voucher, id. MACH_RCV_MSG | MACH_RCV_TIMEOUT.
    let mut m = [0u32; 64];
    if hijo.is_none() || mach_msg(m.as_mut_ptr(), 0x102, 0, 256, buzon, 20000, 0) != 0 || m[5] != MSG_EVENTO {
        return (hijo, false);
    }
    // Respuesta compleja con un descriptor de puerto (MACH_MSG_TYPE_COPY_SEND = 19) a su derecho send-once (18).
    let destino = m[2];
    m = [0u32; 64];
    m[..10].copy_from_slice(&[0x8000_0000 | 18, 40, destino, 0, 0, MSG_EVENTO, 1, puerto, 0, 19 << 16]);
    let ok = mach_msg(m.as_mut_ptr(), 0x11, 40, 0, 0, 5000, 0) == 0;
    (hijo, ok)
}

/// Pide al padre, por el puerto que dejó registrado `lanzar_con_puerto`, el derecho de envío que manda.
///
/// # Safety
/// Solo en un hijo lanzado por `lanzar_con_puerto`.
unsafe fn recibir_puerto(quien: &str) -> Result<u32, i32> {
    let (mut puertos, mut n, mut mio) = (std::ptr::null_mut::<u32>(), 0u32, 0u32);
    if mach_ports_lookup(mach_task_self_, &mut puertos, &mut n) != 0 || n < 3 || *puertos.add(2) == 0 {
        eprintln!("{quien}: sin puerto registrado");
        return Err(20);
    }
    if mach_port_allocate(mach_task_self_, 1, &mut mio) != 0 {
        return Err(21);
    }
    // COPY_SEND al padre, MAKE_SEND_ONCE para la respuesta; enviar y recibir con plazo.
    let mut m = [0u32; 64];
    m[..6].copy_from_slice(&[19 | 21 << 8, 24, *puertos.add(2), mio, 0, MSG_EVENTO]);
    let r = mach_msg(m.as_mut_ptr(), 0x113, 24, 256, mio, 10000, 0);
    if r != 0 || m[5] != MSG_EVENTO || m[6] != 1 || m[7] == 0 {
        eprintln!("{quien}: mach_msg 0x{r:x}, descriptores {}, puerto 0x{:x}", m[6], m[7]);
        return Err(22);
    }
    Ok(m[7])
}

/// El otro proceso de la prueba de eventos: hace un evento del puerto que recibe, mira su valor, lo señala y espera al padre.
fn evento_hijo(d: Id) -> i32 {
    // SAFETY: d es un MTLDevice; el puerto viene de lanzar_con_puerto.
    unsafe {
        let puerto = match recibir_puerto("evento-hijo") {
            Ok(p) => p,
            Err(c) => return c,
        };
        let ev: Id = objc::m1(d, "newSharedEventWithMachPort:", puerto);
        if ev.is_null() {
            eprintln!("evento-hijo: newSharedEventWithMachPort: nil");
            return 23;
        }
        let v: u64 = objc::m0(ev, "signaledValue");
        if v != 100 {
            eprintln!("evento-hijo: el valor heredado es {v}, no 100");
            return 24;
        }
        objc::m1::<u64, ()>(ev, "setSignaledValue:", 142);
        if objc::m2::<u64, u64, i8>(ev, "waitUntilSignaledValue:timeoutMS:", 143, 10000) == 0 { 25 } else { 0 }
    }
}

fn senalar_handle(d: Id, ruta: &str, val: u64) -> i32 {
    // SAFETY: d es un MTLDevice; NSData/NSKeyedUnarchiver de Foundation.
    unsafe {
        let data: Id = objc::m1(objc::clase("NSData"), "dataWithContentsOfFile:", objc::nsstring(ruta));
        if data.is_null() {
            eprintln!("senalar-handle: no pudo leer {ruta}");
            return 10;
        }
        let mut err: Id = std::ptr::null_mut();
        let h: Id = objc::m3(
            objc::clase("NSKeyedUnarchiver"),
            "unarchivedObjectOfClass:fromData:error:",
            objc::clase("MTLSharedEventHandle"),
            data,
            &mut err as *mut Id,
        );
        if h.is_null() {
            eprintln!("senalar-handle: unarchivedObjectOfClass nil");
            return 11;
        }
        let ev: Id = objc::m1(d, "newSharedEventWithHandle:", h);
        if ev.is_null() {
            eprintln!("senalar-handle: newSharedEventWithHandle nil");
            return 12;
        }
        objc::m1::<u64, ()>(ev, "setSignaledValue:", val);
        0
    }
}

// ---- NSXPC: el MTLSharedEventHandle viaja por una conexión NSXPC de verdad entre dos procesos ----
//
// El padre abre un NSXPCListener anónimo y pasa el puerto de su endpoint al hijo (xpc_endpoint_copy_listener_port_4sim
// y xpc_endpoint_create_mach_port_4sim, por el buzón de `lanzar_con_puerto`). El hijo se conecta y manda `hola`; el
// padre contesta por la misma conexión con `senal:valor:`, que lleva el handle del evento, y el hijo señala el evento
// con él. Es el camino que usa Apple para compartir un MTLSharedEvent entre procesos.

static XPC_HANDLE: std::sync::atomic::AtomicPtr<c_void> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
static XPC_DEV: std::sync::atomic::AtomicPtr<c_void> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
static XPC_VISTO: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static XPC_HOLAS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

extern "C" {
    fn objc_allocateProtocol(nombre: *const c_char) -> *mut c_void;
    fn objc_registerProtocol(p: *mut c_void);
    fn protocol_addMethodDescription(p: *mut c_void, s: objc::Sel, tipos: *const c_char, requerido: i8, instancia: i8);
}

/// Símbolo de cualquier biblioteca ya cargada (RTLD_DEFAULT).
unsafe fn simbolo_global(nombre: &CStr) -> *mut c_void {
    dlsym(-2isize as *mut c_void, nombre.as_ptr())
}

/// El protocolo `TahoeSenalEvento` con `hola` y `senal:valor:`. NSXPCInterface exige las firmas extendidas que solo
/// escribe clang; un protocolo hecho en tiempo de ejecución no las tiene, así que se apuntan a mano en el campo
/// `extendedMethodTypes` de protocol_t (desplazamiento 72 en 64 bits, en el orden en que se añadieron los métodos).
unsafe fn protocolo_xpc() -> *mut c_void {
    let ya = objc::objc_getProtocol(c"TahoeSenalEvento".as_ptr());
    if !ya.is_null() {
        return ya;
    }
    let p = objc_allocateProtocol(c"TahoeSenalEvento".as_ptr());
    if p.is_null() {
        return p;
    }
    protocol_addMethodDescription(p, objc::sel("hola"), c"v16@0:8".as_ptr(), 1, 1);
    protocol_addMethodDescription(p, objc::sel("senal:valor:"), c"v32@0:8@16Q24".as_ptr(), 1, 1);
    let ext = Box::leak(Box::new([
        c"v16@0:8".as_ptr(),
        c"v32@0:8@\"MTLSharedEventHandle\"16Q24".as_ptr(),
    ]));
    let tam = *(p as *const u8).add(64).cast::<u32>();
    if tam >= 80 {
        *(p as *mut u8).add(72).cast::<*const *const c_char>() = ext.as_ptr();
    } else {
        eprintln!("nsxpc: protocol_t de {tam} bytes, sin sitio para las firmas extendidas");
    }
    objc_registerProtocol(p);
    p
}

extern "C" fn xpc_hola(_y: Id, _s: objc::Sel) {
    XPC_HOLAS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    // SAFETY: se llama dentro de un mensaje NSXPC, así que hay conexión actual.
    unsafe {
        let con: Id = objc::m0(objc::clase("NSXPCConnection"), "currentConnection");
        if con.is_null() {
            eprintln!("nsxpc: hola sin conexión actual");
            return;
        }
        let prox: Id = objc::m0(con, "remoteObjectProxy");
        let h = XPC_HANDLE.load(std::sync::atomic::Ordering::SeqCst);
        objc::m2::<Id, u64, ()>(prox, "senal:valor:", h, 42);
    }
}

extern "C" fn xpc_senal(_y: Id, _s: objc::Sel, h: Id, v: u64) {
    // SAFETY: h es el MTLSharedEventHandle que decodificó NSXPC; el dispositivo se guardó antes de conectar.
    unsafe {
        let d = XPC_DEV.load(std::sync::atomic::Ordering::SeqCst);
        if h.is_null() || d.is_null() {
            eprintln!("nsxpc-hijo: senal:valor: con handle {h:?}");
            XPC_VISTO.store(1, std::sync::atomic::Ordering::SeqCst);
            return;
        }
        println!("nsxpc-hijo: llegó {} con valor {v}", objc::nombre_clase(objc::object_getClass(h)));
        let ev: Id = objc::m1(d, "newSharedEventWithHandle:", h);
        if ev.is_null() {
            eprintln!("nsxpc-hijo: newSharedEventWithHandle: nil");
            XPC_VISTO.store(2, std::sync::atomic::Ordering::SeqCst);
            return;
        }
        objc::m1::<u64, ()>(ev, "setSignaledValue:", v);
        XPC_VISTO.store(v, std::sync::atomic::Ordering::SeqCst);
    }
}

extern "C" fn xpc_aceptar(_y: Id, _s: objc::Sel, _l: Id, con: Id) -> i8 {
    // SAFETY: con es la NSXPCConnection nueva que entrega el listener.
    unsafe {
        preparar_conexion(con);
    }
    1
}

/// Interfaz, objeto exportado y proxy remoto iguales en los dos lados, y `resume`.
unsafe fn preparar_conexion(con: Id) {
    let iface: Id = objc::m1(objc::clase("NSXPCInterface"), "interfaceWithProtocol:", protocolo_xpc());
    objc::m1::<Id, ()>(con, "setExportedInterface:", iface);
    objc::m1::<Id, ()>(con, "setRemoteObjectInterface:", iface);
    objc::m1::<Id, ()>(con, "setExportedObject:", objc::m0::<Id>(objc::m0::<Id>(clase_xpc("TahoeXPCObjeto"), "alloc"), "init"));
    objc::m0::<()>(con, "resume");
}

/// Clases del objeto exportado y del delegado del listener (subclases de NSObject).
unsafe fn clase_xpc(nombre: &str) -> objc::Class {
    let c = objc::clase(nombre);
    if !c.is_null() {
        return c;
    }
    let n = std::ffi::CString::new(nombre).unwrap();
    let c = objc::objc_allocateClassPair(objc::clase("NSObject"), n.as_ptr(), 0);
    if nombre == "TahoeXPCObjeto" {
        objc::metodo(c, "hola", xpc_hola as objc::Imp, "v16@0:8");
        objc::metodo(c, "senal:valor:", xpc_senal as objc::Imp, "v32@0:8@16Q24");
        objc::class_addProtocol(c, protocolo_xpc());
    } else {
        objc::metodo(c, "listener:shouldAcceptNewConnection:", xpc_aceptar as objc::Imp, "c32@0:8@16@24");
    }
    objc::objc_registerClassPair(c);
    c
}

/// Prueba NSXPC: lanza el hijo, le pasa el endpoint del listener y espera a que señale 42 con el handle recibido.
fn nsxpc(d: Id) -> i32 {
    // SAFETY: d es un MTLDevice; Foundation (NSXPC) y libxpc vienen en la caché de dyld.
    unsafe {
        if objc::clase("NSXPCListener").is_null() {
            eprintln!("nsxpc: sin NSXPCListener");
            return 30;
        }
        let copiar = simbolo_global(c"xpc_endpoint_copy_listener_port_4sim");
        if copiar.is_null() {
            eprintln!("nsxpc: sin xpc_endpoint_copy_listener_port_4sim");
            return 31;
        }
        let copiar: unsafe extern "C" fn(Id) -> u32 = std::mem::transmute(copiar);
        let ev: Id = objc::m0(d, "newSharedEvent");
        objc::m1::<u64, ()>(ev, "setSignaledValue:", 7);
        let h: Id = objc::m0(ev, "newSharedEventHandle");
        if h.is_null() {
            eprintln!("nsxpc: newSharedEventHandle nil");
            return 32;
        }
        println!("nsxpc: handle {}", objc::nombre_clase(objc::object_getClass(h)));
        XPC_HANDLE.store(h, std::sync::atomic::Ordering::SeqCst);
        let lis: Id = objc::m0(objc::m0::<Id>(objc::clase("NSXPCListener"), "anonymousListener"), "retain");
        let del: Id = objc::m0(objc::m0::<Id>(clase_xpc("TahoeXPCDelegado"), "alloc"), "init");
        objc::m1::<Id, ()>(lis, "setDelegate:", del);
        objc::m0::<()>(lis, "resume");
        let ep: Id = objc::m0(lis, "endpoint");
        let responde = |o: Id, s: &str| objc::m1::<objc::Sel, i8>(o, "respondsToSelector:", objc::sel(s)) != 0;
        if ep.is_null() || !responde(ep, "_endpoint") {
            eprintln!("nsxpc: endpoint {ep:?} sin _endpoint");
            return 33;
        }
        let puerto = copiar(objc::m0(ep, "_endpoint"));
        println!("nsxpc: puerto del listener 0x{puerto:x}");
        let (hijo, mandado) = lanzar_con_puerto(puerto, "nsxpc-hijo");
        if !mandado {
            eprintln!("nsxpc: no se pudo pasar el puerto al hijo");
            return 34;
        }
        let ok = objc::m2::<u64, u64, i8>(ev, "waitUntilSignaledValue:timeoutMS:", 42, 15000) != 0;
        let salida = hijo.and_then(|mut h| h.wait().ok()).and_then(|s| s.code());
        let holas = XPC_HOLAS.load(std::sync::atomic::Ordering::SeqCst);
        let v: u64 = objc::m0(ev, "signaledValue");
        println!("nsxpc: holas={holas} valor={v} salida del hijo {salida:?}");
        if ok && salida == Some(0) {
            println!("nsxpc: CORRECTO (el handle viajó por NSXPC y el otro proceso señaló 42)");
            0
        } else {
            println!("nsxpc: FALLA");
            35
        }
    }
}

/// El hijo de la prueba NSXPC: rehace el endpoint con el puerto recibido, se conecta, manda `hola` y espera el handle.
fn nsxpc_hijo(d: Id) -> i32 {
    // SAFETY: d es un MTLDevice; el puerto viene de lanzar_con_puerto.
    unsafe {
        XPC_DEV.store(d, std::sync::atomic::Ordering::SeqCst);
        let puerto = match recibir_puerto("nsxpc-hijo") {
            Ok(p) => p,
            Err(c) => return c,
        };
        let crear = simbolo_global(c"xpc_endpoint_create_mach_port_4sim");
        if crear.is_null() {
            eprintln!("nsxpc-hijo: sin xpc_endpoint_create_mach_port_4sim");
            return 40;
        }
        let crear: unsafe extern "C" fn(u32) -> Id = std::mem::transmute(crear);
        let xe = crear(puerto);
        let ep: Id = objc::m0(objc::m0::<Id>(objc::clase("NSXPCListenerEndpoint"), "alloc"), "init");
        if xe.is_null() || objc::m1::<objc::Sel, i8>(ep, "respondsToSelector:", objc::sel("_setEndpoint:")) == 0 {
            eprintln!("nsxpc-hijo: endpoint xpc {xe:?}, sin _setEndpoint:");
            return 41;
        }
        objc::m1::<Id, ()>(ep, "_setEndpoint:", xe);
        let con: Id = objc::m1(objc::m0::<Id>(objc::clase("NSXPCConnection"), "alloc"), "initWithListenerEndpoint:", ep);
        preparar_conexion(con);
        objc::m0::<()>(objc::m0::<Id>(con, "remoteObjectProxy"), "hola");
        let t = std::time::Instant::now();
        while XPC_VISTO.load(std::sync::atomic::Ordering::SeqCst) == 0 && t.elapsed().as_secs() < 10 {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        match XPC_VISTO.load(std::sync::atomic::Ordering::SeqCst) {
            42 => 0,
            0 => {
                eprintln!("nsxpc-hijo: no llegó senal:valor: en 10 s");
                42
            }
            v => {
                eprintln!("nsxpc-hijo: senal:valor: falló ({v})");
                43
            }
        }
    }
}

/// Un cuadro de dos triángulos de (x0, y0) a (x1, y1) en coordenadas normalizadas de Metal (Y hacia arriba) a la
/// profundidad z, con el formato de vértice de `std_vert0_lpf` (posición float4 y color float4, paso 32). Con
/// `horario`, los dos triángulos van en sentido horario vistos con la Y hacia arriba; si no, antihorario.
fn cuadro(x0: f32, y0: f32, x1: f32, y1: f32, z: f32, horario: bool) -> Vec<f32> {
    let mut v = Vec::new();
    let tri = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| if horario { [a, c, b] } else { [a, b, c] };
    for t in [tri((x0, y0), (x1, y0), (x0, y1)), tri((x1, y0), (x1, y1), (x0, y1))] {
        for (x, y) in t {
            v.extend_from_slice(&[x, y, z, 1.0, 1.0, 1.0, 1.0, 1.0]);
        }
    }
    v
}

/// Profundidad, estarcido y cull: se limpia el color a rojo y se dibuja con `attachment_clear_frag_lpf`, que pinta
/// (0, 0, 0, 0); un píxel negro es un dibujo que pasó las pruebas y uno rojo, uno que no. Comprueba la comparación de
/// profundidad (Less) con y sin escribirla, que la profundidad se guarda entre pases (carga Load), el estarcido (se
/// escribe 1 en la mitad de arriba sin tocar el color y se dibuja con Equal 1), el sesgo de profundidad y el cull de
/// las caras de detrás con los dos sentidos.
fn profundidad(d: Id) -> i32 {
    const RUTA: &str = "/System/Library/Frameworks/QuartzCore.framework/Versions/A/Resources/default.metallib";
    const N: u64 = 64;
    let mut fallos = 0;
    let mut ver = |ok: bool, que: &str| {
        println!("  {} {que}", if ok { "ok   " } else { "FALLO" });
        if !ok {
            fallos += 1;
        }
    };
    // SAFETY: d es un MTLDevice; clases y selectores de Metal con sus firmas.
    unsafe {
        let nuevo = |c: &str| -> Id { objc::m0(objc::m0::<Id>(objc::clase(c), "alloc"), "init") };
        let mut err: Id = std::ptr::null_mut();
        let lib: Id = objc::m2(d, "newLibraryWithFile:error:", objc::nsstring(RUTA), &mut err as *mut Id);
        if lib.is_null() {
            println!("biblioteca: nil");
            return 3;
        }
        let vf: Id = objc::m1(lib, "newFunctionWithName:", objc::nsstring("std_vert0_lpf"));
        let ff: Id = objc::m1(lib, "newFunctionWithName:", objc::nsstring("attachment_clear_frag_lpf"));
        // pipeline con color BGRA8 y profundidad/estarcido Depth32Float_Stencil8 (260); `mascara` = colorWriteMask
        let pipeline = |mascara: u64| -> Id {
            let pd: Id = nuevo("MTLRenderPipelineDescriptor");
            objc::m1::<Id, ()>(pd, "setVertexFunction:", vf);
            objc::m1::<Id, ()>(pd, "setFragmentFunction:", ff);
            let ca0: Id = objc::m1(objc::m0::<Id>(pd, "colorAttachments"), "objectAtIndexedSubscript:", 0u64);
            objc::m1::<u64, ()>(ca0, "setPixelFormat:", 80);
            objc::m1::<u64, ()>(ca0, "setWriteMask:", mascara);
            objc::m1::<u64, ()>(pd, "setDepthAttachmentPixelFormat:", 260);
            objc::m1::<u64, ()>(pd, "setStencilAttachmentPixelFormat:", 260);
            let vd: Id = objc::m0(objc::clase("MTLVertexDescriptor"), "vertexDescriptor");
            let attrs: Id = objc::m0(vd, "attributes");
            for (i, f, o) in [(0u64, 31u64, 0u64), (1, 29, 0), (3, 31, 16)] {
                let a: Id = objc::m1(attrs, "objectAtIndexedSubscript:", i);
                objc::m1::<u64, ()>(a, "setFormat:", f);
                objc::m1::<u64, ()>(a, "setOffset:", o);
                objc::m1::<u64, ()>(a, "setBufferIndex:", 0);
            }
            let lo: Id = objc::m1(objc::m0::<Id>(vd, "layouts"), "objectAtIndexedSubscript:", 0u64);
            objc::m1::<u64, ()>(lo, "setStride:", 32);
            objc::m1::<Id, ()>(pd, "setVertexDescriptor:", vd);
            let mut e: Id = std::ptr::null_mut();
            let p: Id = objc::m2(d, "newRenderPipelineStateWithDescriptor:error:", pd, &mut e as *mut Id);
            if p.is_null() {
                println!("pipeline: nil ({})", objc::texto(if e.is_null() { e } else { objc::m0(e, "localizedDescription") }));
            }
            p
        };
        let p_color = pipeline(15);
        let p_sin_color = pipeline(0);
        if p_color.is_null() || p_sin_color.is_null() {
            return 4;
        }
        // estado de profundidad/estarcido: comparación, escribir y el estarcido de las dos caras (None: sin estarcido)
        let estado = |cmp: u64, escribir: bool, est: Option<(u64, u64)>| -> Id {
            let dd: Id = nuevo("MTLDepthStencilDescriptor");
            objc::m1::<u64, ()>(dd, "setDepthCompareFunction:", cmp);
            objc::m1::<i8, ()>(dd, "setDepthWriteEnabled:", escribir as i8);
            if let Some((c, pasa)) = est {
                let sd: Id = nuevo("MTLStencilDescriptor");
                objc::m1::<u64, ()>(sd, "setStencilCompareFunction:", c);
                objc::m1::<u64, ()>(sd, "setDepthStencilPassOperation:", pasa);
                objc::m1::<Id, ()>(dd, "setFrontFaceStencil:", sd);
                objc::m1::<Id, ()>(dd, "setBackFaceStencil:", sd);
            }
            objc::m1(d, "newDepthStencilStateWithDescriptor:", dd)
        };
        let td = |f: u64, uso: u64| -> Id {
            let g: unsafe extern "C" fn(Id, objc::Sel, u64, u64, u64, i8) -> Id = std::mem::transmute(objc::objc_msgSend as *const ());
            let t = g(objc::clase("MTLTextureDescriptor"), objc::sel("texture2DDescriptorWithPixelFormat:width:height:mipmapped:"), f, N, N, 0);
            objc::m1::<u64, ()>(t, "setUsage:", uso);
            t
        };
        let color: Id = objc::m1(d, "newTextureWithDescriptor:", td(80, 5));
        let dprof = td(260, 4);
        objc::m1::<u64, ()>(dprof, "setStorageMode:", 2);
        let prof: Id = objc::m1(d, "newTextureWithDescriptor:", dprof);
        if color.is_null() || prof.is_null() {
            println!("texturas: nil");
            return 5;
        }
        let mut ident = [0f32; 16];
        for i in 0..4 {
            ident[i * 4 + i] = 1.0;
        }
        let q: Id = objc::m0(d, "newCommandQueue");
        // un pase: limpia (o carga) color, profundidad y estarcido y hace los dibujos; devuelve los píxeles BGRA
        let pase = |cargar: bool, limpiar_prof: f64, dibujos: &[(Id, Id, u32, u64, u64, (f32, f32), Vec<f32>)]| -> Vec<u8> {
            let rp: Id = objc::m0(objc::clase("MTLRenderPassDescriptor"), "renderPassDescriptor");
            let a0: Id = objc::m1(objc::m0::<Id>(rp, "colorAttachments"), "objectAtIndexedSubscript:", 0u64);
            objc::m1::<Id, ()>(a0, "setTexture:", color);
            objc::m1::<u64, ()>(a0, "setLoadAction:", if cargar { 1 } else { 2 });
            objc::m1::<u64, ()>(a0, "setStoreAction:", 1);
            objc::m1::<MTLClearColor, ()>(a0, "setClearColor:", MTLClearColor { r: 1.0, g: 0.0, b: 0.0, a: 1.0 });
            let da: Id = objc::m0(rp, "depthAttachment");
            objc::m1::<Id, ()>(da, "setTexture:", prof);
            objc::m1::<u64, ()>(da, "setLoadAction:", if cargar { 1 } else { 2 });
            objc::m1::<u64, ()>(da, "setStoreAction:", 1);
            objc::m1::<f64, ()>(da, "setClearDepth:", limpiar_prof);
            let sa: Id = objc::m0(rp, "stencilAttachment");
            objc::m1::<Id, ()>(sa, "setTexture:", prof);
            objc::m1::<u64, ()>(sa, "setLoadAction:", if cargar { 1 } else { 2 });
            objc::m1::<u64, ()>(sa, "setStoreAction:", 1);
            objc::m1::<u32, ()>(sa, "setClearStencil:", 0);
            let cb: Id = objc::m0(q, "commandBuffer");
            let enc: Id = objc::m1(cb, "renderCommandEncoderWithDescriptor:", rp);
            for (p, ds, referencia, cull, sentido, (sesgo, pendiente), vs) in dibujos {
                objc::m1::<Id, ()>(enc, "setRenderPipelineState:", *p);
                objc::m1::<Id, ()>(enc, "setDepthStencilState:", *ds);
                objc::m1::<u32, ()>(enc, "setStencilReferenceValue:", *referencia);
                objc::m1::<u64, ()>(enc, "setCullMode:", *cull);
                objc::m1::<u64, ()>(enc, "setFrontFacingWinding:", *sentido);
                objc::m3::<f32, f32, f32, ()>(enc, "setDepthBias:slopeScale:clamp:", *sesgo, *pendiente, 0.0);
                objc::m3::<*const f32, u64, u64, ()>(enc, "setVertexBytes:length:atIndex:", vs.as_ptr(), (vs.len() * 4) as u64, 0);
                objc::m3::<*const f32, u64, u64, ()>(enc, "setVertexBytes:length:atIndex:", ident.as_ptr(), 64, 2);
                objc::m3::<u64, u64, u64, ()>(enc, "drawPrimitives:vertexStart:vertexCount:", 3, 0, (vs.len() / 8) as u64);
            }
            objc::m0::<()>(enc, "endEncoding");
            objc::m0::<()>(cb, "commit");
            objc::m0::<()>(cb, "waitUntilCompleted");
            if objc::m0::<u64>(cb, "status") != 4 {
                println!("  command buffer: estado {}", objc::m0::<u64>(cb, "status"));
            }
            let mut px = vec![0u8; (N * N * 4) as usize];
            let f: unsafe extern "C" fn(Id, objc::Sel, *mut u8, u64, MTLRegion, u64) = std::mem::transmute(objc::objc_msgSend as *const ());
            f(color, objc::sel("getBytes:bytesPerRow:fromRegion:mipmapLevel:"), px.as_mut_ptr(), N * 4, MTLRegion { x: 0, y: 0, z: 0, w: N, h: N, d: 1 }, 0);
            px
        };
        // ¿negro (dibujado) en el píxel (x, y) de la ventana (Y hacia abajo)?
        let negro = |px: &[u8], x: u64, y: u64| -> bool { px[((y * N + x) * 4) as usize..][..4] == [0, 0, 0, 0] };
        let rojo = |px: &[u8], x: u64, y: u64| -> bool { px[((y * N + x) * 4) as usize..][..4] == [0, 0, 255, 255] };
        let (izq, der, arriba, abajo) = ((16, 32), (48, 32), (32, 16), (32, 48));
        let menos_escribe = estado(1, true, None);
        let menos = estado(1, false, None);
        let siempre = estado(7, false, None);

        // 1. Less contra la profundidad limpia (0.5): z = 0.7 no pasa, z = 0.3 pasa
        let px = pase(false, 0.5, &[(p_color, menos, 0, 0, 0, (0.0, 0.0), cuadro(-1.0, -1.0, 0.0, 1.0, 0.7, false)), (p_color, menos, 0, 0, 0, (0.0, 0.0), cuadro(0.0, -1.0, 1.0, 1.0, 0.3, false))]);
        ver(rojo(&px, izq.0, izq.1) && negro(&px, der.0, der.1), "Less contra la profundidad limpia (izquierda z 0.7 no pasa, derecha z 0.3 pasa)");
        // 2. escribir la profundidad: primero z = 0.2 a la izquierda (escribe), luego todo a z = 0.4 con Less: solo la derecha
        let px = pase(false, 1.0, &[(p_sin_color, menos_escribe, 0, 0, 0, (0.0, 0.0), cuadro(-1.0, -1.0, 0.0, 1.0, 0.2, false)), (p_color, menos, 0, 0, 0, (0.0, 0.0), cuadro(-1.0, -1.0, 1.0, 1.0, 0.4, false))]);
        ver(rojo(&px, izq.0, izq.1) && negro(&px, der.0, der.1), "depthWriteEnabled escribe la profundidad (y writeMask 0 no toca el color)");
        // 3. sin escribir: el primero no deja rastro y el segundo pasa en todo
        let px = pase(false, 1.0, &[(p_sin_color, menos, 0, 0, 0, (0.0, 0.0), cuadro(-1.0, -1.0, 0.0, 1.0, 0.2, false)), (p_color, menos, 0, 0, 0, (0.0, 0.0), cuadro(-1.0, -1.0, 1.0, 1.0, 0.4, false))]);
        ver(negro(&px, izq.0, izq.1) && negro(&px, der.0, der.1), "sin depthWriteEnabled no se escribe la profundidad");
        // 4. la profundidad se guarda entre pases: pase que escribe z = 0.2 a la izquierda; otro que la carga
        let _ = pase(false, 1.0, &[(p_sin_color, menos_escribe, 0, 0, 0, (0.0, 0.0), cuadro(-1.0, -1.0, 0.0, 1.0, 0.2, false))]);
        let px = pase(true, 1.0, &[(p_color, menos, 0, 0, 0, (0.0, 0.0), cuadro(-1.0, -1.0, 1.0, 1.0, 0.4, false))]);
        ver(rojo(&px, izq.0, izq.1) && negro(&px, der.0, der.1), "la profundidad se guarda y se carga entre pases");
        // 5. estarcido: se escribe 1 en la mitad de arriba (sin color) y se dibuja todo con Equal 1
        let escribir_1 = estado(7, false, Some((7, 2)));
        let igual_1 = estado(7, false, Some((2, 0)));
        let px = pase(false, 1.0, &[(p_sin_color, escribir_1, 1, 0, 0, (0.0, 0.0), cuadro(-1.0, 0.0, 1.0, 1.0, 0.5, false)), (p_color, igual_1, 1, 0, 0, (0.0, 0.0), cuadro(-1.0, -1.0, 1.0, 1.0, 0.5, false))]);
        ver(negro(&px, arriba.0, arriba.1) && rojo(&px, abajo.0, abajo.1), "estarcido: Replace con referencia 1 y después Equal 1");
        // 6. la referencia cuenta: Equal 2 no pasa en ningún sitio
        let px = pase(false, 1.0, &[(p_sin_color, escribir_1, 1, 0, 0, (0.0, 0.0), cuadro(-1.0, 0.0, 1.0, 1.0, 0.5, false)), (p_color, igual_1, 2, 0, 0, (0.0, 0.0), cuadro(-1.0, -1.0, 1.0, 1.0, 0.5, false))]);
        ver(rojo(&px, arriba.0, arriba.1) && rojo(&px, abajo.0, abajo.1), "estarcido: Equal con otra referencia (2) no pasa");
        // 7. sesgo de profundidad: z = 0.5 con Less contra 0.5 no pasa; con sesgo -1000 (unidades) sí
        let px = pase(false, 0.5, &[(p_color, menos, 0, 0, 0, (0.0, 0.0), cuadro(-1.0, -1.0, 0.0, 1.0, 0.5, false)), (p_color, menos, 0, 0, 0, (-1000.0, 0.0), cuadro(0.0, -1.0, 1.0, 1.0, 0.5, false))]);
        ver(rojo(&px, izq.0, izq.1) && negro(&px, der.0, der.1), "setDepthBias: con sesgo negativo pasa");
        // 8. cull: con MTLCullModeBack (2) se descartan las caras de detrás; a la izquierda triángulos horarios (vistos
        // con la Y de Metal hacia arriba) y a la derecha antihorarios
        let mitades = |sentido: u64| -> Vec<u8> {
            pase(false, 1.0, &[(p_color, siempre, 0, 2, sentido, (0.0, 0.0), cuadro(-1.0, -1.0, 0.0, 1.0, 0.5, true)), (p_color, siempre, 0, 2, sentido, (0.0, 0.0), cuadro(0.0, -1.0, 1.0, 1.0, 0.5, false))])
        };
        let px = mitades(0);
        println!("  cull Back, sentido horario: izquierda (horarios) {}, derecha (antihorarios) {}", if negro(&px, izq.0, izq.1) { "dibujada" } else { "descartada" }, if negro(&px, der.0, der.1) { "dibujada" } else { "descartada" });
        ver(negro(&px, izq.0, izq.1) && rojo(&px, der.0, der.1), "cull Back con MTLWindingClockwise: quedan los horarios");
        let px = mitades(1);
        ver(rojo(&px, izq.0, izq.1) && negro(&px, der.0, der.1), "cull Back con MTLWindingCounterClockwise: quedan los antihorarios");
        let px = pase(false, 1.0, &[(p_color, siempre, 0, 0, 0, (0.0, 0.0), cuadro(-1.0, -1.0, 0.0, 1.0, 0.5, true)), (p_color, siempre, 0, 0, 0, (0.0, 0.0), cuadro(0.0, -1.0, 1.0, 1.0, 0.5, false))]);
        ver(negro(&px, izq.0, izq.1) && negro(&px, der.0, der.1), "sin cull se dibujan los dos sentidos");
    }
    println!("profundidad: {fallos} fallos");
    if fallos == 0 { 0 } else { 6 }
}

/// MSAA: un triángulo en diagonal (mitad de abajo a la izquierda) sobre rojo, dibujado en una textura de 4 muestras y
/// resuelto en una de una. Con MSAA de verdad, los píxeles del borde salen con valores intermedios; con una muestra,
/// no. También guardar y resolver (StoreAndMultisampleResolve) y luego cargar la multimuestra y resolver otra vez.
fn msaa(d: Id) -> i32 {
    const RUTA: &str = "/System/Library/Frameworks/QuartzCore.framework/Versions/A/Resources/default.metallib";
    const N: u64 = 64;
    let mut fallos = 0;
    let mut ver = |ok: bool, que: &str| {
        println!("  {} {que}", if ok { "ok   " } else { "FALLO" });
        if !ok {
            fallos += 1;
        }
    };
    // SAFETY: d es un MTLDevice; clases y selectores de Metal con sus firmas.
    unsafe {
        let nuevo = |c: &str| -> Id { objc::m0(objc::m0::<Id>(objc::clase(c), "alloc"), "init") };
        ver(objc::m1::<u64, i8>(d, "supportsSampleCount:", 4) != 0, "supportsSampleCount:4");
        let mut err: Id = std::ptr::null_mut();
        let lib: Id = objc::m2(d, "newLibraryWithFile:error:", objc::nsstring(RUTA), &mut err as *mut Id);
        if lib.is_null() {
            println!("biblioteca: nil");
            return 3;
        }
        let vf: Id = objc::m1(lib, "newFunctionWithName:", objc::nsstring("std_vert0_lpf"));
        let ff: Id = objc::m1(lib, "newFunctionWithName:", objc::nsstring("attachment_clear_frag_lpf"));
        let pipeline = |muestras: u64, prof_fmt: u64| -> Id {
            let pd: Id = nuevo("MTLRenderPipelineDescriptor");
            objc::m1::<Id, ()>(pd, "setVertexFunction:", vf);
            objc::m1::<Id, ()>(pd, "setFragmentFunction:", ff);
            let ca0: Id = objc::m1(objc::m0::<Id>(pd, "colorAttachments"), "objectAtIndexedSubscript:", 0u64);
            objc::m1::<u64, ()>(ca0, "setPixelFormat:", 80);
            if prof_fmt != 0 {
                objc::m1::<u64, ()>(pd, "setDepthAttachmentPixelFormat:", prof_fmt);
            }
            objc::m1::<u64, ()>(pd, "setRasterSampleCount:", muestras);
            let vd: Id = objc::m0(objc::clase("MTLVertexDescriptor"), "vertexDescriptor");
            let attrs: Id = objc::m0(vd, "attributes");
            for (i, f, o) in [(0u64, 31u64, 0u64), (1, 29, 0), (3, 31, 16)] {
                let a: Id = objc::m1(attrs, "objectAtIndexedSubscript:", i);
                objc::m1::<u64, ()>(a, "setFormat:", f);
                objc::m1::<u64, ()>(a, "setOffset:", o);
                objc::m1::<u64, ()>(a, "setBufferIndex:", 0);
            }
            let lo: Id = objc::m1(objc::m0::<Id>(vd, "layouts"), "objectAtIndexedSubscript:", 0u64);
            objc::m1::<u64, ()>(lo, "setStride:", 32);
            objc::m1::<Id, ()>(pd, "setVertexDescriptor:", vd);
            let mut e: Id = std::ptr::null_mut();
            let p: Id = objc::m2(d, "newRenderPipelineStateWithDescriptor:error:", pd, &mut e as *mut Id);
            if p.is_null() {
                println!("pipeline ({muestras} muestras): nil ({})", objc::texto(if e.is_null() { e } else { objc::m0(e, "localizedDescription") }));
            }
            p
        };
        let (p4, p1, p4d) = (pipeline(4, 0), pipeline(1, 0), pipeline(4, 252));
        if p4.is_null() || p1.is_null() || p4d.is_null() {
            return 4;
        }
        let td_fmt = |fmt: u64, tipo: u64, muestras: u64, uso: u64, privada: bool| -> Id {
            let g: unsafe extern "C" fn(Id, objc::Sel, u64, u64, u64, i8) -> Id = std::mem::transmute(objc::objc_msgSend as *const ());
            let t = g(objc::clase("MTLTextureDescriptor"), objc::sel("texture2DDescriptorWithPixelFormat:width:height:mipmapped:"), fmt, N, N, 0);
            objc::m1::<u64, ()>(t, "setTextureType:", tipo);
            objc::m1::<u64, ()>(t, "setSampleCount:", muestras);
            objc::m1::<u64, ()>(t, "setUsage:", uso);
            if privada {
                objc::m1::<u64, ()>(t, "setStorageMode:", 2);
            }
            objc::m1(d, "newTextureWithDescriptor:", t)
        };
        let td = |tipo: u64, muestras: u64, uso: u64, privada: bool| -> Id { td_fmt(80, tipo, muestras, uso, privada) };
        let ms: Id = td(4, 4, 4, true);
        let (res1, res2, simple): (Id, Id, Id) = (td(2, 1, 5, false), td(2, 1, 5, false), td(2, 1, 5, false));
        if ms.is_null() || res1.is_null() || res2.is_null() || simple.is_null() {
            println!("texturas: nil");
            return 5;
        }
        ver(objc::m0::<u64>(ms, "sampleCount") == 4 && objc::m0::<u64>(ms, "textureType") == 4, "textura 2DMultisample de 4 muestras");
        let mut ident = [0f32; 16];
        for i in 0..4 {
            ident[i * 4 + i] = 1.0;
        }
        let tri: [f32; 24] = [-1.0, -1.0, 0.5, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, -1.0, 0.5, 1.0, 1.0, 1.0, 1.0, 1.0, -1.0, 1.0, 0.5, 1.0, 1.0, 1.0, 1.0, 1.0];
        let q: Id = objc::m0(d, "newCommandQueue");
        // un pase sobre `color` (carga o limpia a rojo), con resolve opcional en `resuelto`, con o sin el triángulo
        let pase = |p: Id, color: Id, cargar: bool, guardar: u64, resuelto: Id, dibujar: bool| {
            let rp: Id = objc::m0(objc::clase("MTLRenderPassDescriptor"), "renderPassDescriptor");
            let a0: Id = objc::m1(objc::m0::<Id>(rp, "colorAttachments"), "objectAtIndexedSubscript:", 0u64);
            objc::m1::<Id, ()>(a0, "setTexture:", color);
            objc::m1::<u64, ()>(a0, "setLoadAction:", if cargar { 1 } else { 2 });
            objc::m1::<u64, ()>(a0, "setStoreAction:", guardar);
            if !resuelto.is_null() {
                objc::m1::<Id, ()>(a0, "setResolveTexture:", resuelto);
            }
            objc::m1::<MTLClearColor, ()>(a0, "setClearColor:", MTLClearColor { r: 1.0, g: 0.0, b: 0.0, a: 1.0 });
            let cb: Id = objc::m0(q, "commandBuffer");
            let enc: Id = objc::m1(cb, "renderCommandEncoderWithDescriptor:", rp);
            if dibujar {
                objc::m1::<Id, ()>(enc, "setRenderPipelineState:", p);
                objc::m3::<*const f32, u64, u64, ()>(enc, "setVertexBytes:length:atIndex:", tri.as_ptr(), 96, 0);
                objc::m3::<*const f32, u64, u64, ()>(enc, "setVertexBytes:length:atIndex:", ident.as_ptr(), 64, 2);
                objc::m3::<u64, u64, u64, ()>(enc, "drawPrimitives:vertexStart:vertexCount:", 3, 0, 3);
            }
            objc::m0::<()>(enc, "endEncoding");
            objc::m0::<()>(cb, "commit");
            objc::m0::<()>(cb, "waitUntilCompleted");
            let st: u64 = objc::m0(cb, "status");
            if st != 4 {
                println!("  command buffer: estado {st}");
            }
        };
        let leer = |t: Id| -> Vec<u8> {
            let mut px = vec![0u8; (N * N * 4) as usize];
            let f: unsafe extern "C" fn(Id, objc::Sel, *mut u8, u64, MTLRegion, u64) = std::mem::transmute(objc::objc_msgSend as *const ());
            f(t, objc::sel("getBytes:bytesPerRow:fromRegion:mipmapLevel:"), px.as_mut_ptr(), N * 4, MTLRegion { x: 0, y: 0, z: 0, w: N, h: N, d: 1 }, 0);
            px
        };
        // rojo (canal R de BGRA) de cada píxel; cuántos son intermedios (ni 0 ni 255)
        let intermedios = |px: &[u8]| -> usize { (0..(N * N) as usize).filter(|i| px[i * 4 + 2] != 0 && px[i * 4 + 2] != 255).count() };
        let r = |px: &[u8], x: u64, y: u64| px[((y * N + x) * 4 + 2) as usize];
        // 1. MultisampleResolve
        pase(p4, ms, false, 2, res1, true);
        let px1 = leer(res1);
        let n1 = intermedios(&px1);
        println!("  resuelto: rojo abajo a la izquierda {}, arriba a la derecha {}, {n1} píxeles de borde con valores intermedios", r(&px1, 8, 56), r(&px1, 56, 8));
        ver(r(&px1, 8, 56) == 0 && r(&px1, 56, 8) == 255, "MultisampleResolve: dentro negro, fuera rojo");
        ver(n1 >= 16, "MultisampleResolve: el borde en diagonal sale suavizado (valores intermedios)");
        // 2. sin MSAA no hay intermedios
        pase(p1, simple, false, 1, std::ptr::null_mut(), true);
        let ns = intermedios(&leer(simple));
        ver(ns == 0, &format!("con una muestra no hay valores intermedios ({ns})"));
        // 3. guardar y resolver, y luego cargar la multimuestra y resolver otra vez sin dibujar: lo mismo
        pase(p4, ms, false, 3, res1, true);
        let a = leer(res1);
        pase(p4, ms, true, 2, res2, false);
        let b = leer(res2);
        ver(a == b && intermedios(&b) >= 16, "StoreAndMultisampleResolve guarda la multimuestra: cargarla y resolver da lo mismo");
        // 4. resolve de profundidad MSAA (Depth32Float 4x -> 1x con Sample0).
        // Familia Apple (MTLGPUFamilyApple1 = 1001): la profundidad puede ir en Shared y getBytes la lee.
        // Si no, Shared y Managed están prohibidos: Private, y el resultado se lee con un blit a un buffer Shared.
        let apple = objc::m1::<i64, i8>(d, "supportsFamily:", 1001) != 0;
        let dms = td_fmt(252, 4, 4, 4, true);
        let dres = td_fmt(252, 2, 1, 5, !apple);
        if dms.is_null() || dres.is_null() {
            println!("texturas de profundidad: nil");
            return 5;
        }
        let dsd: Id = nuevo("MTLDepthStencilDescriptor");
        objc::m1::<u64, ()>(dsd, "setDepthCompareFunction:", 1); // Less
        objc::m1::<i8, ()>(dsd, "setDepthWriteEnabled:", 1);
        let dss: Id = objc::m1(d, "newDepthStencilStateWithDescriptor:", dsd);
        let rp: Id = objc::m0(objc::clase("MTLRenderPassDescriptor"), "renderPassDescriptor");
        let a0: Id = objc::m1(objc::m0::<Id>(rp, "colorAttachments"), "objectAtIndexedSubscript:", 0u64);
        objc::m1::<Id, ()>(a0, "setTexture:", ms);
        objc::m1::<u64, ()>(a0, "setLoadAction:", 2);
        objc::m1::<u64, ()>(a0, "setStoreAction:", 2);
        objc::m1::<Id, ()>(a0, "setResolveTexture:", res1);
        objc::m1::<MTLClearColor, ()>(a0, "setClearColor:", MTLClearColor { r: 1.0, g: 0.0, b: 0.0, a: 1.0 });
        let da: Id = objc::m0(rp, "depthAttachment");
        objc::m1::<Id, ()>(da, "setTexture:", dms);
        objc::m1::<u64, ()>(da, "setLoadAction:", 2);
        objc::m1::<f64, ()>(da, "setClearDepth:", 1.0);
        objc::m1::<u64, ()>(da, "setStoreAction:", 2); // MultisampleResolve
        objc::m1::<Id, ()>(da, "setResolveTexture:", dres);
        objc::m1::<u64, ()>(da, "setDepthResolveFilter:", 0); // Sample0
        let cb: Id = objc::m0(q, "commandBuffer");
        let enc: Id = objc::m1(cb, "renderCommandEncoderWithDescriptor:", rp);
        objc::m1::<Id, ()>(enc, "setRenderPipelineState:", p4d);
        objc::m1::<Id, ()>(enc, "setDepthStencilState:", dss);
        objc::m3::<*const f32, u64, u64, ()>(enc, "setVertexBytes:length:atIndex:", tri.as_ptr(), 96, 0);
        objc::m3::<*const f32, u64, u64, ()>(enc, "setVertexBytes:length:atIndex:", ident.as_ptr(), 64, 2);
        objc::m3::<u64, u64, u64, ()>(enc, "drawPrimitives:vertexStart:vertexCount:", 3, 0, 3);
        objc::m0::<()>(enc, "endEncoding");
        objc::m0::<()>(cb, "commit");
        objc::m0::<()>(cb, "waitUntilCompleted");
        let dbytes = if apple {
            leer(dres)
        } else {
            let nbytes = (N * N * 4) as u64;
            let buf: Id = objc::m2(d, "newBufferWithLength:options:", nbytes, 0u64);
            let cb2: Id = objc::m0(q, "commandBuffer");
            let bl: Id = objc::m0(cb2, "blitCommandEncoder");
            let copiar: unsafe extern "C" fn(Id, objc::Sel, Id, u64, u64, MTLOrigin, MTLSize, Id, u64, u64, u64) =
                std::mem::transmute(objc::objc_msgSend as *const ());
            copiar(
                bl,
                objc::sel("copyFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toBuffer:destinationOffset:destinationBytesPerRow:destinationBytesPerImage:"),
                dres,
                0,
                0,
                MTLOrigin { x: 0, y: 0, z: 0 },
                MTLSize { w: N, h: N, d: 1 },
                buf,
                0,
                N * 4,
                nbytes,
            );
            objc::m0::<()>(bl, "endEncoding");
            objc::m0::<()>(cb2, "commit");
            objc::m0::<()>(cb2, "waitUntilCompleted");
            let st: u64 = objc::m0(cb2, "status");
            if st != 4 {
                println!("  blit de profundidad: estado {st}");
            }
            let p = objc::m0::<*const u8>(buf, "contents");
            let mut px = vec![0u8; nbytes as usize];
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(p, px.as_mut_ptr(), nbytes as usize);
            }
            px
        };
        let z_en = |x: u64, y: u64| -> f32 {
            let o = ((y * N + x) * 4) as usize;
            f32::from_le_bytes([dbytes[o], dbytes[o + 1], dbytes[o + 2], dbytes[o + 3]])
        };
        let (zin, zout) = (z_en(8, 56), z_en(56, 8));
        ver((zin - 0.5).abs() < 0.05 && (zout - 1.0).abs() < 0.05, &format!("resolve de profundidad MSAA: dentro {zin:.2} (~0.5), fuera {zout:.2} (~1.0)"));
    }
    println!("msaa: {fallos} fallos");
    if fallos == 0 { 0 } else { 6 }
}


// ---- Modo `diag`: muestra los mensajes de os_log del proceso y prueba el bundle del acelerador paso a paso. ----

#[repr(C)]
struct DescGancho {
    reservado: u64,
    tam: u64,
}

#[repr(C)]
struct BloqueGancho {
    isa: *const c_void,
    banderas: i32,
    reservado: i32,
    invocar: unsafe extern "C" fn(*const BloqueGancho, u8, *mut c_void),
    desc: *const DescGancho,
}

static DESC_GANCHO: DescGancho = DescGancho { reservado: 0, tam: std::mem::size_of::<BloqueGancho>() as u64 };
static mut COPIAR_MENSAJE: usize = 0;

unsafe extern "C" fn gancho_os_log(_b: *const BloqueGancho, tipo: u8, msg: *mut c_void) {
    if COPIAR_MENSAJE == 0 || msg.is_null() {
        return;
    }
    let copiar: unsafe extern "C" fn(*mut c_void) -> *mut c_char = std::mem::transmute(COPIAR_MENSAJE);
    let t = copiar(msg);
    if !t.is_null() {
        eprintln!("os_log[{tipo:#x}]: {}", CStr::from_ptr(t).to_string_lossy());
    }
}

unsafe fn simbolo(h: *mut c_void, s: &CStr) -> *mut c_void {
    let p = dlsym(h, s.as_ptr());
    if p.is_null() {
        eprintln!("diag: falta {}", s.to_string_lossy());
    }
    p
}

unsafe fn diag() {
    let rtld_default = -2isize as *mut c_void;
    let fijar = simbolo(rtld_default, c"os_log_set_hook");
    COPIAR_MENSAJE = simbolo(rtld_default, c"os_log_copy_formatted_message") as usize;
    let global = simbolo(rtld_default, c"_NSConcreteGlobalBlock");
    if !fijar.is_null() && !global.is_null() {
        let b = Box::leak(Box::new(BloqueGancho {
            isa: global,
            banderas: 1 << 28,
            reservado: 0,
            invocar: gancho_os_log,
            desc: &DESC_GANCHO,
        }));
        let fijar: unsafe extern "C" fn(u8, *const BloqueGancho) -> *const c_void = std::mem::transmute(fijar);
        fijar(2, b);
        eprintln!("diag: gancho de os_log puesto");
    }
    let io = dlopen(c"/System/Library/Frameworks/IOKit.framework/IOKit".as_ptr(), 2);
    let coincidir = simbolo(io, c"IOServiceMatching");
    let obtener = simbolo(io, c"IOServiceGetMatchingService");
    let mut svc: u32 = 0;
    if !coincidir.is_null() && !obtener.is_null() {
        let coincidir: unsafe extern "C" fn(*const c_char) -> *mut c_void = std::mem::transmute(coincidir);
        let obtener: unsafe extern "C" fn(u32, *mut c_void) -> u32 = std::mem::transmute(obtener);
        svc = obtener(0, coincidir(c"IOAccelerator".as_ptr()));
    }
    eprintln!("diag: servicio IOAccelerator = {svc:#x}");
    for ruta in [
        c"/System/Library/Extensions/reims-graphics.bundle/Contents/MacOS/reims-graphics",
        c"/Library/GPUBundles/reims-graphics.bundle/Contents/MacOS/reims-graphics",
    ] {
        let h = dlopen(ruta.as_ptr(), 2);
        if h.is_null() {
            eprintln!("diag: dlopen {}: {}", ruta.to_string_lossy(), CStr::from_ptr(dlerror()).to_string_lossy());
        } else {
            eprintln!("diag: dlopen {}: bien", ruta.to_string_lossy());
            break;
        }
    }
    let base = objc::objc_getClass(c"IOGPUMetalDevice".as_ptr());
    let cls = objc::objc_getClass(c"RgfxMetalDevice".as_ptr());
    eprintln!("diag: IOGPUMetalDevice={base:?} RgfxMetalDevice={cls:?}");
    if cls.is_null() || svc == 0 {
        return;
    }
    let mut c = cls;
    while !c.is_null() {
        eprintln!("diag:   clase {}", objc::nombre_clase(c));
        c = objc::class_getSuperclass(c);
    }
    let o: Id = objc::m0(cls, "alloc");
    let d: Id = objc::m1(o, "initWithAcceleratorPort:", svc);
    eprintln!("diag: [RgfxMetalDevice initWithAcceleratorPort:] = {}", describir(d));
    if d.is_null() && !base.is_null() {
        let o: Id = objc::m0(base, "alloc");
        let d: Id = objc::m1(o, "initWithAcceleratorPort:", svc);
        eprintln!("diag: [IOGPUMetalDevice initWithAcceleratorPort:] = {d:?}");
    }
}
