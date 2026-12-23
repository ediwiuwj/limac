# Pendientes

Lista de trabajo del macOS 26 completo sobre tahoe-run, en orden de prioridad. Se actualiza al cerrar o abrir tareas.

**Estado documentado de la rama experimental: 13 de diciembre de 2026.** Al integrarla en `main`, hay que volver a ejecutar las pruebas antes de considerar verificados estos avances.

## Por dónde seguir
1. **Metal 3 / rama `metal` (siguiente hito tras cerrar Issue `#17`)**: el escritorio Aqua completo de macOS 26.7.3 (`25G342`) ya quedó validado bajo `TAHOE_METAL` en Colab (`llvmpipe`): fondo Lake Tahoe HD (`Wall=51.0`), Dock Liquid Glass (`Dock=62.8`) con **19/19 íconos a color nítidos** (incluido App Store con su «A» blanca Liquid Glass tras implementar `MTLTextureSwizzleChannels`) + Descargas + Papelera, barra de menús izquierda (`L_br=889`) y derecha (`R_br=539`, Wi-Fi/Batería/Centro de control/Reloj), los 7 procesos gráficos vivos, `0` diálogos, `abortos_graficos=0`, `0` selectores sin implementar, `0` errores en `tahoe-gpu`, `nucleo` `196/196`, `tahoe-gpu` `14/14`, `spirv-val` QuartzCore `164/164` y SkyLight `31/31`, `pbcopy`/`pbpaste` OK, `shm_fugas` `0.0 MB`. Quedan pendientes para la rama `metal`:
   - Los 16 shaders con `air.imageblock`, arreglos dinámicos dentro de argument buffers anidados, funciones visibles que escriban memoria, lectura de texturas `texture2d_ms` desde shaders y validación en GPU Vulkan física.
2. **`screencapture` nativo en sesión gráfica (`ScreenCaptureKit`/TCC)**: en la sesión `gui/501` ya llegan al escritorio `Dock`, `Finder`, `SystemUIServer` y `WallpaperAgent` con `pbcopy`/`pbpaste` operativo, pero `screencapture -x` devuelve `could not create image from display` en sesión desatendida; queda diagnosticar el permiso TCC / superficie de captura.
3. **`diskutil list` en la Recovery** se cuelga a veces (mucho menos tras arreglar los hilos de cola): mirar con
   `tools/diag/discos.sh`.


## Hecho recientemente
- **Cuelgue raro de `ruby` al salir (23 dic 2026, validado en Cursor):**
  - Causa: `__pthread_canceled(0)` (`bsd 333`, `proc_ffi.rs`) respondía al revés que XNU: devolvía `0` sin cancelación pendiente. libsystem_kernel lo consulta cuando una llamada cancelable vuelve con `EINTR` y, si recibe `0`, hace `pthread_exit`. Cuando el `SIGVTALRM` del hilo temporizador de ruby cortaba una llamada del hilo principal, éste salía solo y el proceso quedaba vivo (líder zombi) con el temporizador en `poll` infinito.
  - Arreglo: `0` sólo con cancelación pendiente (y la consume); si no, `EINVAL`, como XNU.
  - Además `__pthread_kill` (`bsd 328`) resolvía el puerto destino sólo con `kobjs`, donde no está el del hilo principal (`0x203`), y la señal caía en el hilo que la mandaba; ahora consulta primero el registro local de hilos (`thread_reg_tid_por_puerto`, `main_ffi.rs`).
  - Resultado con 3 `ruby -e 1` en paralelo (6 rondas por arranque): antes 2 a 4 de 18 colgados por arranque (de 9 a 12 de 18 con sólo el arreglo de `__pthread_kill`); ahora **0 de 72** en 4 arranques. `cargo test --lib` 214/214. Log: `tools/colab/logs/metal_cursor_ruby_cancel.out`.
- **Swizzle de texturas Metal (`MTLTextureSwizzleChannels`, 19/19 íconos del Dock en `TAHOE_METAL`, 13 dic 2026):**
  - Implementada la lectura de `MTLTextureDescriptor.swizzle`, el getter `-[TahoeMTLTexture swizzle]` y `newTextureViewWithPixelFormat:textureType:levels:slices:swizzle:` (con composición de swizzle heredado) en `tahoe-metal/src/render.rs`, enviados de forma retrocompatible en `tipo::TEXTURA` y `tipo::TEXTURA_VISTA`.
  - Generalizado `swizzle_componentes` + `Motor::aplicar_swizzle` / `vista_textura` en `tahoe-gpu/src/{formatos.rs,motor.rs,servir.rs}` (unificando `A8Unorm` y swizzles arbitrarios como `RG8Unorm` luminancia+alfa `(R, R, R, G)`).
  - Resuelto el lavado celeste que ocultaba la «A» blanca del ícono de App Store (MAE CPU vs Metal bajó de `25.55` a `1.44`); validado de extremo a punta en arranque limpio de macOS 26.7.3 (`25G342`) bajo `TAHOE_METAL` (`19/19` íconos Liquid Glass nítidos, `Wall=51.0`, `Dock=62.8`, `L_br=889`, `R_br=539`, `0` errores, `0` abortos gráficos, `0.0 MB` fugas `/dev/shm`; capturas añadidas en `docs/capturas/2026-12-13-*`).
- **Sesión gráfica completa hasta el Escritorio (`loginwindow` → `Dock` y `Finder`, Issue `#14`, validado en Colab en macOS 26.7.3 `25G342`):**
  - **9 correcciones en `tahoe-run/nucleo` (`185/185` pruebas unitarias en `0,30 s`, 0 avisos nuevos):** `LOCAL_SOCK` empaquetando `(puerto, fd)` con limpieza en fork (`port.rs`/`port_ffi.rs`), `mach_vm_deallocate_trap(size == 0)` (`main_ffi.rs`), limpieza de variables heredadas `TAHOE_SP*`/`TAHOE_CRED=`/`TAHOE_REG=`/`TAHOE_SIGMASK=` y `PSPA_SPECIAL = 0` (`proc_ffi.rs`), protección contra salida prematura de `wq_main` (`runningboardd` sin `SIGSEGV`, `proc_ffi.rs`), separación de `ruid`/`rgid` en `audit_token_t`/`Mslot`/`Emisor` (`cred_ffi.rs`, `port.rs`, `mach_recepcion.rs`, `mach_ffi.rs`, `kqueue_ffi.rs`), reapertura de `SES_FD` al fijarse `TAHOE_PORTS_OWNER` (`auditon(A_GETSINFO_ADDR)` en `launchd`, `cred_ffi.rs`), ampliación de tablas compartidas (`MAXRMAP/MAXSP: 8192`, `RMAP_SIZE: 64 GiB`, `MAXKOBJ/MAXMER: 8192`, `MAXPROC/MAXEXECW: 2048`) con recuperación de `rmaps` muertos, `CS_OPS_VALIDATION_CATEGORY` (`csops(17)`, `cs.rs`/`cs_ffi.rs`: elimina 515 abortos `CodeSignatureError` de `secinit` y `UserAccountUpdater` sale `0`) y `__mac_syscall("Sandbox", 5/6)` (`sandbox_formatear_token` en `fs.rs`/`fs_ffi.rs`: elimina 118 abortos `invalid container extension` y 47 caídas de `WallpaperAgent`).
  - **Preconfiguración sin MiniBuddy (`tools/preconfigurar.py`):** escribe `~/Library/Preferences/com.apple.SetupAssistant.plist`, `.AppleDiagnosticsSetupDone` y `~/.skipbuddy` para entrar directo al escritorio en el primer login.
  - **Validación en vivo en macOS 26.7.3 (`25G342`) en modo CPU:** login HID (`tahoe123`) → sesión `gui/501` Aqua (`111` servicios activos, `bringup time = 5340 ms`) con **`WindowServer`**, **`loginwindow`**, **`Dock`**, **`Finder`**, **`SystemUIServer`** y **`WallpaperAgent`** vivos simultáneamente dibujando barra de menús, fondo degradado azul y Dock Liquid Glass completo (`1280×800`, PNG `74 330` bytes), `pbcopy`/`pbpaste` OK (`rc=0`), `Language Chooser` (`MainMenu.nib`) verificado intacto y `0` fugas en `/dev/shm`.
  - **Selectores `tahoe-metal` y traductor `tahoe-gpu` (`TAHOE_METAL` en 26.7.3 completo):** añadidos `newFunctionWithDescriptor:error:`, `newHeapWithDescriptor:`, `allocatedSize`, `getGPUPriority`, `getBackgroundGPUPriority`, `setPurgeableState:`, `supportsSampleCount:`, `setVertexBufferOffset:atIndex:`, `setFragmentBufferOffset:atIndex:`, `memoryBarrierWithScope:afterStages:beforeStages:`, `setResponsibleProcess:`, `newLinearTextureWithDescriptor:offset:bytesPerRow:bytesPerImage:` y `heap` (`0` selectores `sin implementar` en `tahoe-metal.log`), además de `TV::PtrSel`, `air.point_coord` y `Select` de samplers en `tahoe-gpu` (`0` abortos `Metal failed to build render pipeline` en `WindowServer`, `0` fugas `/dev/shm`; ver [`validacion_escritorio.out`](../tools/colab/logs/validacion_escritorio.out)).
- **Sistema y SDK de puentes Linux ↔ macOS (`TAHOE_OVERLAYS`, `tahoe-bridge/`, `tools/tahoe_bridge_srv.py`, `tools/nuevo-puente.py`, `limac bridge`):**
  - Overlays genéricos `TAHOE_OVERLAYS="ruta_guest=ruta_host[:...]"` en `tahoe-run/nucleo` (`fs.rs`, `fs_ffi.rs`, `proc_ffi.rs`): inyectan cualquier binario Mach-O, `.bundle` o `.driver` en macOS sin modificar la imagen ni recompilar el emulador, con entradas sintéticas en `getdirentries64` y `getattrlistbulk`.
  - SDK invitado 100 % Rust `no_std` y CLI Mach-O `/usr/local/bin/limac-bridge` (`tahoe-bridge/`, 21 KB compilados en 0,32 s sin Xcode/SDK), servidor Linux extensible `tools/tahoe_bridge_srv.py` (**portapapeles** Wayland/X11 ↔ macOS, **`open` → `xdg-open`** traduciendo `/Volumes/Linux`, **`notify-send`**, **`info`** y plugins Python en `~/.config/limac/bridges/*.py`), generador `tools/nuevo-puente.py` (`--tipo cli|plugin|hal|bundle`) y subcomando `limac bridge status|build|new|serve`.
  - Validado en vivo en Colab sobre macOS 26.6.2 (`25G83`) con `limac-bridge`, `eco-demo` (binario Mach-O generado con `nuevo-puente.py`) y `MiBundle.bundle`, tanto directo como bajo `--launchd`, con `--sin-puente` y `0` fugas en `/dev/shm` ([`validacion_puentes.out`](../tools/colab/logs/validacion_puentes.out)).
- **Cierre al 100 % de la shell de macOS 26 (4 flecos finales, Issue `#16`, validado en Colab en macOS 26.7.3 `25G342`):**
  - **Audio real CoreAudio → Linux (`tahoe-audio/` + `tahoe-audio-srv`):** driver CoreAudio HAL `AudioServerPlugIn` 100 % Rust `no_std` (`TahoeAudio.driver`, compilado en Linux sin Xcode/SDK con `tahoe-audio/libSystem.tbd`), overlay `TAHOE_AUDIO` + entrada sintética `/Library/Audio/Plug-Ins/HAL/TahoeAudio.driver` en `fs.rs`/`fs_ffi.rs`, servidor Linux con autodetección `pw-cat` (PipeWire) → `pacat` (PulseAudio) → `aplay` (ALSA) y modo `--wav --stats`. Correcciones XNU necesarias: MIG `4900..=4903` (`memory_entry.defs`), `vm_alloc(size == 0)` (`KERN_SUCCESS`), `thread_policy_get`/`set` (`THREAD_STANDARD_POLICY` vs `THREAD_TIME_CONSTRAINT_POLICY` para `IsIOThread`), semáforos Mach compartidos entre procesos en `/dev/shm/tahoe.<owner>.sem` con recuperación de ranuras huérfanas al morir la tarea (`sem_ffi.rs`), y alias de sub-entradas compartidas `mach_make_memory_entry_64` mediante enlaces duros tmpfs + desplazamiento de páginas en `Sport` (`mach_puerto.rs`, `iokit.rs`, `port_ffi.rs`, `mach_ffi.rs`). `system_profiler SPAudioDataType` muestra **Tahoe Linux Audio** (`Default Output Device: Yes`, `48000 Hz`, 2 canales); `afplay Glass.aiff` + `Ping.aiff` (`rc=0`) producen audio PCM real no silencioso (`221 760` tramas, `123 435` no silenciosas, `peak=0.2965`, `rms=0.0190`).
  - **Portapapeles nativo (`pbcopy` / `pbpaste`):** `tools/macos-shell.sh --launchd` registra automáticamente `/System/Library/LaunchAgents/com.apple.pboard.plist` con `launchctl bootstrap system`; verificado en vivo con ASCII y UTF-8 (`LiMac 26 portapapeles OK ñáéíóú`, `rc=0`).
  - **Trampas anidadas POSIX (`trap_cruzado`):** añadidos `trap_cruzado_zsh` y `trap_cruzado_dash` a `tools/probar-shell.py` y `tools/diag/bateria.sh` (`25/26 aprobados`: `/bin/zsh` y `/bin/dash` devuelven `OK(n=11)`, `rc=0`; solo `/bin/bash` mantiene el bug upstream documentado de Apple Bash 3.2.57).
  - **Utilidades CLI de nicho y syscalls BSD extra:** verificadas en vivo con `rc=0` y 0 caídas `zprint`, `vpnd -h`, `snmptrapd -h`, `kextutil -h`, `kmutil --help` y `kill.d -h` (`necp_open`/`necp_session_*` ya activos en `net_ffi.rs`); añadidas `bsd 65 msync`, `bsd 218 openat_dprotected_np` y `bsd 485 guarded_write_np`. Batería completa `bateria.sh` (`modo=completo`): `fallos=0`, `shell_survey.sh` `78/82 OK` (`0` colgadas, `0` señales en 2/2 pasadas), `WindowServer` `35.1 → 35.1 MB` y `0` fugas en `/dev/shm` ([`validacion_shell_100.out`](../tools/colab/logs/validacion_shell_100.out)).
- **Comandos CLI puntuales (`top`, `iostat`, `screen`, `login`, `textutil`, Perl/Kerberos/Java) validados en Colab en macOS 26.7.3 (`25G342`):**
  - `top`: implementado MIG `3235` (`mach_port_space_basic_info` con conteo real de puertos por PID), MIG `3421` (`task_policy_get`), `task_info` sabores `7` y `21`, corregido `phys_footprint` en `TASK_VM_INFO` (`+144`) y `bsd_proc_info` `call == 9` (`PROC_INFO_CALL_PIDRUSAGE` con `bufsz == 0` y tamaños XNU `V0..V6`), y corregida la contabilidad por hilo en `thread_info` (`/proc/<htid>/task/<htid>/stat`) y `TASK_BASIC_INFO` (hilos terminados): `MEM`, `#PORTS`, `%CPU`, `TIME` y `POWER` reales con `0` basura y `0` avisos `sin implementar`.
  - `iostat`: eliminada la notificación Mach inicial espuria (`id=53`) en `IOServiceAddMatchingNotification`, corrigiendo el despertar prematuro de `CFRunLoopRunInMode` a los 0,5 ms; `iostat -w 1 -c 4` espacia las 4 muestras exactamente cada `1,000 s` sin líneas `0 0 0`.
  - Comprobados sin caídas en macOS 26.7.3: `screen` (`-v`, `< /dev/null`, `-ls` en PTY), `login` (`login:` en PTY y `< /dev/null`), `textutil` (con y sin `launchd`), `kgetcred`, `json_xs5.34`, `package-stash-conflicts`, `net-snmp-create-v3-user`, `java`/`javac` (`Unable to locate a Java Runtime.`, `rc=1`) y `bateria.sh` en `modo=completo` con `fallos=0`, `shell_survey.sh` `78/82 OK` (`0` colgadas, `0` señales en 2/2 pasadas) y `0` fugas `/dev/shm` ([`validacion_cli_comandos.out`](../tools/colab/logs/validacion_cli_comandos.out)).
- **Estabilidad y velocidad bajo `launchd` (Issue `#15` cerrado, validado en Colab en macOS 26.7.3 `25G342`):**
  - `GuardiaCerrojo::esperar_hasta` sobre futex real en `wq_main` y `wl_owner_poll` (elimina el `nanosleep(20 ms)` en cada trabajo de cola), `WQ_MAX_HILOS` de `48` a `128`, cierre de la carrera de propietario en `wl_watch`/`wq_run_job` (`0` caídas `Invalid wlh state` en `opendirectoryd`).
  - Puertos Mach y tabla `Shold` en O(1) (`port_free_head`, `sh_bucket`/`sh_next`/`sh_free_head`, barrido de conjuntos en `destroy_locked` solo cuando `is_set != 0`, `make_wake_socket` fuera de `shm->lk`, `dn_hw`/`so_hw` y registros de depuración fuera de la ruta caliente).
  - `fcntl` `F_PREALLOCATE` (42), `F_SETSIZE` (43), `F_RDADVISE` (44), `F_SETCONFINED` (95) y `F_GETCONFINED` (96) + `task_info` sabores `22`/`23` (`TASK_VM_INFO[_PURGEABLE]`) y `25` (`TASK_WAIT_STATE_INFO`): **0** `.plist` de 0 bytes en `/Library/Preferences` y **5/5** arranques en frío con `diskutil list`/`apfs` en **0–1 s**, `systemkeychain` en **0–1 s** y `bateria.sh` `fallos=0` ([`validacion_estabilidad_launchd.out`](../tools/colab/logs/validacion_estabilidad_launchd.out)).
- **Syscall indirecta (número 0)**, como `unix_syscall64` de XNU: se implementó el despacho por `rdi` con argumentos desde `rsi`. La prueba documentada desde Perl comprueba llamadas válidas, `ENOSYS` y un caso de seis argumentos; falta verificar el reboot completo de `launchd` y los argumentos 7–8.
- **Carga del anfitrión**: se observaron arranques fallidos con espera de E/S muy alta; la presión de memoria/disco es una hipótesis, no una causa demostrada.
- **Teclado y ratón.** En macOS el sistema de eventos HID vive en WindowServer, que busca en IOKit los servicios con
  `HIDServiceSupport`. tahoe-run publica un teclado y un puntero (IOHIDEventDriver) con su IOHIDEventServiceUserClient:
  la cola de eventos es un IODataQueue compartido y cada evento un IOHIDSystemQueueElement (formatos de IOHIDFamily,
  y la disposición de teclado, puntero y rueda medida en IOKit.framework). tahoe-view manda las teclas (por posición
  física: la distribución la pone macOS), la posición absoluta del ratón, los botones y la rueda por
  `/dev/shm/tahoe-input-<id>`; `tools/diag/entrada.py` hace lo mismo desde la terminal para probar.
- **Pantalla de inicio de sesión visible.** Tres arreglos: (1) los hilos de cola encolaban dos trabajos para un solo
  hilo libre, y si el primero se bloqueaba llamando al propio proceso el segundo no salía nunca (configd se quedaba sin
  responder y con él diskarbitrationd, StorageKit, diskutil y SecurityAgent); (2) la respuesta del núcleo emulado en
  `mach_msg2` iba en 1 KB de pila e `io_connect_method` devuelve hasta 4 KB: SecurityAgent desbordaba la pila y moría
  (loginwindow salía detrás: «AuthorizationRef doesn't have a username»); (3) métodos de IOSurface que CoreVideo repetía
  sin fin al fallar (SetValue 9, SetPurgeable 0x14, SetBulkAttachments 0x1b, SetCoreVideoBridgedKeys 0x39, 0x2b).
  Diagnóstico nuevo: un SIGABRT del propio tahoe-run deja la pila del emulador en el registro (`addr2line`).
- LaunchServices (lsd) ya guarda su base de datos: antes no podía («could not write out system content database») y en
  cada arranque volvía a registrar todas las apps (de 5 a 30 minutos de espera, y la pantalla de inicio llegaba cuando
  quería). Causas: `fgetattrlist` estaba con el número de `fsetattrlist`, `setattrlist` rechazaba la clase de protección
  y las ACL, y faltaban `access_extended` y `quotactl`. Quedan en la copia de macOS unos 200 temporales viejos
  (`…/com.apple.LaunchServices.dv/*(xxxx~).csstore`, 1,3 GB) de cuando fallaba: se pueden borrar.
- La pantalla no está «offline»: los mensajes «Setting offline display» de CoreDisplay son del orden de arranque; con
  puntos de ruptura (BRKP) se ve que IOFBUpdateConnectState la da por conectada y MPInitScreen la pone online.
- Aviso MACH_NOTIFY_NO_SENDERS al soltar el último derecho de envío (antes solo al morir el proceso): se cuentan los urefs
  de cada proceso, también los del receptor. WindowServer libera así las vallas de CoreAnimation (de ~85 plazos agotados
  a 5 en 25 minutos). Trazas nuevas en msh.sh: NS=1 y SR='<procesos>'.
- WindowServer ya no se cae y dibuja: devolvía 0 como puerto en `MACH_RCV_LARGE_IDENTITY` (CoreAnimation reintentaba en
  el puerto 0 y abortaba), faltaba `mach_port_extract_right` (loginwindow, SecurityAgent y cualquier app abortaban al
  mostrar su primera ventana: «Assertion failed: (scheduled)»), y la tabla de puertos de todo el sistema (8192) se llenaba
  a los pocos minutos de arrancar la parte gráfica (ahora 32768, recorriendo solo lo usado).
- Camino hasta la ventana de inicio de sesión: loginwindow ya no intenta lanzar el Asistente de configuración
  (`/.resolve/<opciones>/ruta`, la sintaxis de XNU con la que el Asistente mira `.AppleSetupDone`, no se entendía),
  `proc_listpids` implementado, `ptrace(PT_DENY_ATTACH)` aceptado (SecurityAgent salía con «Unable to deny attach»),
  las propiedades que se escriben en IOKit se guardan (IOFBConfig: CoreDisplay ya elige el modo 1280×800), el
  framebuffer se llama IONDRVFramebuffer (con «Intel» en el nombre CoreDisplay usaba IOPresentment desde el arranque),
  entradas de memoria nuevas (`MAP_MEM_NAMED_CREATE`, la memoria compartida de HID) y `TAHOE_BOOTARGS` para los
  argumentos de arranque.
- loginwindow ya no se cae al terminar de arrancar: un puerto podía estar en 8 conjuntos como mucho y loginwindow (un modo
  de runloop por cada cosa que espera) necesitaba más; abortaba con «Unable to insert wake up port into port set» y
  WindowServer se cerraba con él, en bucle. Ahora 32. Con eso WindowServer y loginwindow aguantan 15 minutos seguidos.
  Nueva herramienta: `tools/diag/pantalla.sh` (arranca, guarda la pantalla cada N s y dice qué programas gráficos viven).
- /dev/shm ya no se llena: las entradas de memoria (`mach_make_memory_entry`) se borran cuando nadie tiene ya derechos
  de envío, como en XNU. lsd crea una de 1,5 MB por cada cliente que pide su base de datos y en ~2 min llenaba /dev/shm
  (2,3 GB): launchd moría por SIGBUS y con él todo el macOS (también el «WindowServer no está vivo» de algunas pruebas).
  Ahora /dev/shm se queda en ~360 MB. Con ello coreaudiod arranca y `say` funciona: `say -v ?` da 68 voces, `say -o`
  crea el AIFF y `say hola` termina (sin sonido: falta la tarjeta de sonido, ver «Teclado, ratón y sonido»).
- Llavero del sistema: «System unlock is working». Faltaban los firmlinks (`/usr/share/firmlinks`): en un Mac
  `/Library` del sistema y `/System/Volumes/Data/Library` son la misma carpeta, no un enlace; securityd veía un enlace
  y convertía el llavero en una copia `-db` que SystemKey no abría. Con ello el Kerberos local (LKDC) se configura y
  digest-service sale bien en vez de relanzarse.
- `diskutil apfs list` da las capacidades (tamaño, usado, libre y lo que consume cada volumen): cliente de
  AppleAPFSContainer (selector 8: diccionario por nombre BSD, el contenedor con size/used/reserve y cada volumen con
  fs_used/fs_reserve/fs_quota; selector 9: rol de cada volumen).
- `system_profiler` termina: un puerto Mach puede estar en varios conjuntos a la vez (CFRunLoop lo necesita; sin ello
  NSTask no se enteraba de que csrutil había terminado).
- Memoria: el TLS estático de tahoe-run (~830 KB que glibc pone a cero en cada hilo, unos 2 GB en el macOS completo) baja
  a 40 KB, y `madvise(MADV_FREE*)` devuelve de verdad la memoria. A mitad del arranque: 2,9 GB usados en vez de 4,6 GB.
  `diskutil list` responde: la primera vez tras arrancar espera ~1 min a que lsd limpie su base de datos (registra de
  nuevo los paquetes «requeridos», como en un Mac; aquí va lento porque el disco del PC es mecánico), luego 0,2 s.
- Listado de carpetas con `NSFileManager`/`CFURLEnumerator` (todo macOS): `getattrlist` marcaba siempre `ATTR_CMN_ERROR`
  en los atributos devueltos, y CoreServices lo toma por «esta entrada falló» → `ENOTDIR`; además `getattrlistbulk` no
  admitía los comunes extendidos (`REALDEVID`, `EXT_FLAGS`). Con ello `init_featureflags` ve las 500 listas de
  `/System/Library/FeatureFlags/Domain`: 3328 funciones activas (antes 124) y locationd ya no se cae («key cannot be nil»:
  con `CoreLocation/cl_pula` apagada, el userName de cada cliente salía vacío). Efecto secundario: órdenes que antes
  terminaban sin hacer nada ahora hacen el trabajo real y se pasan del plazo del inventario (`say -v ?` encuentra las
  voces y espera a coreaudiod, que se queda cargando sus complementos de audio): el inventario corto baja de ~61 a ~58.
- `log show`: la segunda vez tarda ~5 s (antes 20–27 s); `kern.bootsessionuuid` distinto en cada arranque y
  `proc_info` extendido con los argumentos en su sitio. `lwp-request` no se cuelga (25 s en frío, sale 255 como en un Mac).
- `thread_policy_get`, grupo de procesos en `posix_spawn` (`POSIX_SPAWN_SETPGROUP`), `fcntl F_GETSIGSINFO`, buzón de
  EndpointSecurity válido.
- `bless --info` funciona (encuentra el Preboot del contenedor y lee sus datos de bless: sin carpeta bendecida) y
  `bless --info --getBoot` da `/dev/disk1s1`.
- Llaveros: `security create-keychain`, `add-generic-password`, `list-keychains`... funcionan (securityd daba EINVAL
  al preguntar por la sesión de auditoría del cliente, que no estaba registrada) y apsd ya guarda su llavero.
  `csops` da el estado de firma real (CS_VALID, binario de plataforma de Apple...): securityd valida a sus clientes y
  `shortcuts` ya no se cae con «Assertion failed: (platformBinary)».
- EndpointSecurity mínimo: el servicio EndpointSecurityDriver y su cliente (sin eventos); xprotectd ya no se relanza en
  bucle.
- Arranque: `IODeviceTree:/efi/platform` (libimage4 abortaba sin él: kmutil, una tarea temprana, y cryptexd se caían con
  «failed to get platform node»); ahora salen ~90 programas en los 10 primeros segundos (antes 1–3). La frecuencia del
  TSC se mide una vez (antes 30 ms de espera activa en cada proceso).
- Discos del macOS completo: `diskutil list` muestra Macintosh HD, Macintosh HD - Data y Preboot (antes «macOS Base
  System»), con sus roles; `diskutil info /System/Volumes/Data` y `.../Preboot` encuentran su volumen (getattrlist
  describe el volumen de cada ruta y reconoce sus puntos de montaje).
- `setitimer`/`getitimer`: `alarm()` no avisaba nunca (perl -e 'alarm N', plazos de muchos programas).
- Caída «BUG IN LIBDISPATCH: Invalid wlh state» (opendirectoryd, softwareupdated, PerfPowerServices, notifyd...): un hilo
  de workloop llegaba con una petición que libdispatch ya había retirado. Ahora se comprueba en el punto de no retorno
  (3 de 5 arranques con caída antes; 1 de 15 después). Con ello `id eduardo` funciona (uid 501, staff, admin).
- Preconfiguración como en las empresas (`tools/preconfigurar.sh`): usuario administrador, idioma y región, sin Asistente
  de configuración; reversible con `deshacer`.
- Identidad del equipo con `macserial` (`tools/smbios.sh`): modelo, placa, número de serie, MLB, UUID y ROM en IOKit,
  `hw.model`/`hw.target` y NVRAM. Los datos viven fuera del repositorio (`~/.config/tahoe-run/smbios.json`).
- Shell interactiva: ya no se congela (SIGTTOU/SIGTTIN/SIGTSTP ignoradas también en Linux).
- Bootstrap: la shell ya no hereda un puerto nulo si se une antes de que launchd lo registre (era la causa de que
  `launchctl`, `defaults`, `diskutil`... fallaran en la mitad de los arranques).
- Estadísticas del núcleo: `vm_stat`, `memory_pressure`, `iostat`, `uptime` y `top` funcionan.
- `sigreturn`, `getrusage`, `pselect`, `faccessat`.
- Tablas compartidas: fuga de puertos (PORT_DESTROYED sin destino), fileports de procesos muertos, NOTE_EXEC a 1024,
  recolector sin tope, puertos de hilo que soltaba `top`.

## Pendiente

1. **Velocidad y esperas (resuelto en su mayor parte en macOS 26.7.3; quedan ajustes menores)**:
   - Tras pasar `wq_main` a futex real, `port_create`/`destroy_locked`/`Shold` a O(1) y `F_PREALLOCATE`, en macOS 26.7.3 completo `diskutil list`, `diskutil apfs list`, `systemkeychain` e `id root` responden en **0–1 s** en 5/5 arranques en frío consecutivos y `zero_plists=0` en `/Library/Preferences`.
   - Queda por optimizar, si hiciera falta en discos lentos: `say -v ?` en el primer minuto tras arrancar (espera a `coreaudiod`/`lsd`) y el tiempo de arranque inicial de `logd` (`firehose_send_register`) y servicios secundarios (`cryptexd`, `diskmanagementstartup`, `triald_system`, `cloudd`).
2. **Caídas**:
   - `shortcuts`: ya no se cae; ahora dice «Couldn’t communicate with a helper application».
   - Resueltos y verificados sin caídas en macOS 26.7.3: `screen`, `login`, `kgetcred`, `json_xs5.34`, `net-snmp-create-v3-user`, `package-stash-conflicts`, `java`, `javac`, `zprint`, `vpnd -h`, `snmptrapd -h`, `kextutil -h`, `kmutil --help`, `kill.d -h`.
3. **Repetir el inventario completo** (`tools/inventario_total.sh`, 1167 programas) con todo lo arreglado
   (antes: 615 responden, 190 fallos del emulador).
4. **Pantalla y escritorio (resuelto en modo CPU, Issue `#14`)**: `WindowServer`, `loginwindow`, `Dock`, `Finder`, `SystemUIServer` y `WallpaperAgent` ya llegan al escritorio completo de macOS 26.7.3 (`1280×800`, barra de menús + Dock Liquid Glass + fondo, `111` servicios activos en `gui/501`); `Language Chooser` (`MainMenu.nib`) verificado intacto en 26.7.3. Falta replicar el render completo del escritorio también en modo `TAHOE_METAL` (punto 5.5).
5. **Metal 2 sobre Vulkan (Rust)**. La GPU del PC (Intel HD 4400, Haswell, Vulkan 1.2 de Mesa `hasvk`) **alcanza para
   Metal 2 como lo tenían los Mac con Intel**: `tahoe-gpu informe` da 18 requisitos nativos, 8 emulables en el
   traductor de shaders (half, enteros de 64 y 16 bits, punteros, SIMD-group, texturas read_write...) y 4 que faltan,
   de hardware o poco usados (texturas de 16384, argument buffers tier 2 —los Mac con Intel solo tienen tier 1—,
   escritura en buffers desde vertex shaders y raster order groups). Un driver Vulkan propio no daría lo que no tiene
   el hardware, así que **no se toca el driver del sistema**: lo que falte se emula en Rust en nuestro lado.
   Los cinco pasos, todo en Rust:
   1. **Traductor AIR → SPIR-V** (`tahoe-gpu/src/air`): hecho. Lector de bitcode, intérprete de referencia, SCCP,
      control de flujo estructurado («Beyond Relooper»; la máquina de estados queda para CFG irreducibles), texturas de
      todas las formas, atómicas, SIMD-group y quad (con shuffles: la GPU no tiene aritmética de subgrupos), bfloat16.
      QuartzCore: 156/156 válidos con spirv-val (las 24 restantes son de GPU de Apple: imageblocks, render_target).
      Banco GPU contra CPU (`tahoe-gpu probar`): en una muestra de 339 kernels de macOS, 169 dan lo mismo en la GPU y
      en el intérprete. Punteros en memoria: los recursos de argument buffers ya van, también en arreglos con índice dinámico. Las tablas de funciones visibles también (solo con funciones sin efectos). Falta: imageblocks.
   2. **macOS ve una GPU Metal**: hecho. Con `TAHOE_METAL`, tahoe-run publica un IOAccelerator con
      `MetalPluginName` y lleva `/System/Library/Extensions/TahoeMetal.bundle` a nuestro bundle;
      `MTLCreateSystemDefaultDevice()` devuelve `TahoeMTLDevice` «Tahoe GPU (Intel(R) HD Graphics 4400)». Canal:
      socket Unix con el servidor de GPU (`tahoe-gpu servir`, el único proceso con Vulkan) y memoria compartida en
      `/dev/shm` (buffers e IOSurfaces).
   3. **Driver Metal** (`tahoe-metal`, ver su LEEME): cómputo y render de punta a punta dentro de macOS (`metalprobe
      computo` y `metalprobe render`: un kernel de un metallib del sistema llena un buffer, y un triángulo con shaders
      de QuartzCore sale CORRECTO en la HD 4400). Hecho: buffers, bibliotecas, function constants (interceptando
      MTLFunctionConstantValues), pipelines de cómputo y de render con vertex descriptor y mezcla, texturas (normales y
      sobre IOSurface), samplers, encoders de cómputo, blit y render. `registryID` es el ID en IOKit del IOAccelerator
      (CoreDisplay busca el dispositivo con `MTLCopyDeviceForRegistryID`). Traza de depuración: con
      `/private/var/tmp/tahoe-metal.traza`, libobjc apunta en `/tmp/msgSends-<pid>` cada par clase/selector que usa el
      proceso (90 s). Los shaders de WindowServer y CoreDisplay ya se traducen: SkyLight 28/31 (faltan los 3 «InPlace»,
      que leen el color de destino, `air.render_target`) y CoreDisplay 4/4.
   4. **WindowServer/CoreAnimation por la GPU (`IOPresentment`)**: **hecho** (Issue #13). Con `TAHOE_METAL`,
      `tahoe-run` expone `AppleIntelFramebuffer` (sin `useIOP=0`), `AppleGraphicsDeviceControl` (`0x1`, `0x980`,
      `0x921`, `0x711`, `0x10`), `GPUWrangler` (`0xa0000001/2/4` con el `registryID` de `TahoeAccelerator` en
      `e[0x220..0x228]`), `IOAccelDisplayPipe` (tipo 4, selectores `0, 1, 2, 3, 4, 8, 9`, `MIG 2866` y notificaciones
      Mach asíncronas de finalización) y `present_iosurface_to_fb` hacia `/dev/shm/tahoe-fb-*` (`FbHdr.seq`).
      En `tahoe-metal`/`tahoe-gpu` se añadieron `_deviceWrapper`, retención de recursos en `CommandBuffer`,
      `limpiar_error` en salidas `NSError**`, `commitAndWaitUntilSubmitted`, `newBufferWithBytesNoCopy:...`,
      `newTiledTextureWithDescriptor:offset:bytesPerRow:` y `orden::COPIA_BUF_TEX`. Validado en macOS 26.6.2
      (`25G83`) con `WindowServer` componiendo fotogramas RGB reales en Vulkan (`llvmpipe`, `FbHdr.seq=8`, 180
      colores RGB únicos, 0 selectores `sin implementar`, `metalprobe render` `RC=0`, fallback CPU `useIOP=0`
      intacto y 0 fugas en `/dev/shm`; ver `tools/colab/logs/validacion_iopresentment.out`).
   5. **Metal 2 completo (Issue `#17`, hecho y validado en Colab el 12 dic 2026, `a447d09`)**: validado de extremo a punta en macOS 26.7.3 (`25G342`) bajo `TAHOE_METAL` (`llvmpipe`, corridas `r193` y `r194`): `tahoe-run/nucleo` `196/196`, `tahoe-gpu` `13/13`, `spirv-val` QuartzCore `164/164` y SkyLight `31/31`, `metalprobe` cómputo/render `rc=0`, escritorio completo sin `kickstart` ni diálogos (`Wall=51.0`, `Dock=63.4` con 18/19 íconos Liquid Glass nítidos + Descargas + Papelera, barra izquierda `L_br=889` y derecha `R_br=556`, 6 procesos vivos, `abortos_graficos=0`, `0` selectores sin implementar, `0` errores en `tahoe-gpu`, `shm_fugas` `0.0 MB`). Quedan para la futura rama `metal`: las 3 barras blancas de la **"A"** en el ícono de **App Store**, los 16 shaders `air.imageblock`, `texture2d_ms` en shaders y pruebas en GPU física.
6. **Utilidades de sesión gráfica**: la sesión Aqua `gui/501` y `pbcopy`/`pbpaste` ya funcionan (`rc=0`); `screencapture -x` devuelve `could not create image from display` en sesión desatendida de macOS 26 (TCC / `ScreenCaptureKit`; `tools/diag/captura.py` captura el framebuffer completo sin error). Queda diagnosticar `screencapture` nativo y automatización UI de `osascript`.
7. **Servicios secundarios que aún se relanzan**: mobileassetd, softwareupdate, cryptexd, diskmanagementstartup, triald_system, cupsd (los `.plist` de `/Library/Preferences` ya se guardan completos tras implementar `fcntl F_PREALLOCATE`).
8. **Sonido (salida resuelta, Issue `#16`)**: `tahoe-audio` (`TahoeAudio.driver`) + `tahoe-audio-srv` ya entregan audio real de `coreaudiod` (`afplay`, AudioQueue, etc.) a PipeWire/PulseAudio/ALSA/WAV en Linux (48 kHz estéreo Float32). Opcional a futuro: entrada de micrófono (`SCOPE_INPUT`).
9. **Detalles**:
    - `top` (`MEM`, `#PORTS`, `%CPU`, `TIME`, `POWER`), `iostat`, `necp_open`, `zprint` y utilidades CLI heredadas (`vpnd`, `snmptrapd`, `kextutil`, `kmutil`, `kill.d`): resueltos y validados en macOS 26.7.3.
10. **Baja prioridad**: soporte de carga real de kexts (no aplicable en Linux); el puente de portapapeles Linux ↔ macOS ya está disponible vía `limac-bridge clip get|set` y el SDK `tahoe-bridge/`.
11. **PR #9** (orden de la pausa y lo que venga después): fusionar en `main` cuando se quiera.
12. **Para lo último** (funciona, son detalles):
    - `diskutil apfs list`: los volúmenes Data y Preboot dicen 0 B consumidos (comparten el disco de Linux).
    - `diskutil list`: cada volumen sale con el tamaño del contenedor (63,1 GB).
    - `diskutil list` y `system_profiler` tardan la primera vez tras arrancar (~1 min) mientras lsd limpia su base de datos.
