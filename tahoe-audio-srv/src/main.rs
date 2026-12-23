//! Servidor de audio en el anfitrión Linux para `TahoeAudio.driver` (CoreAudio HAL).
//!
//! Recibe audio PCM f32le de macOS por un socket Unix (`/dev/shm/tahoe-audio-<uid>.sock`) y lo envía a
//! PipeWire (`pw-cat`), PulseAudio (`pacat`), ALSA (`aplay`) o a un archivo WAV (`--wav`) para pruebas
//! sin pantalla o en CI. Es la parte de audio de la capa de compatibilidad, así que corre todo el tiempo
//! que macOS suena; reemplaza a `tools/tahoe_audio_srv.py` con el mismo comportamiento.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::{Duration, Instant};

const AYUDA: &str = "\
uso: tahoe-audio-srv [-h] [--backend {auto,pipewire,pulse,alsa,wav,null}] [--wav WAV] [--stats] sock

Servidor de audio en el anfitrion Linux para TahoeAudio.driver (CoreAudio HAL).

Recibe audio PCM f32le de macOS por un socket Unix (/dev/shm/tahoe-audio-<uid>.sock) y lo envia a
PipeWire (`pw-cat`), PulseAudio (`pacat`), ALSA (`aplay`) o a un archivo WAV (--wav) para pruebas
headless / CI.

argumentos:
  sock                  Ruta del socket Unix (p. ej. /dev/shm/tahoe-audio-1000.sock)

opciones:
  -h, --help            Mostrar esta ayuda y salir
  --backend {auto,pipewire,pulse,alsa,wav,null}
  --wav WAV             Guardar la salida recibida en un archivo WAV (PCM16)
  --stats               Imprimir estadisticas de muestras y energia RMS
";

const BACKENDS: [&str; 6] = ["auto", "pipewire", "pulse", "alsa", "wav", "null"];

#[derive(Debug, PartialEq)]
struct Args {
    sock: PathBuf,
    backend: String,
    wav: Option<PathBuf>,
    stats: bool,
}

/// Lee los argumentos como el `argparse` del servidor en Python. `Err` lleva el mensaje y el código de salida.
fn leer_args(v: &[String]) -> Result<Args, (String, i32)> {
    let uso = "uso: tahoe-audio-srv [-h] [--backend {auto,pipewire,pulse,alsa,wav,null}] [--wav WAV] [--stats] sock";
    let mut sock = None;
    let mut backend = "auto".to_string();
    let mut wav = None;
    let mut stats = false;
    let mut i = 0;
    while i < v.len() {
        let a = v[i].as_str();
        let (clave, pegado) = match a.split_once('=') {
            Some((k, val)) if k.starts_with("--") => (k, Some(val.to_string())),
            _ => (a, None),
        };
        match clave {
            "-h" | "--help" => return Err((AYUDA.to_string(), 0)),
            "--stats" => stats = true,
            "--backend" | "--wav" => {
                let val = match pegado {
                    Some(x) => x,
                    None => {
                        i += 1;
                        match v.get(i) {
                            Some(x) => x.clone(),
                            None => return Err((format!("{uso}\ntahoe-audio-srv: error: el argumento {clave}: falta un valor"), 2)),
                        }
                    }
                };
                if clave == "--backend" {
                    if !BACKENDS.contains(&val.as_str()) {
                        return Err((format!("{uso}\ntahoe-audio-srv: error: el argumento --backend: opcion invalida: '{val}'"), 2));
                    }
                    backend = val;
                } else {
                    wav = Some(PathBuf::from(val));
                }
            }
            _ if a.starts_with('-') && a.len() > 1 => {
                return Err((format!("{uso}\ntahoe-audio-srv: error: argumento desconocido: {a}"), 2));
            }
            _ => {
                if sock.is_some() {
                    return Err((format!("{uso}\ntahoe-audio-srv: error: argumento de mas: {a}"), 2));
                }
                sock = Some(PathBuf::from(a));
            }
        }
        i += 1;
    }
    match sock {
        Some(sock) => Ok(Args { sock, backend, wav, stats }),
        None => Err((format!("{uso}\ntahoe-audio-srv: error: falta el argumento: sock"), 2)),
    }
}

fn en_path(prog: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else { return false };
    std::env::split_paths(&path).any(|d| {
        fs::metadata(d.join(prog)).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
    })
}

fn env_no_vacia(k: &str) -> bool {
    std::env::var_os(k).is_some_and(|v| !v.is_empty())
}

fn detectar_backend(pedido: &str) -> String {
    if pedido != "auto" {
        return pedido.to_string();
    }
    if en_path("pw-cat") && (env_no_vacia("PIPEWIRE_RUNTIME_DIR") || env_no_vacia("XDG_RUNTIME_DIR")) {
        return "pipewire".into();
    }
    if en_path("pacat") && (env_no_vacia("PULSE_SERVER") || env_no_vacia("XDG_RUNTIME_DIR")) {
        return "pulse".into();
    }
    if en_path("aplay") {
        return "alsa".into();
    }
    "null".into()
}

fn abrir_reproductor(backend: &str, rate: u32, canales: u16) -> Option<Child> {
    let (prog, args): (&str, Vec<String>) = match backend {
        "pipewire" => (
            "pw-cat",
            vec!["--playback".into(), "--raw".into(), "--format".into(), "f32".into(), "--rate".into(), rate.to_string(),
                 "--channels".into(), canales.to_string(), "-".into()],
        ),
        "pulse" => (
            "pacat",
            vec!["--playback".into(), "--raw".into(), "--format=float32le".into(), format!("--rate={rate}"),
                 format!("--channels={canales}")],
        ),
        "alsa" => (
            "aplay",
            vec!["-q".into(), "-f".into(), "S16_LE".into(), "-r".into(), rate.to_string(), "-c".into(), canales.to_string(),
                 "-t".into(), "raw".into(), "-".into()],
        ),
        _ => return None,
    };
    Command::new(prog).args(args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok()
}

/// f32 little-endian a PCM16 little-endian: trunca hacia cero y satura como `int(v * 32767.0)` en Python.
fn f32_a_s16(datos: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(datos.len() / 2);
    for c in datos.chunks_exact(4) {
        let v = f32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f64;
        let s = ((v * 32767.0) as i64).clamp(-32768, 32767) as i16;
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// Cabecera de 16 bytes del driver: "TAUD", rate u32, canales u16, bits u16, flags u32.
fn leer_cabecera(h: &[u8]) -> Option<(u32, u16)> {
    if h.len() < 16 || &h[..4] != b"TAUD" {
        return None;
    }
    let rate = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
    let canales = u16::from_le_bytes([h[8], h[9]]);
    let bits = u16::from_le_bytes([h[10], h[11]]);
    if rate == 0 || canales == 0 || bits != 32 {
        return None;
    }
    Some((rate, canales))
}

/// Archivo WAV PCM16 como el módulo `wave` de Python: cabecera de 44 bytes que se corrige al cerrar.
struct Wav {
    f: File,
    canales: u16,
    rate: u32,
    datos: u32,
}

impl Wav {
    fn crear(ruta: &Path, canales: u16, rate: u32) -> io::Result<Wav> {
        let mut w = Wav { f: File::create(ruta)?, canales, rate, datos: 0 };
        w.cabecera()?;
        Ok(w)
    }

    fn cabecera(&mut self) -> io::Result<()> {
        let bloque = self.canales as u32 * 2;
        let mut h = Vec::with_capacity(44);
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(36 + self.datos).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&self.canales.to_le_bytes());
        h.extend_from_slice(&self.rate.to_le_bytes());
        h.extend_from_slice(&(self.rate * bloque).to_le_bytes());
        h.extend_from_slice(&(bloque as u16).to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&self.datos.to_le_bytes());
        self.f.seek(SeekFrom::Start(0))?;
        self.f.write_all(&h)?;
        self.f.seek(SeekFrom::End(0))?;
        Ok(())
    }

    fn escribir(&mut self, pcm16: &[u8]) -> io::Result<()> {
        self.f.write_all(pcm16)?;
        self.datos = self.datos.wrapping_add(pcm16.len() as u32);
        Ok(())
    }

    fn cerrar(mut self) -> io::Result<()> {
        self.cabecera()?;
        self.f.flush()
    }
}

#[derive(Default, Debug, PartialEq)]
struct Estadisticas {
    tramas: u64,
    no_silencio: u64,
    suma_cuadrados: f64,
    pico: f64,
}

impl Estadisticas {
    fn sumar(&mut self, pcm: &[u8], canales: usize) {
        let vals: Vec<f64> =
            pcm.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f64).collect();
        self.tramas += (vals.len() / canales) as u64;
        for t in vals.chunks_exact(canales) {
            let pico_t = t.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            if pico_t > 1e-5 {
                self.no_silencio += 1;
            }
            if pico_t > self.pico {
                self.pico = pico_t;
            }
            for v in t {
                self.suma_cuadrados += v * v;
            }
        }
    }

    /// Igual que el Python: divide entre tramas * 2 aunque haya otro número de canales.
    fn linea(&self) -> String {
        let rms = (self.suma_cuadrados / (self.tramas * 2).max(1) as f64).sqrt();
        format!(
            "TAHOE_AUDIO_STATS frames={} nonzero_frames={} peak={:.4} rms={:.4}",
            self.tramas, self.no_silencio, self.pico, rms
        )
    }
}

static CORRIENDO: AtomicBool = AtomicBool::new(true);
static FD_SERVIDOR: AtomicI32 = AtomicI32::new(-1);
static FD_CONEXION: AtomicI32 = AtomicI32::new(-1);

extern "C" {
    fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
    fn shutdown(fd: i32, how: i32) -> i32;
}
const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;
const SHUT_RDWR: i32 = 2;

/// SIGTERM/SIGINT: deja de aceptar y despierta al `accept`/`recv` que esté esperando.
extern "C" fn al_parar(_: i32) {
    CORRIENDO.store(false, Ordering::SeqCst);
    for fd in [FD_SERVIDOR.load(Ordering::SeqCst), FD_CONEXION.load(Ordering::SeqCst)] {
        if fd >= 0 {
            // SAFETY: `shutdown` es seguro dentro de un manejador de señales; un fd ya cerrado solo da error.
            unsafe { shutdown(fd, SHUT_RDWR) };
        }
    }
}

fn leer_exacto(c: &mut UnixStream, n: usize) -> Vec<u8> {
    let mut buf = vec![0u8; n];
    let mut lleno = 0;
    while lleno < n {
        match c.read(&mut buf[lleno..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => lleno += k,
        }
    }
    buf.truncate(lleno);
    buf
}

fn cerrar_reproductor(mut p: Child) {
    drop(p.stdin.take());
    let fin = Instant::now() + Duration::from_secs(2);
    loop {
        match p.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) if Instant::now() < fin => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = p.kill();
                let _ = p.wait();
                return;
            }
        }
    }
}

/// Atiende una conexión del driver hasta que la cierre.
fn atender(conn: &mut UnixStream, backend: &str, args: &Args, wav: &mut Option<Wav>, est: &mut Estadisticas) {
    let Some((rate, canales)) = leer_cabecera(&leer_exacto(conn, 16)) else { return };
    if let (Some(ruta), None) = (&args.wav, &wav) {
        match Wav::crear(ruta, canales, rate) {
            Ok(w) => *wav = Some(w),
            Err(e) => eprintln!("tahoe-audio-srv: no puedo crear {}: {e}", ruta.display()),
        }
    }
    let mut jugador = if matches!(backend, "pipewire" | "pulse" | "alsa") {
        abrir_reproductor(backend, rate, canales)
    } else {
        None
    };
    let bytes_trama = canales as usize * 4;
    let mut resto: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; 16384];
    while CORRIENDO.load(Ordering::SeqCst) {
        let n = match conn.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        resto.extend_from_slice(&buf[..n]);
        let usable = (resto.len() / bytes_trama) * bytes_trama;
        if usable == 0 {
            continue;
        }
        let pcm: Vec<u8> = resto.drain(..usable).collect();
        if let Some(p) = jugador.as_mut() {
            let r = match p.stdin.as_mut() {
                Some(si) => {
                    let r = if backend == "alsa" { si.write_all(&f32_a_s16(&pcm)) } else { si.write_all(&pcm) };
                    r.and_then(|_| si.flush())
                }
                None => Ok(()),
            };
            if let Err(e) = r {
                if e.kind() == io::ErrorKind::BrokenPipe {
                    if let Some(p) = jugador.take() {
                        cerrar_reproductor(p);
                    }
                }
            }
        }
        if let Some(w) = wav.as_mut() {
            let _ = w.escribir(&f32_a_s16(&pcm));
        }
        if args.stats {
            est.sumar(&pcm, canales as usize);
        }
    }
    if let Some(p) = jugador {
        cerrar_reproductor(p);
    }
}

fn servir(args: &Args) -> io::Result<()> {
    let backend =
        if args.wav.is_some() && args.backend == "auto" { "wav".to_string() } else { detectar_backend(&args.backend) };
    if args.sock.exists() || fs::symlink_metadata(&args.sock).is_ok() {
        fs::remove_file(&args.sock)?;
    }
    let srv = UnixListener::bind(&args.sock)?;
    fs::set_permissions(&args.sock, fs::Permissions::from_mode(0o666))?;
    FD_SERVIDOR.store(srv.as_raw_fd(), Ordering::SeqCst);
    // SAFETY: `al_parar` solo usa operaciones seguras dentro de un manejador de señales.
    unsafe {
        signal(SIGTERM, al_parar);
        signal(SIGINT, al_parar);
    }
    let mut wav = None;
    let mut est = Estadisticas::default();
    while CORRIENDO.load(Ordering::SeqCst) {
        let mut conn = match srv.accept() {
            Ok((c, _)) => c,
            Err(e) if e.kind() == io::ErrorKind::Interrupted && CORRIENDO.load(Ordering::SeqCst) => continue,
            Err(_) => break,
        };
        FD_CONEXION.store(conn.as_raw_fd(), Ordering::SeqCst);
        atender(&mut conn, &backend, args, &mut wav, &mut est);
        FD_CONEXION.store(-1, Ordering::SeqCst);
    }
    FD_SERVIDOR.store(-1, Ordering::SeqCst);
    if let Some(w) = wav {
        let _ = w.cerrar();
    }
    let _ = fs::remove_file(&args.sock);
    if args.stats {
        println!("{}", est.linea());
        let _ = io::stdout().flush();
    }
    Ok(())
}

fn main() {
    let v: Vec<String> = std::env::args().skip(1).collect();
    let args = match leer_args(&v) {
        Ok(a) => a,
        Err((msg, 0)) => {
            print!("{msg}");
            return;
        }
        Err((msg, cod)) => {
            eprintln!("{msg}");
            std::process::exit(cod);
        }
    };
    if let Err(e) = servir(&args) {
        eprintln!("tahoe-audio-srv: {}: {e}", args.sock.display());
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn argumentos_como_el_python() {
        let a = leer_args(&s(&["/tmp/x.sock", "--wav", "o.wav", "--stats"])).unwrap();
        assert_eq!(a, Args { sock: "/tmp/x.sock".into(), backend: "auto".into(), wav: Some("o.wav".into()), stats: true });
        assert_eq!(leer_args(&s(&["--backend=pulse", "s"])).unwrap().backend, "pulse");
        assert_eq!(leer_args(&s(&["-h"])).unwrap_err().1, 0);
        assert_eq!(leer_args(&s(&["--backend", "otro", "s"])).unwrap_err().1, 2);
        assert_eq!(leer_args(&s(&[])).unwrap_err().1, 2);
    }

    #[test]
    fn cabecera_del_driver() {
        let mut h = b"TAUD".to_vec();
        h.extend_from_slice(&48000u32.to_le_bytes());
        h.extend_from_slice(&2u16.to_le_bytes());
        h.extend_from_slice(&32u16.to_le_bytes());
        h.extend_from_slice(&1u32.to_le_bytes());
        assert_eq!(leer_cabecera(&h), Some((48000, 2)));
        h[10] = 16;
        assert_eq!(leer_cabecera(&h), None);
        assert_eq!(leer_cabecera(b"NADA"), None);
    }

    #[test]
    fn conversion_a_16_bits() {
        let mut d = Vec::new();
        for v in [0.0f32, 0.5, -0.5, 1.0, -1.0, 2.0, -2.0, 0.99999] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        let o: Vec<i16> = f32_a_s16(&d).chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(o, vec![0, 16383, -16383, 32767, -32767, 32767, -32768, 32766]);
    }

    #[test]
    fn estadisticas_y_wav() {
        let mut d = Vec::new();
        for v in [0.5f32, -0.25, 0.0, 0.0] {
            d.extend_from_slice(&v.to_le_bytes());
        }
        let mut e = Estadisticas::default();
        e.sumar(&d, 2);
        assert_eq!(e.linea(), "TAHOE_AUDIO_STATS frames=2 nonzero_frames=1 peak=0.5000 rms=0.2795");
        let ruta = std::env::temp_dir().join(format!("tahoe-audio-srv-{}.wav", std::process::id()));
        let mut w = Wav::crear(&ruta, 2, 48000).unwrap();
        w.escribir(&f32_a_s16(&d)).unwrap();
        w.cerrar().unwrap();
        let b = fs::read(&ruta).unwrap();
        let _ = fs::remove_file(&ruta);
        assert_eq!(b.len(), 44 + 8);
        assert_eq!(&b[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes([b[4], b[5], b[6], b[7]]), 36 + 8);
        assert_eq!(u32::from_le_bytes([b[40], b[41], b[42], b[43]]), 8);
    }
}
