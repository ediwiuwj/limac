# 2026-12-23: modo oscuro y fondo desde Ajustes (Cursor, CPU)

Comprobaciones en la compu Linux de Cursor (no Colab), rama Metal 2d2276e.

- `cargo test --lib`: 219 pasan (local).
- Causa del panel vacío de Ajustes: el cliente de CoreAnimation registra su tarea en WindowServer con
  `mach_task_self()` (0x103) dentro de un descriptor; el emulador no lo traducía y WindowServer tomaba su
  propio pid (`task_info(TASK_AUDIT_TOKEN)` en `CA::Render::Server::set_client_ports`). Arreglo: traducir
  0x103 al puerto de tarea global del emisor cuando el destino es otro proceso (4e7544c). La versión que
  traducía también dentro del mismo proceso (c8d930c) hacía terminar launchd al arrancar.
- Espía `TAHOE_CA_HOST_LIBRE=espia`: 88 de 88 comparaciones con el mismo pid (antes, todas distintas, 284 = WindowServer).
- Capturas: Aspecto se dibuja sin atajos; «Oscuro» cambia barra de menús, ventanas y Dock; «Íconos oscuros»
  se aplica pero casi todos los íconos quedan vacíos (solo Finder y Calendario); la pila de Descargas aparece en el Dock.
- Fondo: elegir «Tahoe de día» cambia el escritorio; sale blanco porque el video aéreo no se decodifica.
- Pendiente: íconos en estilo oscuro, video del fondo aéreo, transparencias, rueda dentro de paneles de Ajustes,
  extensiones de Ajustes abiertas tarde que salen con exit(69) tras los mensajes 30441/30119 a WindowServer.
