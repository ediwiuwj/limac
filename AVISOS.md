# Avisos de licencia y atribuciones (rama `Metal`)

Esta rama es un experimento: lleva a LiMac las técnicas de **ikernel** (el núcleo de
[iDroid](https://github.com/tiann/iDroid)) para que la GPU de Linux ejecute Metal a través de
[reims-vgpu](https://github.com/steelbrain/reims-vgpu) y
[metal2vulkan](https://github.com/steelbrain/metal2vulkan). Para respetar las licencias de esos
proyectos, **solo en esta rama** LiMac se distribuye bajo la
**GNU General Public License, versión 3 o (a tu elección) cualquier versión posterior**
(`GPL-3.0-or-later`, texto completo en [`LICENSE`](LICENSE)).

Las demás ramas (`main`, `work`, …) no cambian: siguen bajo MIT.

## LiMac

Copyright (C) 2026 ediwiuwj y colaboradores de LiMac.

El código propio de LiMac se publicó antes bajo la licencia MIT; esa versión sigue disponible en
las demás ramas. En esta rama se ofrece bajo GPL-3.0-or-later.

## Código y técnicas de terceros

| Proyecto | Qué se usa | Licencia | Dónde |
| --- | --- | --- | --- |
| [iDroid](https://github.com/tiann/iDroid) (commit `433de58`), Copyright (C) 2026 the iDroid authors | el host de GPU (`gpu/host/gpu-host.cpp` y sus cabeceras), el protocolo `kernel/gpu_link.h`, la serie de parches a reims-vgpu y metal2vulkan, y el diseño de `kernel/gpu.cpp` (el cliente del acelerador en el núcleo), reescrito en Rust | GPL-3.0-or-later | `rgfx/host/`, `rgfx/parches/`, `tahoe-run/nucleo/src/rgfx*.rs` |
| [reims-vgpu](https://github.com/steelbrain/reims-vgpu), de Anees Iqbal y colaboradores | la librería del dispositivo (`libreims_vgpu`, compilada desde su código), las cabeceras de su kext invitado que usa el host, y el bundle Metal `reims-graphics.bundle` para macOS x86_64 que se extrae de su `guest/prebuilt` | GPL-2.0-or-later OR LGPL-3.0-or-later | se descarga y compila con `rgfx/fuentes.sh`; no se guarda en este repositorio |
| [metal2vulkan](https://github.com/steelbrain/metal2vulkan), de Anees Iqbal y colaboradores | la traducción de Metal (AIR y comandos) a Vulkan que usa reims-vgpu | GPL-2.0-or-later OR LGPL-3.0-or-later | se descarga y compila con `rgfx/fuentes.sh` |

Los archivos copiados conservan su línea `SPDX-License-Identifier` y una nota con su origen. Los
parches de `rgfx/parches/` conservan su autor, fecha y licencia originales.

### El nombre y el dibujo de iDroid

iDroid añade un término a su GPL (sección 7(e)): su licencia **no da derechos sobre el nombre
"iDroid" ni sobre su dibujo** (el robot de Android con una manzana). Por eso esta rama dice
"basado en iDroid" o "técnicas de ikernel", pero no usa ese nombre ni ese dibujo para LiMac ni
para nada que LiMac construya. Ver
[`TRADEMARKS.md` de iDroid](https://github.com/tiann/iDroid/blob/main/TRADEMARKS.md).

### Binarios

Esta rama no guarda binarios de terceros ni de Apple. La librería de reims-vgpu y el host se
compilan desde el código fuente fijado en `rgfx/fuentes.lock`, y el bundle Metal se extrae del
`guest/prebuilt` del mismo commit de reims-vgpu, cuyo código fuente está en ese repositorio. Quien
distribuya esos binarios debe acompañarlos del código fuente correspondiente, como pide la GPL.
