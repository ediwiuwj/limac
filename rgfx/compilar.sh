#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Compila la ruta GPU de la rama Metal en Linux x86_64 (no en el portátil de 6 GB: en Colab o en una máquina con RAM):
#   rgfx/compilar.sh [DIR_FUENTES] [SALIDA]
# - libreims_vgpu_c.so (reims-vgpu + metal2vulkan con los parches de iDroid), Vulkan en el anfitrión;
# - gpu-host (rgfx/host, el anfitrión de iKernel para Linux), enlazado contra esa biblioteca.
# Necesita Rust nightly, g++ ≥ 13, cmake y las cabeceras de Vulkan/X11/Wayland que pide SDL3
# (en Ubuntu: libvulkan-dev libxcursor-dev libxi-dev libxrandr-dev libxss-dev libxkbcommon-dev libwayland-dev
#  wayland-protocols libdecor-0-dev libxtst-dev libxfixes-dev libegl-dev libgl-dev libdrm-dev libgbm-dev
#  libdbus-1-dev libudev-dev; mesa-vulkan-drivers para probar con lavapipe sin GPU).
set -euo pipefail
AQUI=$(cd "$(dirname "$0")" && pwd)
D=${1:-${RGFX_FUENTES:-$HOME/.cache/limac-rgfx}}
OUT=${2:-$AQUI/../target/rgfx}
R=$D/reims-vgpu
[ -f "$R/.limac-rgfx" ] || "$AQUI/fuentes.sh" "$D"
(cd "$R" && cargo build --release -p reims-vgpu-c --no-default-features)
mkdir -p "$OUT/bin" "$OUT/lib"
cp "$R/target/release/libreims_vgpu_c.so" "$OUT/lib/"
g++ -std=c++17 -O2 -g -Wall -Wextra -Wno-unused-parameter \
    -I "$R/crates/reims-vgpu-graphics/include" -I "$R/crates/reims-vgpu-c/include" -I "$R/guest/kext/src" \
    -I "$AQUI/host" "$AQUI/host/gpu-host.cpp" -o "$OUT/bin/gpu-host" \
    -L "$OUT/lib" -lreims_vgpu_c -Wl,-rpath,'$ORIGIN/../lib'
echo "listo: $OUT/bin/gpu-host"
