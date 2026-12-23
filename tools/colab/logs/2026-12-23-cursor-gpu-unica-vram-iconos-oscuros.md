# 2026-12-23 (tarde): GPU única en system_profiler, 1 GB de VRAM anunciada e íconos oscuros

Comprobaciones en la máquina Linux "Cursor" (Ubuntu 24.04, CPU, sin Vulkan de sistema), rama `Metal`.
Ninguna prueba de esta tanda corrió en Colab.

## Qué cambió

| Commit | Cambio |
|---|---|
| 5e97e7c | La IGPU y `TahoeAccelerator` anuncian `VRAM,totalMB = 1024` y `VRAM,totalsize = 1 GiB`. La pantalla real sigue en `FB_VRAM` (16 MB); no se reserva RAM. |
| 95a5064 | La traza `TAHOE_IOKIT` anota la entrada de cada llamada, el diccionario de búsqueda y lo que devuelve el iterador. |
| 1c3c767 | Se quita `device_type = display` de la IGPU. |

## Por qué salía la tarjeta dos veces

`SPDisplaysReporter` (`-[... initWithRootRegistryEntry:]`, x86_64) recorre los `IOPCIDevice` y agrega cada uno a la
lista de tarjetas **una vez** si `device_type` es `display`, `display-subsystem` o `sgx`, y **otra vez** si
`class-code` es 0x03xxxx. La IGPU de LiMac tenía los dos, así que salía repetida. Las Mac Intel reales no llevan
`device_type` en la IGPU. El registro tenía una sola entrada (`ioreg -l | grep -c "Intel Graphics"` = 1).

## Resultado

- `system_profiler SPDisplaysDataType`: una sola "Intel Graphics", `VRAM (Dynamic, Max): 1024 MB`.
- Íconos oscuros: con Ajustes > Aspecto > Estilo de los íconos > Oscuro, los íconos del Dock pasan a su versión
  oscura (captura `iconos-oscuros-en-el-dock-cursor-2026-12-23.png`, fuera del repo).
- Lavapipe sin root en `~/lvp` (paquetes de Ubuntu extraídos con `dpkg-deb -x`, ICD propio):
  `vulkaninfo --summary` ve `llvmpipe (LLVM 20.1.2)`, Vulkan 1.4.318.
- `cargo test --lib`: 219 pasan (local).

## Pendiente

- La barra lateral de Ajustes dibuja los cuadros de color pero no el símbolo, en claro y en oscuro.
- `CVMCompiler` no logra firmar los dylib que compila (`CVMS_ERROR_CODESIGN_ERROR`, 84 veces en un arranque);
  `suggestd` y `duetexpertd` abortan por eso. Falta también `process_policy(1, 0xa, 4, 3)`.
- La preferencia de Aspecto (oscuro/íconos) no se conserva tras reiniciar.
- `gpu-host` con lavapipe (faltan cabeceras de Vulkan/SDL3 sin sudo), DNS del invitado, Brave, transparencias y
  fondo aéreo.
