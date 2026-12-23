# tahoe-audio: el driver CoreAudio HAL de tahoe-run

Audio real de macOS 26 (`coreaudiod`) sobre Linux (PipeWire, PulseAudio, ALSA o captura WAV), con el driver del invitado 100 % en Rust `no_std`. Dos piezas:

- **tahoe-audio** (esta carpeta): un `AudioServerPlugIn` (`TahoeAudio.driver`) que corre *dentro* de `Core-Audio-Driver-Service` / `coreaudiod`. Es un Mach-O `x86_64` compilado en Linux sin Xcode ni el SDK de Apple (`tahoe-audio/libSystem.tbd` solo declara 16 símbolos públicos de `libSystem.B.dylib`). Expone el dispositivo **Tahoe Linux Audio** (estéreo 48 kHz `Float32` intercalado, con controles de volumen y silencio) y envía cada ciclo de mezcla (`DoIOOperation(WriteMix)`) por socket Unix en el hilo de tiempo real sin asignaciones dinámicas.
- **tahoe-audio-srv/** (en Rust, sin dependencias; `cargo build --release`): el servidor receptor en Linux, parte de la capa de compatibilidad. Detecta automáticamente `pw-cat` (PipeWire) → `pacat` (PulseAudio) → `aplay` (ALSA), y admite `--wav <ruta> --stats` para verificación reproducible y headless.

## Cómo lo encuentra macOS

Cuando `TAHOE_AUDIO=<carpeta con TahoeAudio.driver>` está definido (y `tools/macos-shell.sh --launchd` lo activa automáticamente si existe `tahoe-audio/salida/TahoeAudio.driver`), `tahoe-run`:

1. inyecta la entrada sintética `TahoeAudio.driver` al enumerar `/Library/Audio/Plug-Ins/HAL`;
2. redirige `/Library/Audio/Plug-Ins/HAL/TahoeAudio.driver/...` a la carpeta del anfitrión sin modificar la copia de macOS;
3. propaga `TAHOE_AUDIO`, `TAHOE_AUDIO_SOCK` y `TAHOE_AUDIO_LOG` hasta `coreaudiod` y `Core-Audio-Driver-Service`.

`coreaudiod` descubre el plug-in, registra **Tahoe Linux Audio** como dispositivo de salida predeterminado y reproduce directamente el audio de `afplay`, `say` y cualquier cliente CoreAudio/AudioQueue.

## Compilar y probar

```sh
tahoe-audio/empaquetar.sh                      # genera tahoe-audio/salida/TahoeAudio.driver

# Reproducción en vivo hacia PipeWire / PulseAudio / ALSA del anfitrión Linux:
tools/macos-shell.sh --launchd -c 'afplay /System/Library/Sounds/Glass.aiff'

# Captura WAV con estadísticas (peak / RMS / tramas no silenciosas):
TAHOE_AUDIO_WAV=/tmp/salida.wav tools/macos-shell.sh --launchd -c '
  system_profiler SPAudioDataType
  afplay /System/Library/Sounds/Glass.aiff
'
```

Para desactivarlo en un arranque concreto, pasa `TAHOE_AUDIO=0`. Con `TAHOE_AUDIO_LOG=1`, el driver registra el ciclo de vida (`Initialize`, `StartIO`, `StopIO`) en `/private/var/tmp/tahoe-audio.log` dentro del invitado.
