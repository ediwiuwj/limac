# 2026-12-24 · Cursor (CPU): superficies en disco, Brave desde su web, dmg sin montar

Comprobaciones en Cursor (Linux x86_64, sin GPU), no en Colab.

## Cambios en Metal
- 5dddca9: con /dev/shm menor de 4 GB, las IOSurface van a `/var/tmp/tahoe-surf-<uid>`
  (`TAHOE_SURF_DIR`, propagada a los hijos y limpiada por `macos-shell.sh` y `clean.sh`).
  Arranque completo: /dev/shm al 1 %, 0 "Unable to make memory port".
- 8b9a824: `tools/dmg_extraer.py` lee UDIF (zlib, bzip2, LZMA) y HFS+/HFSX con decmpfs
  (zlib, LZVN), enlaces duros y simbólicos. `hdiutil attach` en LiMac devuelve
  "Operación no admitida", así que es la vía para instalar apps en .dmg.
- 5f70160: `thread_selfusage` (bsd 482) para `CLOCK_THREAD_CPUTIME_ID`, y
  `mach_vm_region` devuelve `max_protection = VM_PROT_ALL` en regiones privadas como XNU
  (Chromium no podía desproteger la zona de malloc: "Invalid max_protection 1").
- `cargo test --lib`: 221 pasadas.

## Brave
- Descargado dentro del invitado con curl desde laptop-updates.brave.com (371 MB);
  hdiutil verifica las sumas CRC32.
- `dmg_extraer.py ... ~/lm/macos/Applications --solo "Brave Browser.app"`: 30 s,
  914 carpetas, 1 052 archivos, 15 enlaces, 929 MB, binario universal x86_64+arm64.
- Antes de 5f70160 el proceso principal moría con SIGTRAP. Después sigue vivo, registra
  las notificaciones y lanza ayudantes, pero el proceso de GPU y el servicio de red
  mueren con SIGTRAP al empezar y no aparece ventana (también con `--no-sandbox`).

## Pendiente
- Causa de las caídas de los ayudantes de Chromium.
- Transparencias (Liquid Glass) en CPU; video del fondo (YUV 10 bits).

## Noche (comprobado en Cursor, modo CPU)

- `3f661be`: `hw.target` y `hw.product` con sus números de XNU (`CTL_HW` 26 y 27). Los ayudantes de Brave pedían
  `hw.product` por número y recibían ENOENT justo antes de abortar. Tras el arreglo, los procesos de gráficos y red
  siguen vivos en el primer arranque de Brave.
- El hilo principal de Brave se quedaba esperando una respuesta XPC de `AuthenticationServicesAgent`, que salía con 1
  porque su sandbox no podía iniciarse (`substring ... 54` en `contacts.sb`): faltaba la carpeta `T/` del usuario.
- `a324f3e`: las carpetas `/var/folders/XX/YYYY…` (y su contenido) son, para macOS, del UID cifrado en su nombre
  (`nucleo/src/propietarios.rs`, prueba nueva; 222 pruebas). `53c4a65`: `fstatat` también aplica ese dueño, y
  `tools/macos-shell.sh` crea `T/` y `C/` de cada usuario al arrancar, porque `dirhelper` no se relanza a pedido tras
  salir por inactividad.
- Comprobado: `getconf DARWIN_USER_TEMP_DIR` como `prueba` devuelve ahora `/var/folders/nk/…/T/` (antes, error de E/S).
- Pendiente: Brave abre y se cierra (el navegador mata a su proceso de red y luego muere con SIGTRAP); al relanzarlo,
  launchd cerró la sesión gráfica (pantalla gris). `gamepolicyd` sigue abortando (su usuario aún no tiene carpeta).
  Transparencias: en modo CPU no hay Metal, y el desenfoque de Liquid Glass lo hace la GPU; la vía es Metal sobre
  lavapipe (Vulkan por CPU).
