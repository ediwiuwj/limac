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
