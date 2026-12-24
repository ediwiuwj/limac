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

## Más tarde (Cursor, 22:20Z y 23:11Z)

| Commit | Cambio | Resultado en el arranque |
|---|---|---|
| abde7b4 | `__pthread_chdir` / `__pthread_fchdir` (BSD 348/349): cada hilo que las usa recibe su propio directorio con `unshare(CLONE_FS)`; `fd = -1` vuelve al del proceso (`/proc/self/cwd`). | Antes faltaban más de 150 veces; ahora 0. |
| 15e7954 | Servicio `AppleMobileFileIntegrity` con selector 3 aceptado. | `CVMS_ERROR_CODESIGN_ERROR`: de 84 a 0. |

Por qué fallaba CVMS: `CVMServer` compila los kernels de Core Image para la CPU (un bundle Mach-O firmado ad hoc
en `/private/var/db/CVMS/cvmsCodeSignObj*`), saca su cdhash con `SecCodeCopySigningInformation` y pide a AMFI
que confíe en él (`IOServiceMatching("AppleMobileFileIntegrity")`, `IOConnectCallMethod` selector 3 con el
cdhash como estructura) antes de `SecCodeMapMemory`. Sin el servicio devolvía error y el cliente abortaba.

La barra lateral de Ajustes sigue sin el símbolo: Core Image no era la causa. Siri y Spotlight (imágenes) sí salen.
Quedan sin gancho los selectores 9 y 0xd de AMFI y `fcntl` 84 (612 veces).

## 24 dic, 03:05Z: workloops con dueño, iconos del Dock y barra lateral de Ajustes (Cursor, CPU)

- Barra lateral de Ajustes: con la caché de IconServices del invitado apartada (`com.apple.iconservices.store.viejo-0227`, reversible) los símbolos (Wi‑Fi, Bluetooth, Red, General…) ya se dibujan. La caché vieja tenía los iconos sin símbolo.
- Comparación con la Mac de la nube: al abrir Ajustes, `iconservicesagent` dibuja los iconos y Ajustes lee los `.isdata` de `/Library/Caches/com.apple.iconservices.store`.
- En LiMac `iconservicesagent` (y sharingd, replicatord, donotdisturbd) abortaba con «BUG IN LIBDISPATCH: Invalid wlh state». Con `/dev/shm/tahoe-wl-trace` = `iconservicesagent` se vio ~97 000 veces «fin: relanza pendiente» con la cola bloqueada por otro dueño: la petición `DISPATCH_WORKLOOP_ASYNC_QOS_UPDATE` no trae `NOTE_WL_DISCOVER_OWNER` y LiMac lanzaba servidores igual.
- Arreglo 36e9b71 (`proc_ffi.rs`, `dueno_del_estado`): toda petición de hilo de workloop deduce el dueño del `dq_state` actual y espera si la cola tiene cerrojo, como XNU. `cargo test --lib`: 220 pasan.
- Arranque con el arreglo (02:55Z): 0 abortos de libdispatch en todo el arranque; «relanza pendiente» bajó a 207; el registro pasó de 676 000 a 139 000 líneas. En la captura salen los 8 iconos del Dock que estaban vacíos (Contactos, Recordatorios, Notas, TV, Música, App Store…) y las muestras de «Estilo de los iconos y widgets».
- Dock: `persistent-others` de `com.apple.dock.plist` de prueba reescrito con `file-data` (`file:///Users/prueba/Downloads/`); la pila de Descargas vuelve a salir junto a la papelera.
- Pendiente: modo oscuro que se conserve tras reiniciar (`.GlobalPreferences` de prueba solo tiene 3 claves), transparencias, fondo aéreo, red del invitado y Brave.

## 24 dic, 04:30Z: las preferencias de prueba ya se guardan (Cursor, CPU)

- Causa: todo el árbol de macOS es del usuario de Linux y el emulador lo mostraba siempre como de root. `cfprefsd`
  atiende a `prueba` (uid 501) y no escribía en `~/Library/Preferences`, así que el modo oscuro y el fondo se perdían
  al reiniciar. Con el clic en Oscuro, `cfprefsd` ni siquiera intentaba abrir el archivo.
- 11c07ff: `tahoe-watch-path` vigila también `open_dprotected_np` (216).
- bb7e1bd: un archivo del usuario de Linux aparece como del uid efectivo de quien pregunta (hilo con `settid` o
  proceso). Root sigue viendo root. `cargo test --lib`: 221 pasan.
- Prueba en la shell de macOS (`tools/diag/msh.sh`), como `prueba` con `su`: `defaults write com.limac.prueba`
  crea el plist (dueño prueba:staff) y `defaults write -g AppleInterfaceStyle Dark` queda en `.GlobalPreferences.plist`.
- Pendiente: confirmar en un arranque completo que el escritorio sale oscuro solo y que el clic en Claro de Ajustes
  también se guarda (quedó corriendo /tmp/s12.sh en Cursor, salida en /tmp/s12.out y captura /tmp/esc/o5.png).
- Pausa pedida por Eduardo para guardar lo que queda de Desktop Commander este mes.
