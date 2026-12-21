# AGENTS.md — Working Guidelines for Coding Agents

Guidelines for AI coding agents and contributors working on **LiMac** (formerly `tahoe-on-linux`).

## Branch `Metal` (read this first if you are on this branch)

This section exists only on branch `Metal`. It overrides the general rules below wherever they differ.

**Goal.** Run Metal from macOS 26 apps on the Linux GPU using the iKernel route (the kernel of iDroid, which does
this on Android), ported to Linux. The macOS driver is the prebuilt `reims-graphics.bundle` from reims-vgpu
(`RgfxMetalDevice`, a subclass of Apple's `IOGPUMetalDevice`). `tahoe-run/nucleo` answers its IOKit `'RGFX'` calls in
process (no kext, `rgfx.rs`/`rgfx_ffi.rs`/`iokit_ffi.rs`) and forwards them over a `SOCK_SEQPACKET` socket to
`gpu-host` (iDroid's host built for Linux, `rgfx/host`), which runs reims-vgpu + metal2vulkan and draws with Vulkan.
See `rgfx/LEEME.md` for the diagram.

**How it differs from the other branches.**
- `work` / `main`: Metal goes through LiMac's own driver, `TahoeMetal.bundle` (`tahoe-metal/`) and the `tahoe-gpu`
  server, which translates AIR to SPIR-V itself. That stays as is. On `Metal`, the same accelerator switches to the
  rgfx route only when `TAHOE_RGFX` is set (and, if given, only for the programs listed in `TAHOE_RGFX_PROGRAMAS`);
  otherwise TahoeMetal is used as on `work`.
- `LinTosh-Metal`: someone else's branch (`work` plus a GPL license change). Do not touch it.
- `claude/*` (Metal 2 parts): working branches of LiMac's own driver for `work`. Not this route.
- `Metal` = `work` plus the rgfx commits. Rebase or merge from `work` only when Eduardo asks.

**License.** Only this branch is `GPL-3.0-or-later` (see `LICENSE` and `AVISOS.md`), because it uses code from iDroid,
reims-vgpu and metal2vulkan. Never open a PR or merge from `Metal` into `work` or `main`; the other branches stay MIT.
Do not use the name or logo "iDroid" for LiMac (iDroid's GPL section 7(e)). Keep SPDX lines and origin notes on copied
files.

**Status (Dec 17, 2026, Colab, macOS 26.7.4 full).** `metalprobe` sees 1 device (`RgfxMetalDevice` on lavapipe), compute
and blit are correct. Log: `tools/colab/logs/metal_rgfx_macos_completo.out` (commit `b0d29df`). In the Recovery image it
shows 0 devices because Recovery lacks `IOGPU.framework`.

**Pending.** `metalprobe render`, `profundidad`, `msaa` (the modes exist, not run on full macOS yet); the missing
`os_log_copy_formatted_message` hook; `gpu-host` answering selector `0x107` with `0xe00002eb`/`0xe00002cd`
("quiesced (not clean)"); `launchd` not starting with `--launchd`; IOSurface, shared events and presentation to the
screen. Real GPU acceleration is untested (Colab only has lavapipe, which runs on the CPU).

**How to test.** Only in Google Colab (x86_64, at least 12 GB RAM, about 80 GB free on `/content`) with the full macOS 26,
never on Eduardo's laptop (it only runs the Colab CLI; do not compile there). The full macOS dyld cache lives in the OS
cryptex; `CLAUDE.md` on this branch lists the steps to get it without a Mac. The Colab scripts currently live
on Eduardo's laptop in `~/rgfx-colab` (not in this repo). Variables: `TAHOE_RGFX=<gpu-host socket>`,
`TAHOE_RGFX_PROGRAMAS` (optional), `TAHOE_METAL=<folder from tahoe-metal/empaquetar.sh>`, `TAHOE_ROOT=<macOS root>`.
Keep the Colab alive with a command every couple of minutes, never run two `colab exec` at once, save logs under
`tools/colab/logs/`, and stop the Colab when done.

**Rules.** Touch only this branch (never `work` or `main`). Document everything learned in Eduardo's Notion page
"11. Rama Metal" (private, text only). Never commit Apple binaries, the dyld cache, cryptexes, OSK keys or credentials.

## Architecture & Conventions
- **Unified CLI/TUI (`limac/`):** 100% Rust (`ratatui` + `crossterm` + `clap`), Neovim-style modal UX, bilingual EN/ES, supporting both `LIMAC_*` and legacy `TAHOE_*` environment variables. Test with `cargo test --locked --manifest-path limac/Cargo.toml`.
- **Emulator (`tahoe-run/nucleo/`):** 100% Rust (`no_std` staticlib linked by Clang into a static non-PIE ELF via `tahoe-run/build.sh`). Keep pure logic separated from `*_ffi.rs` so it can be unit-tested with `cargo test --lib`.
- **Tools (`tools/`):** Shell and Python utilities wrapped by `limac`. Every CLI tool must support `-h` / `--help` without side effects. Keep Python tools in Python.
- **Language:** Inline code comments and detailed notes under `docs/` are in Spanish; `README.md`, `CONTRIBUTING.md`, workflow names, and GitHub metadata are in English (`limac` UI is bilingual EN/ES).
- **No Apple assets:** Never commit Apple binaries, macOS system files, SDKs, OSK keys, or personal credentials.

## Branches & Verification
- Work on branch `work` first; only fast-forward or merge into `main` once validated and CI is green.
- Keep `cargo test --lib --locked --manifest-path tahoe-run/nucleo/Cargo.toml` passing with zero new compiler warnings (17 pre-existing `read`/`write` runtime-symbol warnings are the known baseline).
- For full end-to-end macOS 26 validation when running on a constrained host, use a High-RAM `x86_64` Linux VM (e.g., Google Colab via `colab new --high-mem`) on native overlay storage (avoid `fuse2fs`), verify `tools/diag/bateria.sh` (`fallos=0`) and `tools/diag/shm_fugas.py --verificar-limpio` (`0` orphans), save raw logs under `tools/colab/logs/`, and stop remote sessions when done.
- Report only verified results; clearly distinguish local host checks from remote Colab/macOS runs.
