<p align="center">
  <img src="docs/assets/limac-banner.jpg" alt="LiMac — Real macOS 26 userland on Linux, without XNU" width="760" />
</p>

<p align="center">
  <strong>Language:</strong> <strong>English</strong> | <a href="README.es.md">Español</a> · <em>Formerly <code>tahoe-on-linux</code></em>
</p>

<p align="center">
  <a href="https://github.com/ediwiuwj/limac/actions/workflows/nucleo-tests.yml"><img src="https://img.shields.io/github/actions/workflow/status/ediwiuwj/limac/nucleo-tests.yml?branch=main&label=Nucleo%20Rust%20Tests&color=FFB300&labelColor=111111" alt="Nucleo Rust Unit Tests" /></a>
  <a href="https://github.com/ediwiuwj/limac/actions/workflows/limac-cli.yml"><img src="https://img.shields.io/github/actions/workflow/status/ediwiuwj/limac/limac-cli.yml?branch=main&label=LiMac%20CLI%2FTUI&color=FFB300&labelColor=111111" alt="LiMac CLI/TUI (Rust)" /></a>
  <a href="https://github.com/ediwiuwj/limac/actions/workflows/metal2vulkan.yml"><img src="https://img.shields.io/github/actions/workflow/status/ediwiuwj/limac/metal2vulkan.yml?branch=main&label=Metal2Vulkan&color=FFB300&labelColor=111111" alt="Metal2Vulkan &amp; Emulator Integration" /></a>
  <a href="tahoe-run/nucleo"><img src="https://img.shields.io/badge/Emulator-100%25%20Rust-FFB300?labelColor=111111" alt="Emulator: 100% Rust" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0--or--later-9E6600?labelColor=111111" alt="License: GPL-3.0-or-later" /></a>
</p>

Run **real Apple macOS 26 (Tahoe) x86_64 binaries** natively on Linux — **no VM, no kernel module, no XNU kernel**.

**LiMac** (**Li**nux + **Mac**OS) pairs a **100% Rust** userspace compatibility layer (`tahoe-run`, powered by Linux `PR_SET_SYSCALL_USER_DISPATCH` ≥ 5.11) with a **unified Neovim-style CLI/TUI (`limac`, bilingual EN/ES)**. It loads Apple's real `dyld`, maps the 5.5 GB `dyld_shared_cache_x86_64h`, boots Apple's real `launchd` as PID 1 inside Linux namespaces, runs **Apple Command Line Tools (`clang`/`clang++` 21, `swiftc` 6.3.3, `python3`, `git`, `make`)**, brings up live networking & DNS (`curl https://example.com` → `HTTP/2 200`), bridges Linux into `/Volumes/Linux` via IOKit, translates Metal 2 AIR shaders to Vulkan SPIR-V (`tahoe-gpu` / `tahoe-metal`), and boots **real macOS 26.7.3 Aqua GUI sessions (`WindowServer` → `loginwindow` → `Dock` & `Finder`)**.

<p align="center">
  <img src="docs/capturas/2026-12-13-desktop-metal-vulkan.png" alt="Real macOS 26.7.3 Tahoe Desktop rendered via Metal 2 on Vulkan with Lake Tahoe HD wallpaper, full left/right menu bar, and 19/19 Liquid Glass Dock icons running natively on Linux without a VM" width="820" />
  <br />
  <em>Real macOS 26.7.3 (25G342) Aqua desktop rendered via Metal 2 on Vulkan (<code>TAHOE_METAL</code>, <code>llvmpipe</code>; <code>gui/501</code>, 110 active services: <code>WindowServer</code>, <code>loginwindow</code>, <code>Dock</code>, <code>Finder</code>, <code>SystemUIServer</code>, <code>WallpaperAgent</code>, <code>ControlCenter</code>) running natively on Linux without a VM.</em>
</p>

---

## Verified Output on macOS 26.7.3 (`25G342`) — Commit `eace6bb`

Real output from [`tools/colab/logs/validacion_clt.out`](tools/colab/logs/validacion_clt.out) (Linux `6.6.159+` x86_64, `rustc 1.100.1`, zero Apple binaries stored in this repo):

```text
=== 1. CARGO TEST --LIB ===
test result: ok. 178 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.30s

=== 3. tools/diag/clt.sh --barrido (Apple Command Line Tools for Xcode 26.6) ===
  [OK] xcode-select -p -> /Library/Developer/CommandLineTools
  [OK] xcrun --show-sdk-path encuentra el SDK de macOS
  [OK] python3 (Apple CLT) ejecuta stdlib (ssl, sqlite3, json)        # PY3_OK (3, 9) 3.51.0
  [OK] clang compila, enlaza y ejecuta binario Mach-O C real          # CLT_C_OK 42 9 (Apple clang 21.0.0)
  [OK] git init/add/commit/log funciona                               # git version 2.50.1 (Apple Git-155)
  [OK] clang++ compila, enlaza y ejecuta binario Mach-O C++17 real    # CLT_CXX_OK 6
  [OK] otool, nm, lipo, size, strings, ar y strip -> rc=0
  [OK] make compila y ejecuta objetivo Makefile                       # CLT_C_OK 42 9
  [OK] m4, flex, bison, swift y open -h -> OK
barrido_resumen: total=51 ok=50 solo_xcode=1 shim_err=0 sig=0
=== RESUMEN CLT: fallos=0 ===

=== 4. COMPILACION Y EJECUCION REAL DE SWIFT 6.3.3 ===
swift-driver version: 1.148.6 Apple Swift version 6.3.3 (swiftlang-6.3.3.1.3 clang-2100.1.1.101)
Target: x86_64-apple-macosx26.0
SWIFT_OK 4

=== 5. BATERIA COMPLETA (tools/diag/bateria.sh, modo=completo) ===
recorrido 1: OK=79 NO_DISP=2 ERR=1 COLGADA=0 SEÑAL=0
recorrido 2: OK=79 NO_DISP=2 ERR=1 COLGADA=0 SEÑAL=0
WindowServer Anonymous: 35.2 MB -> 35.3 MB (0.0 MB más)
/dev/shm huérfanos: 0 archivos | real=0.0 MB
=== RESUMEN BATERÍA: fallos=0 ===
```

---

## Architecture

<p align="center">
  <img src="docs/assets/architecture-en.svg" alt="LiMac Architecture — limac CLI/TUI, macOS 26 userland, tahoe-run 100% Rust layer, and unmodified Linux kernel" width="100%" />
</p>

---

## Unified Neovim-Style CLI & TUI (`limac`)

[`limac/`](limac/) centralizes all 63 repository workflows into a single fast **Rust** binary (`ratatui` + `crossterm` + `clap`) with live **English / Spanish** support (`--lang en|es`, `$LIMAC_LANG`, or press `L` / `:lang es|en` inside the TUI):

- **LazyVim / Neovim modal ergonomics + full mouse support:** borderless centered ASCII Dashboard, multi-buffer `bufferline.nvim` tabs with close (`×`), collapsible tree-structured Neo-tree (`e`), floating Telescope fuzzy finder (`/` or `f`), `<Space>` Which-Key leader menu, Noice-style centered `:cmdline` (`:`), live EN/ES toggle (`L` / `:lang en|es`), hover + click + wheel navigation, and clean PTY handoff for interactive macOS shells.
- **Interactive Setup Wizard (Automatic 1-click or Manual):** `limac setup` / `:setup` (backed by [`tools/auto_setup.py`](tools/auto_setup.py)) offers a 1-click automatic mode (fetches `macrecovery.py`, downloads Apple macOS 26 Recovery, compiles `tahoe-run` & `hfstar`, auto-detects HFS+ GPT/APM partitions, extracts Data, and persists `~/.config/limac/config`) or manual step-by-step path prompts.
- **Scriptable CLI subcommands (every command supports `-h` / `--help`):** `limac` (TUI), `limac setup [--auto]`, `limac status`, `limac doctor`, `limac shell`, `limac clt`, `limac net`, `limac shm`, `limac bridge`, `limac battery`, `limac diag`, `limac build`, `limac tools`.

---

## What Works Today (Validated on macOS 26.7.3 `25G342`)

| Subsystem | Verified Status | Evidence |
|---|---|---|
| **Apple Command Line Tools** | **Apple clang/clang++ 21.0.0**, **Apple Swift 6.3.3 (`swiftc`)**, **Python 3.9** (`ssl`/`sqlite3`/`json`), **Git 2.50.1**, `make`, `lldb`, `otool`/`nm`/`lipo`/`size`/`strings`/`ar`/`strip`, `m4`, `flex`, `bison` compile and execute real Mach-O binaries (`clt.sh --barrido`: **50/50 CLT shims OK**, `0 sig`, `0 shim_err`, `fallos=0`). | [`validacion_clt.out`](tools/colab/logs/validacion_clt.out) |
| **Core Emulator (`tahoe-run/nucleo`)** | **100% Rust** (0 active `.c` files), static non-PIE ELF, **185/185 unit tests** (`cargo test --lib`, `0.30 s`), O(1) Mach port/send-right tables & futex workqueues, runs even inside standard Linux containers (including Google Colab). | [`nucleo-tests.yml`](.github/workflows/nucleo-tests.yml) |
| **Unified CLI/TUI (`limac`)** | Single 1.5 MB Rust binary (`ratatui` + `crossterm` + `clap`) with Neovim modal ergonomics, live EN/ES switching, host `doctor`, and full wrapping of `tools/`. | [`limac-cli.yml`](.github/workflows/limac-cli.yml) |
| **`launchd` PID 1 & Full Shell** | Boots Apple's `launchd` PID 1 (**408 services registered, 120 active**) with native **`pbcopy`/`pbpaste`** (`com.apple.pboard` auto-bootstrapped), real `top` & `iostat`, and POSIX nested traps verified in `/bin/zsh` & `/bin/dash` (`25/26` shell suite). `shell_survey.sh` (82 commands × 2 passes): **79/80 available OK** with CLT (`78/80` without CLT), `0 COLGADA`, `0 SEÑAL`. | [`validacion_shell_100.out`](tools/colab/logs/validacion_shell_100.out) |
| **Real Audio (CoreAudio → Linux)** | **100% Rust `no_std`** CoreAudio HAL `AudioServerPlugIn` (`tahoe-audio` / `TahoeAudio.driver`, built without Xcode/SDK) exposes **Tahoe Linux Audio** (`48 kHz` stereo `Float32`, default output) and streams real PCM to **PipeWire (`pw-cat`) / PulseAudio (`pacat`) / ALSA (`aplay`) / WAV** via `tools/tahoe_audio_srv.py`. Verified end-to-end with `afplay Glass.aiff` + `Ping.aiff` (`221,760` frames, `peak=0.2965`, `rms=0.0190`). | [`tahoe-audio/LEEME.md`](tahoe-audio/LEEME.md) |
| **Linux ↔ macOS Bridges & SDK** | Generic zero-touch **`TAHOE_OVERLAYS`** in `tahoe-run` + **`tahoe-bridge`** (`no_std` Rust Mach-O SDK + `/usr/local/bin/limac-bridge` CLI, compiled in 0.3 s without Xcode) + **`tools/tahoe_bridge_srv.py`** (**clipboard** Wayland/X11 ↔ macOS, **`open` → `xdg-open`** with `/Volumes/Linux` translation, **`notify-send`**, and drop-in user Python plugins in `~/.config/limac/bridges/`) + **`tools/nuevo-puente.py`** / **`limac bridge new`** scaffolder (`cli`, `plugin`, `hal`, `bundle`). | [`validacion_puentes.out`](tools/colab/logs/validacion_puentes.out) |
| **Automatic Boot Networking & DNS** | `configd` (`IPConfiguration` + `IPMonitor`) + virtual `/dev/bpf*` real ARP replies + XNU `SIOC*` + `PF_ROUTE` + NECP: clean boot reaches `IsPublished: TRUE`, `RouterARPVerified: TRUE`, `scutil --dns` `Reachable`, `dig`/`dscacheutil` resolve IPv4, **`curl -fsSLI https://example.com` → `HTTP/2 200`**. | [`validacion_red_auto.out`](tools/colab/logs/validacion_red_auto.out) |
| **Introspection & Scripting** | `lsof` (files, PTYs, IPv4/IPv6 sockets, global `launchd` listing), `vmmap -summary` (self + inter-process on `bash` & `launchd` PID 1), `powermetrics -n 1 -i 100`, `JavaScriptCore` (`jsc` JIT + Wasm), `osascript` (AppleScript & JXA + Foundation), `ruby 2.6.10`, `sqlite3`, `zsh`. | [`validacion_vmmap.out`](tools/colab/logs/validacion_vmmap.out) |
| **IOKit Linux Bridge, Disks & Keychains** | `TahoeLinuxHostBridge` (live Linux kernel/CPU/RAM/distro), `AppleSmartBattery`, `disk2`/`disk2s1` mounted at `/Volumes/Linux` (`ro` default, `--linux-rw`, `--sin-linux`). `diskutil_completo.sh` **11/11** (`APFS Capacity Consumed` real sizes), `iokit_linux.sh` **9/9**, `System.keychain` unlock OK, `0` `/dev/shm` leaks. | [`validacion_clt.out`](tools/colab/logs/validacion_clt.out) |
| **Graphical Desktop Session (`gui/501`)** | Full post-login Aqua handoff on macOS 26.7.3 (`25G342`) in CPU mode: HID login (`SecurityAgent` + `loginwindow`) → `gui/501` (**111 active services**, `bringup time = 5340 ms`) with **`WindowServer`**, **`loginwindow`**, **`Dock`**, **`Finder`**, **`SystemUIServer`**, and **`WallpaperAgent`** alive simultaneously rendering the menu bar, wallpaper, and full Liquid Glass Dock (`1280×800`), `pbcopy`/`pbpaste` OK (`rc=0`), `Language Chooser` (`MainMenu.nib`) intact, and `0` `/dev/shm` leaks. | [`validacion_escritorio.out`](tools/colab/logs/validacion_escritorio.out) |
| **Metal 2 → Vulkan (Rust) & IOPresentment** | `tahoe-gpu` AIR → SPIR-V translator (QuartzCore **156/156 valid** with `spirv-val` + `PtrSel`/`PointCoord`) + `tahoe-metal` driver (**0 `sin implementar` selectors** on full macOS 26.7.3) + `IOPresentment` (`GPUWrangler`, `AGDC`, `IOAccelDisplayPipe`): `WindowServer` composites real RGB frames on Vulkan via Metal (`IOSurface` → `/dev/shm/tahoe-fb-*`, `FbHdr.seq` advancing, `metalprobe render` `RC=0`, CPU fallback preserved, `0` `/dev/shm` leaks). | [`validacion_iopresentment.out`](tools/colab/logs/validacion_iopresentment.out) |

---

## Quick Start

> **Legal notice:** This repository does **not** distribute Apple binaries, macOS images, or SDKs. You must supply your own extracted macOS 26 Recovery or full macOS 26 installation.

### Requirements
- Linux `x86_64` with kernel ≥ 5.11 (`PR_SET_SYSCALL_USER_DISPATCH`)
- Rust (`cargo` / `rustc`), Clang, Python 3, `curl`, `cpio`
- Sparse checkout of Apple's open-source XNU syscall tables (`bsd/kern/syscalls.master` and `osfmk/kern/syscall_sw.c`)

### 1. Clone, Run Unit Tests & Build `limac` + `tahoe-run`

```bash
git clone https://github.com/ediwiuwj/limac.git
cd limac

# Run the 185 Rust core unit tests standalone (no macOS image or XNU tree needed)
cargo test --lib --locked --manifest-path tahoe-run/nucleo/Cargo.toml

# Build the unified Neovim-style CLI/TUI (`limac`)
cargo build --release --locked --manifest-path limac/Cargo.toml
./limac/target/release/limac doctor

# Fetch only the 2 XNU syscall table files and build the static Rust emulator
git clone --depth 1 --no-checkout --filter=blob:none https://github.com/apple-oss-distributions/xnu.git /tmp/xnu
git -C /tmp/xnu sparse-checkout set /bsd/kern/syscalls.master /osfmk/kern/syscall_sw.c
git -C /tmp/xnu checkout
./limac/target/release/limac build /tmp/xnu
```

### 2. Launch the TUI or Open a macOS 26 Shell on Linux

Point `LIMAC_ROOT` (or `TAHOE_ROOT`) to your extracted macOS 26 root, or use the automatic wizard (`limac setup --auto`; see [`docs/guia-completa.md`](docs/guia-completa.md#probarlo) for manual extraction steps):

```bash
export LIMAC_ROOT=/path/to/macos26

# Launch the interactive Neovim-style TUI (press L to toggle EN/ES, ? for help)
./limac/target/release/limac

# Or invoke any workflow directly from the CLI:
./limac/target/release/limac shell -c 'sw_vers && uname -a'
./limac/target/release/limac shell --launchd -c 'launchctl list | head && curl -fsSLI https://example.com'
./limac/target/release/limac clt install
./limac/target/release/limac clt test --barrido
./limac/target/release/limac bridge build --all
./limac/target/release/limac bridge new my-bridge --tipo cli
./limac/target/release/limac battery
```

---

## Repository Structure

| Path | Description |
|---|---|
| [`limac/`](limac/) | Unified Neovim-style CLI/TUI in Rust (`ratatui` + `crossterm` + `clap`, EN/ES). |
| [`tahoe-run/nucleo/`](tahoe-run/nucleo/) | 100% Rust userspace compatibility layer (`no_std` staticlib + 185 unit tests): BSD syscalls, Mach IPC/VM, IOKit, BPF/NECP, AMFI, CodeSign, APFS/firmlinks. |
| [`tahoe-gpu/`](tahoe-gpu/) | Rust Vulkan GPU server and Apple Metal AIR → SPIR-V shader translator. |
| [`tahoe-metal/`](tahoe-metal/) | Guest Metal 2 driver bundle (`TahoeMetal.bundle`) bridging macOS Metal calls to `tahoe-gpu`. |
| [`tahoe-audio/`](tahoe-audio/) | 100% Rust `no_std` CoreAudio HAL `AudioServerPlugIn` (`TahoeAudio.driver`) streaming macOS `coreaudiod` PCM audio to Linux PipeWire/PulseAudio/ALSA (`tools/tahoe_audio_srv.py`). |
| [`tahoe-bridge/`](tahoe-bridge/) | 100% Rust `no_std` Mach-O guest SDK & `/usr/local/bin/limac-bridge` CLI (clipboard, `xdg-open`, `notify-send`, custom Linux plugins via `tools/tahoe_bridge_srv.py` & `tools/nuevo-puente.py`). |
| [`tools/`](tools/) | 66 underlying CLI utilities (all support `-h` / `--help`) wrapped by `limac`, including bridge server, audio server, and bridge scaffolder. |
| [`docs/`](docs/) | Detailed engineering documentation, full historical guide ([`docs/guia-completa.md`](docs/guia-completa.md)), validation reports, and raw Colab logs (`tools/colab/logs/`). |

> **Documentation language note:** Inline code comments and detailed engineering notes under [`docs/`](docs/) are written in Spanish. See [`README.es.md`](README.es.md) (Spanish mirror), [`docs/guia-completa.md`](docs/guia-completa.md), the [tool reference (`docs/herramientas.md`)](docs/herramientas.md), and the [validation reports (`docs/inventario-recovery-colab.md`)](docs/inventario-recovery-colab.md).

---

## Graphical Milestone (Live macOS 26 Metal-on-Vulkan Login & Full Desktop on Linux)

On macOS 26.7.3 (`25G342`) under **`TAHOE_METAL`** (Metal 2 AIR → Vulkan SPIR-V on `llvmpipe`, `IOPresentment` compositing), `WindowServer`, `loginwindow`, and `SecurityAgent` render the **HD Lake Tahoe lock screen** with the Liquid Glass clock on the emulated `1280×800` framebuffer, accept live HID keyboard and mouse input (`tools/tahoe-view` / `tools/diag/entrada.py`), and complete the full Aqua login handoff into **`gui/501`** (**110 active services**) with **`Dock`**, **`Finder`**, **`SystemUIServer`**, **`WallpaperAgent`**, and **`ControlCenter`** alive simultaneously — rendering the HD Lake Tahoe wallpaper, both sides of the top menu bar (`Finder` menus + Wi-Fi, battery, Control Center, and live clock), and all **19/19 full-color macOS 26 Liquid Glass Dock icons** (`0` dialogs, `0` graphical aborts, `0` unimplemented Metal selectors, `0` `tahoe-gpu` errors, `0.0 MB` `/dev/shm` leaks):

![Real macOS 26.7.3 Tahoe Desktop rendered via Metal 2 on Vulkan with HD Lake Tahoe wallpaper, full menu bar, and 19/19 Liquid Glass Dock icons on Linux](docs/capturas/2026-12-13-desktop-metal-vulkan.png)

![Zoomed full-color macOS 26.7.3 Liquid Glass Dock (19/19 icons, including App Store) rendered via Metal 2 on Vulkan on Linux](docs/capturas/2026-12-13-dock-metal-liquid-glass.png)

![HD Lake Tahoe macOS 26.7.3 lock screen with Liquid Glass clock rendered via Metal 2 on Vulkan on Linux](docs/capturas/2026-12-13-login-metal-macos26.png)

<details>
<summary>Earlier CPU-mode desktop &amp; historical screenshots (Oct–Dec 2026)</summary>

![macOS 26 Tahoe Desktop in CPU mode with Liquid Glass Dock, menu bar, and native AppKit dialog](docs/capturas/2026-12-07-desktop-macos26.png)

![Full-color macOS 26 Tahoe Liquid Glass Dock in CPU mode](docs/capturas/2026-12-07-dock-liquid-glass.png)

![macOS 26 Tahoe login screen in CPU mode](docs/capturas/2026-12-06-login-macos26.png)

![Interactive password entry on macOS 26 login screen via emulated HID keyboard and mouse](docs/capturas/2026-12-06-login-password-hid.png)

![First image (Oct 11, 2026): macOS 26 cursor drawn by WindowServer on the emulated framebuffer](docs/capturas/2026-10-11-primer-cursor.png)

</details>

*Metal 2 on Vulkan ([Issue #17](https://github.com/ediwiuwj/limac/issues/17)) is validated end-to-end on macOS 26.7.3 (`tahoe-run/nucleo` `196/196`, `tahoe-gpu` `14/14`, `spirv-val` QuartzCore `164/164` & SkyLight `31/31`, `MTLTextureSwizzleChannels` for `19/19` Dock icons), while keeping the CPU fallback path intact when `TAHOE_METAL` is disabled. See [`docs/pendientes.md`](docs/pendientes.md) for remaining Metal 3 / `air.imageblock` and `screencapture` TCC items.*

---

## Contributing

Contributions, bug reports, and test logs on different Linux distros and GPUs are welcome! Please read [`CONTRIBUTING.md`](CONTRIBUTING.md) before opening an issue or pull request.

License: **GNU GPL v3.0 or later** for the `Metal` branch ([`LICENSE`](LICENSE)), because this branch brings in code and techniques from [iDroid](https://github.com/tiann/iDroid) (GPL-3.0-or-later), [reims-vgpu](https://github.com/steelbrain/reims-vgpu) and [metal2vulkan](https://github.com/steelbrain/metal2vulkan) (GPL-2.0-or-later OR LGPL-3.0-or-later). Every other branch (`main`, `work`, …) stays **MIT**. Attributions and third-party notices: [`AVISOS.md`](AVISOS.md). [Darling](https://github.com/darlinghq/darling) is used strictly as a reference.

---

## Author & Contact

**Eduardo** — Developer and maintainer of **LiMac** (`tahoe-on-linux`)

- **X:** [@EduardoMir43137](https://x.com/EduardoMir43137)
- **GitHub:** [github.com/ediwiuwj](https://github.com/ediwiuwj)
- **Email:** [eduardoyfirulais@gmail.com](mailto:eduardoyfirulais@gmail.com)
