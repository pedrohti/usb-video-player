# USB Video Player

[Português](README.pt-BR.md)

Low-latency player for cheap HDMI-to-USB capture dongles (MacroSilicon **MS2109**, shown in Windows as **"USB Video"**), with video and audio. Made for playing a console (PS5) on a PC monitor without OBS.

<p align="center">
  <img src="https://cdn.awsli.com.br/2500x2500/2895/2895996/produto/381368287/adaptador-placa-de-captura-usb-x-hdmi-2-0-11f8c0b2-z4y10milvy.jpg" alt="HDMI to USB capture dongle" width="320">
</p>

## Features

- Video via Media Foundation (MJPEG, decoded on the CPU), audio via WASAPI on the default Windows output.
- Two modes: **1080p (30 fps)** and **720p (60 fps)**. On the MS2109, 1080p "60 fps" delivers only 30 real frames; 720p delivers a real 60.
- Small audio buffer with drift correction (±0.5 % resampling): no crackles, no growing delay.
- Reconnects by itself when the dongle is unplugged or the default audio output changes.
- Controls hide automatically; the screen does not sleep while playing.
- Single `.exe`, no installer, no runtime.

## Usage

Download `usb-video-player.exe` from the latest [release](../../releases/latest), plug in the dongle and run it.

| Key | Action |
|---|---|
| `F` / `F11` / double-click | Fullscreen |
| `Esc` | Leave fullscreen |
| `R` | Switch 1080p (30 fps) / 720p (60 fps) |
| `M` | Mute |
| `↑` / `↓` | Volume |
| `S` | Swap left/right audio channels |

The interface is in Portuguese.

### No sound after replugging the USB

Some MS2109 units come back from a USB replug with video but silent audio (the dongle itself sends silence). Unplug the **HDMI** cable from the dongle for 5 seconds and plug it back in, leaving the USB connected.

## Building

```powershell
cargo build --release
```

Local builds use the `stable-x86_64-pc-windows-gnullvm` toolchain (see `rust-toolchain.toml`), which needs [llvm-mingw](https://github.com/mstorsjo/llvm-mingw) in `PATH`. With Visual Studio Build Tools installed, use MSVC instead: `cargo +stable-x86_64-pc-windows-msvc build --release`.

Every push to `master` builds on GitHub Actions and publishes a new release.
