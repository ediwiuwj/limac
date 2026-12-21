# Trabajo en Tahoe on Linux

Ver también [`AGENTS.md`](AGENTS.md) para la guía general del repositorio (arquitectura 100 % Rust, convenciones de herramientas y CI).

## Rama `Metal` (leer primero en esta rama)

Esta sección solo existe en la rama `Metal`; ver también la sección "Branch `Metal`" de `AGENTS.md`, `rgfx/LEEME.md` y
`AVISOS.md`. Donde choque con las reglas generales de abajo, manda esta.

**Objetivo.** Que las apps de macOS 26 usen Metal sobre la GPU de Linux por la ruta de iKernel (el núcleo de iDroid, que
lo hace en Android), pero en Linux: el bundle `reims-graphics.bundle` de reims-vgpu (`RgfxMetalDevice`, subclase de
`IOGPUMetalDevice` de Apple) habla con el cliente IOKit `'RGFX'`, que el núcleo de tahoe-run contesta dentro del proceso
y reenvía por socket a `gpu-host` (el anfitrión de iDroid compilado para Linux), que usa reims-vgpu + metal2vulkan y
dibuja con Vulkan.

**Diferencia con las demás ramas.** En `work` y `main` Metal va por el driver propio de LiMac (`TahoeMetal.bundle` +
`tahoe-gpu`, con traductor propio de AIR a SPIR-V). Aquí ese camino sigue igual, y la ruta rgfx solo se usa con
`TAHOE_RGFX` (y, si se da, solo para los programas de `TAHOE_RGFX_PROGRAMAS`). `LinTosh-Metal` es de otra persona: no
tocar. Las ramas `claude/*` son partes de Metal 2 del driver propio, para `work`. `Metal` = `work` + los commits de rgfx.

**Licencia.** Solo esta rama es GPL-3.0-or-later. Nunca se mezcla en `work` ni `main` (ni por PR): esas siguen en MIT. No
usar el nombre ni el dibujo de iDroid para LiMac. Conservar las líneas SPDX y notas de origen.

**Estado (17 dic 2026, Colab, macOS 26.7.4 completo).** metalprobe ve 1 GPU (`RgfxMetalDevice` sobre lavapipe); cómputo
y copia (blit) correctos. Log en `tools/colab/logs/metal_rgfx_macos_completo.out` (commit `b0d29df`). En la Recovery da
0 dispositivos porque le falta `IOGPU.framework`.

**Pendiente.** Correr `metalprobe render`, `profundidad` y `msaa` en el macOS completo; el gancho de os_log (falta
`os_log_copy_formatted_message`); el selector `0x107` de gpu-host (`0xe00002eb`/`0xe00002cd`, "quiesced (not clean)");
launchd con `--launchd`; IOSurface, eventos compartidos y presentación en pantalla; aceleración real (Colab solo tiene
lavapipe, que corre en la CPU).

**Cómo se prueba.** Solo en Colab (x86_64, 12 GB de RAM o más, unos 80 GB libres en `/content`) con el macOS 26 completo;
nunca compilar en la laptop de Eduardo (solo corre el CLI de Colab). Pasos que funcionaron, sin Mac:
1. Compilar la rama (`tahoe-run/build.sh`, `cargo test --lib`), `rgfx/compilar.sh` y `rgfx/extraer-bundle.py`.
2. Bajar el InstallAssistant.pkg de macOS 26 de Apple y extraerlo con `tools/xar.py`, `tools/yaa.py` y
   `tools/datos_macos.py`.
3. Guardar del zip OTA `AssetData/payloadv2/image_patches/cryptex-system-x86_64`, `cryptex-app` y los plist en un zip
   `ZIP_STORED`.
4. Sacar la caché dyld de arranque del parche RIDIFF del cryptex: tiene varios flujos pbzx seguidos; buscar la firma
   `dyld_v1 x86_64h\0`, tamaño = u64 en 0x28 + u64 en 0x30; los nombres salen de la tabla de subcachés del principal.
5. Con esa caché, el `ipsw` de macOS (`ipsw_*_macOS_x86_64.tar.gz`, no `ipswd_`) corre dentro de tahoe-run y aplica
   RawImagePatch: `ota extract --cryptex system` y `--cryptex app`.
6. Extraer los .dmg con el 7zz oficial (ip7z) con `-snl -sns`, descomprimir decmpfs tipo 14 (LZBITMAP) con
   eafer/libzbitmap, borrar los sidecars y correr `tools/volsize.sh`.
7. `simbolos_dsc.py --raiz`, `gen_tbd.py`, `tahoe-metal/empaquetar.sh`, arrancar `gpu-host` con lavapipe y correr
   `metalprobe` con `TAHOE_ROOT`, `TAHOE_RGFX`, `TAHOE_METAL` (y `TAHOE_RGFX_PROGRAMAS` si hace falta).
Los scripts de Colab de estos pasos viven hoy en la laptop de Eduardo (`~/rgfx-colab`), no en el repo. Mantener vivo el
Colab con un comando cada pocos minutos, nunca dos `colab exec` a la vez, guardar el log en `tools/colab/logs/` y apagar
el Colab al terminar.

**Reglas.** Tocar solo esta rama (nunca `work` ni `main`). Documentar todo lo que se aprenda en el Notion de Eduardo
(página "11. Rama Metal", privada y solo texto). Nunca subir binarios de Apple, la caché dyld, cryptex, claves OSK ni
credenciales.

## Flujo local y validación en Colab

- El emulador `tahoe-run/nucleo/` es 100 % Rust; las herramientas existentes en Python se mantienen en Python y todas las herramientas de `tools/` deben admitir `-h` / `--help`.
- Trabajar en `work` y validar cada subsistema antes de integrar en `main`; conservar cambios útiles, estabilizados y validados (sin fusionar ramas experimentales en bloque).
- Para compilar y validar `tahoe-run` con macOS 26 completo o Recovery, usar un runtime CPU `x86_64` de Google Colab con RAM ampliada (`colab new --high-mem`) sobre almacenamiento nativo (`/content`, sin `fuse2fs`), comprobando arquitectura y memoria antes de empezar.
- Transferir la revisión exacta (sin credenciales, claves OSK ni binarios de Apple), compilar con `tahoe-run/build.sh`, correr `cargo test --lib`, validar con `tools/diag/bateria.sh` y `tools/diag/shm_fugas.py --verificar-limpio`, guardar el log en `tools/colab/logs/` y detener la sesión de Colab al terminar.
- Informar en español sencillo qué cambió, qué compiló, qué pruebas pasaron y qué queda pendiente, distinguiendo pruebas en Colab y comprobaciones locales.
