#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Prepara las copias de trabajo de reims-vgpu y metal2vulkan para la rama Metal de LiMac:
#   rgfx/fuentes.sh [DIR]      (DIR por omisión: $RGFX_FUENTES o ~/.cache/limac-rgfx)
# Clona cada fuente de rgfx/fuentes.lock en DIR/<nombre> en su commit, ejecuta el prepare.sh de sus parches (si hay)
# y aplica su serie (rgfx/parches/<nombre>/series) con `git am`. Las dos copias quedan una al lado de la otra: el
# primer parche de reims-vgpu la compila contra ../metal2vulkan. Basado en scripts/gpu-sources.sh de iDroid.
set -euo pipefail
AQUI=$(cd "$(dirname "$0")" && pwd)
D=${1:-${RGFX_FUENTES:-$HOME/.cache/limac-rgfx}}
mkdir -p "$D"
git_limpio() {
    GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 \
        GIT_COMMITTER_NAME=LiMac GIT_COMMITTER_EMAIL=limac@localhost \
        GIT_AUTHOR_NAME=LiMac GIT_AUTHOR_EMAIL=limac@localhost git "$@"
}
grep -v -e '^#' -e '^$' "$AQUI/fuentes.lock" | while read -r nombre url commit; do
    dst="$D/$nombre"
    if [ -d "$dst/.git" ] && [ -f "$dst/.limac-rgfx" ] && [ "$(cat "$dst/.limac-rgfx")" = "$commit" ]; then
        echo "$nombre: ya preparado en $dst"
        continue
    fi
    rm -rf "$dst"
    echo "$nombre: clonando $url en $commit"
    git_limpio init -q "$dst"
    git_limpio -C "$dst" fetch -q --depth 1 "$url" "$commit"
    git_limpio -C "$dst" checkout -q -b limac FETCH_HEAD
    p="$AQUI/parches/$nombre"
    if [ -x "$p/prepare.sh" ]; then
        (cd "$dst" && "$p/prepare.sh")
        git_limpio -C "$dst" add -A
        git_limpio -C "$dst" commit -q -m "prepare.sh (iDroid)" || true
    fi
    if [ -f "$p/series" ]; then
        n=0
        while IFS= read -r parche || [ -n "$parche" ]; do
            case "$parche" in ''|'#'*) continue ;; esac
            git_limpio -C "$dst" am -q --keep-cr "$p/$parche"
            n=$((n + 1))
        done < "$p/series"
        echo "$nombre: $n parches aplicados"
    fi
    echo "$commit" > "$dst/.limac-rgfx"
done
echo "fuentes listas en $D"
