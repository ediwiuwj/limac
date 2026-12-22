# rgfx: Metal por Vulkan con los trucos de iKernel (rama `Metal`)

Este directorio solo existe en la rama `Metal`, un experimento: llevar a LiMac la ruta de GPU de
[iDroid](https://github.com/tiann/iDroid) (su ikernel la usa en Android) pero en Linux. La rama es
GPL-3.0-or-later; las demás ramas de LiMac siguen siendo MIT. Ver `AVISOS.md` en la raíz.

## Cómo encaja

```
app de macOS ── Metal.framework ── reims-graphics.bundle (driver Metal del invitado, de reims-vgpu)
                                        │  IOConnectCallMethod('RGFX', selector, ...)
                                        ▼
tahoe-run/nucleo  (iokit_ffi.rs → rgfx.rs + rgfx_ffi.rs)        en el mismo proceso, sin kext
                                        │  socket SOCK_SEQPACKET, mensajes de 176 bytes ("IGLK"),
                                        │  la región de memoria compartida pasa por SCM_RIGHTS
                                        ▼
gpu-host  (rgfx/host, el anfitrión de iDroid compilado para Linux)
                                        │  reims-vgpu + metal2vulkan (con los parches de iDroid)
                                        ▼
                                     Vulkan (GPU real, o lavapipe para probar)
```

Lo que el núcleo toma de ikernel (adaptado a x86_64 y a LiMac, no copiado tal cual):

- **El registro IOKit:** con `TAHOE_RGFX` puesto, el acelerador de LiMac se anuncia como
  `IOGPU`/`TahoeAccelerator` con `MetalPluginName = reims-graphics` y `MetalPluginClassName = RgfxMetalDevice`,
  así Metal carga el bundle de reims-vgpu en lugar de TahoeMetal.bundle.
- **Clientes IOGPU tipos 1 y 5:** se contestan en el núcleo (configuración 0x40 con el tamaño de la región,
  información 0x218 en ceros), como en `kernel/gpu.cpp`.
- **Clientes 'RGFX':** cada llamada viaja tal cual al anfitrión; el núcleo no interpreta el protocolo de Metal.
  Las llamadas que bloquean (esperar trabajos terminados, 0x107) no retienen el cerrojo de IOKit.
- **Memoria compartida sin copias:** al abrir un contexto (0x100) el núcleo reserva una "ventana" PROT_NONE y
  mapea dentro, con MAP_SHARED|MAP_FIXED, cada bloque que el anfitrión asigna en su región (memfd). La GPU y el
  programa ven las mismas páginas. Liberar (0x102) desmapea primero.
- **Seguridad del proceso:** descriptores internos por encima de `FD_INTERNAL_BASE`, ventana y conexiones
  propias de cada pid (tras `fork` el hijo cierra lo heredado y abre lo suyo).
- **El bundle en su ruta:** `/Library/GPUBundles/reims-graphics.bundle` (y sus alias de `/System/Volumes/Data` y
  `/System/Library/Extensions`) se redirige a `$TAHOE_METAL/reims-graphics.bundle`.

## Pasos (en Colab o una máquina con RAM; no en el portátil de 6 GB)

```
rgfx/fuentes.sh                 # reims-vgpu y metal2vulkan en sus commits, con los parches de iDroid
rgfx/compilar.sh                # libreims_vgpu_c.so y gpu-host en target/rgfx
rgfx/probar-host.sh             # gpu-host con lavapipe + prueba del cliente del núcleo (sin macOS)
rgfx/extraer-bundle.py          # reims-graphics.bundle x86_64 en target/rgfx/metal (comprobado por su firma)
```

Para usarlo con tahoe-run:

```
target/rgfx/bin/gpu-host -v /tmp/limac-rgfx.sock &
TAHOE_RGFX=/tmp/limac-rgfx.sock TAHOE_METAL=$PWD/target/rgfx/metal tahoe-run ...
```

| Variable | Qué hace |
|---|---|
| `TAHOE_RGFX` | socket de gpu-host (ruta, o `@nombre` abstracto). Sin ella todo sigue como antes (TahoeMetal). |
| `TAHOE_RGFX_PROGRAMAS` | opcional: nombres de programas, separados por `:` o `,`, que usan rgfx; los demás siguen con TahoeMetal. |
| `TAHOE_METAL` | directorio con los bundles de Metal (aquí debe estar `reims-graphics.bundle`). |

Nada de lo que generan estos pasos (bibliotecas, gpu-host, el bundle) se sube al repositorio.

## Estado

Hecho y probado en Linux x86_64 con lavapipe:

- la biblioteca y gpu-host compilan; gpu-host arranca (protocolo 3, región de 1024 MiB);
- el cliente del núcleo habla con gpu-host: saludo, registro del dispositivo, cliente, contexto, asignar un
  bloque, verlo compartido en dos mapeos y liberarlo (`rgfx_ffi::pruebas::contra_gpu_host`);
- 207 pruebas del núcleo pasan.

Falta:

- probarlo de punta a punta con la raíz de macOS (una app Metal real con el bundle);
- IOSurface en su sitio (la "surface RAM" del anfitrión): hoy el bloque de superficie 0x109 devuelve lo que diga
  gpu-host, y las superficies de TahoeAccelerator siguen siendo las de LiMac;
- eventos compartidos entre procesos: el puerto ('RGSE') ya se abre, exporta e importa en gpu-host dentro del mismo
  proceso, pero otro proceso que reciba el puerto aún no sabe a qué evento corresponde;
- soltar ese puerto cuando el bundle solo hace `mach_port_deallocate` (sin `IOServiceClose`): el nombre se queda en
  gpu-host hasta que este termina, y la entrada del puerto hasta que muere el proceso;
- una caída rara al cargar Metal en tahoe-run (salida 139, sin mensaje, antes de conectarse a gpu-host): cerca de 1 de
  cada 100 veces en la máquina Cursor, también con el commit 231ffed (3 de 228; 2 de 172 con b039382). Sin causa conocida;
- mostrar cuadros desde gpu-host en Linux (`display_out.hpp` es un stub; los muestra tahoe-run).

## Pendientes conocidos del bundle

`metalprobe memoria` los marca `PEND` y no los cuenta como fallos. No son errores de LiMac: el driver los hace a
propósito, según las fuentes de reims-vgpu en el commit fijado (`guest/bundle/src`).

| Qué | Dónde | Por qué |
|---|---|---|
| `heapBufferSizeAndAlignWithLength:` da el largo sin redondear (1000, no 1024) | `RgfxHeapSizes.hpp` | su propia prueba (`test_heap_sizes`) lo exige así; en Apple el tamaño sale múltiplo de 256 |
| `newResidencySetWithDescriptor:` da nil en x86_64 | `RgfxResidencySet.h` | imita a las Mac con GPU AMD e Intel, que también dan nil (y la GPU de una Mac virtual, familia Apple5) |
| `NSKeyedArchiver` no acepta el handle de un evento compartido | clase `MTLSharedEventHandle` de Apple | el handle de Apple solo se codifica por NSXPC, también en una Mac |

El bundle no se parchea en binario. Compilarlo desde las fuentes pide el SDK de macOS y las herramientas de Apple, que
nunca se suben al repositorio; no se ha probado.
