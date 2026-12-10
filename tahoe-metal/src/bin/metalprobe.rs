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

/// Heaps y recursos: la cuenta de un heap (buffers y una textura, desplazamientos, makeAliasable, liberar), fences
/// entre dos blits, un MTLSharedEvent (señal de un command buffer, setSignaledValue:, espera, oyente) y un residency
/// set.
fn memoria(d: Id) -> i32 {
    let mut fallos = 0;
    let mut ver = |ok: bool, que: &str| {
        println!("  {} {que}", if ok { "ok   " } else { "FALLO" });
        if !ok {
            fallos += 1;
        }
    };
    // SAFETY: d es un MTLDevice; las clases de descriptores son las de Metal; firmas del protocolo.
    unsafe {
        let nuevo = |c: &str| -> Id { objc::m0(objc::m0::<Id>(objc::clase(c), "alloc"), "init") };
        let sa: MTLSizeAndAlign = objc::m2(d, "heapBufferSizeAndAlignWithLength:options:", 1000u64, 0u64);
        ver(sa == MTLSizeAndAlign { size: 1024, align: 256 }, &format!("heapBufferSizeAndAlign(1000) = {sa:?}"));
        let td: Id = nuevo("MTLTextureDescriptor");
        objc::m1::<u64, ()>(td, "setTextureType:", 2);
        objc::m1::<u64, ()>(td, "setPixelFormat:", 70);
        objc::m1::<u64, ()>(td, "setWidth:", 64);
        objc::m1::<u64, ()>(td, "setHeight:", 64);
        let st: MTLSizeAndAlign = objc::m1(d, "heapTextureSizeAndAlignWithDescriptor:", td);
        ver(st == MTLSizeAndAlign { size: 16384, align: 4096 }, &format!("heapTextureSizeAndAlign(64×64 RGBA8) = {st:?}"));

        let hd: Id = nuevo("MTLHeapDescriptor");
        objc::m1::<u64, ()>(hd, "setSize:", 65536);
        objc::m1::<u64, ()>(hd, "setStorageMode:", 0);
        let heap: Id = objc::m1(d, "newHeapWithDescriptor:", hd);
        if heap.is_null() {
            println!("newHeapWithDescriptor: nil");
            return 3;
        }
        let usado = |h: Id| -> u64 { objc::m0(h, "usedSize") };
        let b1: Id = objc::m2(heap, "newBufferWithLength:options:", 1000u64, 0u64);
        let b2: Id = objc::m2(heap, "newBufferWithLength:options:", 1000u64, 0u64);
        ver(!b1.is_null() && !b2.is_null(), "dos buffers del heap");
        ver(objc::m0::<Id>(b1, "heap") == heap, "-[buffer heap] es el heap");
        let (o1, o2): (u64, u64) = (objc::m0(b1, "heapOffset"), objc::m0(b2, "heapOffset"));
        ver(o1 == 0 && o2 == 1024, &format!("heapOffset {o1} y {o2}"));
        ver(usado(heap) == 2048, &format!("usedSize {}", usado(heap)));
        let disp: u64 = objc::m1(heap, "maxAvailableSizeWithAlignment:", 256u64);
        ver(disp == 65536 - 2048, &format!("maxAvailableSizeWithAlignment: {disp}"));
        let tex: Id = objc::m1(heap, "newTextureWithDescriptor:", td);
        let otex: u64 = if tex.is_null() { 1 } else { objc::m0(tex, "heapOffset") };
        ver(!tex.is_null() && otex == 4096 && objc::m0::<Id>(tex, "heap") == heap, &format!("textura del heap en {otex}"));
        ver(usado(heap) == 2048 + 16384, &format!("usedSize con la textura {}", usado(heap)));
        let b4: Id = objc::m2(heap, "newBufferWithLength:options:", 100u64, 0u64);
        let antes = usado(heap);
        objc::m0::<()>(b4, "release");
        ver(antes - usado(heap) == 256, &format!("soltar un buffer libera 256 ({} -> {})", antes, usado(heap)));
        let libre: Id = objc::m2(d, "newBufferWithLength:options:", 1000u64, 0u64);
        ver(objc::m0::<Id>(libre, "heap").is_null(), "un buffer del dispositivo no tiene heap");
        let asignado: u64 = objc::m0(d, "currentAllocatedSize");
        ver(asignado > 0, &format!("currentAllocatedSize {asignado}"));

        // fence entre dos blits: b1 -> b2 y luego b2 -> libre
        let datos = objc::m0::<*mut u8>(b1, "contents");
        for i in 0..1000 {
            *datos.add(i) = (i * 7 % 251) as u8;
        }
        let fence: Id = objc::m0(d, "newFence");
        ver(!fence.is_null(), "newFence");
        objc::m1::<Id, ()>(fence, "setLabel:", objc::nsstring("valla"));
        let cola: Id = objc::m0(d, "newCommandQueue");
        let ev: Id = objc::m0(d, "newSharedEvent");
        ver(!ev.is_null(), "newSharedEvent");
        let copiar: unsafe extern "C" fn(Id, objc::Sel, Id, u64, Id, u64, u64) = std::mem::transmute(objc::objc_msgSend as *const ());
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
        ver(objc::m0::<u64>(cb3, "status") == 4, "encodeWaitForEvent: con el valor ya puesto");

        // makeAliasable
        objc::m0::<()>(b2, "makeAliasable");
        ver(objc::m0::<i8>(b2, "isAliasable") != 0 && usado(heap) == 1024 + 16384, &format!("makeAliasable libera su sitio ({})", usado(heap)));

        // residency set
        let rd: Id = nuevo("MTLResidencySetDescriptor");
        let mut err: Id = std::ptr::null_mut();
        let rs: Id = objc::m2(d, "newResidencySetWithDescriptor:error:", rd, &mut err as *mut Id);
        ver(!rs.is_null(), "newResidencySetWithDescriptor:error:");
        if !rs.is_null() {
            objc::m1::<Id, ()>(rs, "addAllocation:", libre);
            objc::m1::<Id, ()>(rs, "addAllocation:", heap);
            ver(objc::m0::<u64>(rs, "allocationCount") == 2 && objc::m1::<Id, i8>(rs, "containsAllocation:", heap) != 0, "addAllocation: (2)");
            objc::m0::<()>(rs, "commit");
            let tam: u64 = objc::m0(rs, "allocatedSize");
            ver(tam >= 65536 + 4096, &format!("allocatedSize tras commit {tam}"));
            objc::m1::<Id, ()>(cola, "addResidencySet:", rs);
            let cb4: Id = objc::m0(cola, "commandBuffer");
            objc::m1::<Id, ()>(cb4, "useResidencySet:", rs);
            objc::m0::<()>(cb4, "commit");
            ver(objc::m0::<u64>(cb4, "status") == 4, "command buffer con residency set");
            let todas: Id = objc::m0(rs, "allAllocations");
            ver(objc::m0::<u64>(todas, "count") == 2, "allAllocations");
            objc::m0::<()>(rs, "removeAllAllocations");
            ver(objc::m0::<u64>(rs, "allocationCount") == 0, "removeAllAllocations");
            objc::m1::<Id, ()>(cola, "removeResidencySet:", rs);
        }
    }
    println!("memoria: {}", if fallos == 0 { "CORRECTO".to_string() } else { format!("{fallos} fallos") });
    if fallos == 0 { 0 } else { 6 }
}
