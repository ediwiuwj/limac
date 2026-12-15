#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Prueba el anfitrión sin macOS: arranca gpu-host (con lavapipe si no se da otro driver de Vulkan) y ejecuta la prueba
# del cliente del núcleo (tahoe-run/nucleo, rgfx_ffi::pruebas::contra_gpu_host), que habla el protocolo de iKernel:
# saludo, cliente, segunda conexión, funciones, información del dispositivo, contexto y un bloque de la región
# mapeado en memoria compartida.
#   rgfx/probar-host.sh [SALIDA_DE_COMPILAR]
set -euo pipefail
AQUI=$(cd "$(dirname "$0")" && pwd)
OUT=${1:-$AQUI/../target/rgfx}
SOCK=${RGFX_PRUEBA_SOCK:-/tmp/limac-rgfx-prueba.sock}
LVP=/usr/share/vulkan/icd.d/lvp_icd.json
if [ -z "${VK_ICD_FILENAMES:-}" ] && [ -f "$LVP" ]; then export VK_ICD_FILENAMES=$LVP; fi
rm -f "$SOCK"
"$OUT/bin/gpu-host" -v "$SOCK" > "$OUT/gpu-host.log" 2>&1 &
HOST=$!
trap 'kill $HOST 2>/dev/null || true' EXIT
for _ in $(seq 50); do [ -S "$SOCK" ] && break; sleep 0.2; done
[ -S "$SOCK" ] || { tail -20 "$OUT/gpu-host.log"; echo "gpu-host no arrancó" >&2; exit 1; }
RGFX_PRUEBA_SOCK=$SOCK cargo test --lib --locked --manifest-path "$AQUI/../tahoe-run/nucleo/Cargo.toml" \
    rgfx_ffi::pruebas::contra_gpu_host -- --nocapture
grep -E "listening|client|context" "$OUT/gpu-host.log" || true
