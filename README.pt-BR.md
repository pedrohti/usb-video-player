# USB Video Player

[English](README.md)

Player de baixa latência para adaptadores baratos de captura HDMI para USB (MacroSilicon **MS2109**, que aparece no Windows como **"USB Video"**), com vídeo e áudio. Feito para jogar um console (PS5) no monitor do PC sem OBS.

<p align="center">
  <img src="https://cdn.awsli.com.br/2500x2500/2895/2895996/produto/381368287/adaptador-placa-de-captura-usb-x-hdmi-2-0-11f8c0b2-z4y10milvy.jpg" alt="Adaptador de captura HDMI para USB" width="320">
</p>

## Recursos

- Vídeo via Media Foundation (MJPEG, decodificado na CPU), áudio via WASAPI na saída padrão do Windows.
- Dois modos: **1080p (30 fps)** e **720p (60 fps)**. No MS2109, 1080p "60 fps" entrega só 30 quadros reais; 720p entrega 60 de verdade.
- Buffer de áudio pequeno com correção de deriva (reamostragem de ±0,5 %): sem estalos e sem atraso crescente.
- Reconecta sozinho quando o adaptador é desconectado ou a saída de áudio padrão muda.
- Controles somem sozinhos; a tela não apaga enquanto reproduz.
- Um `.exe` só, sem instalador, sem runtime.

## Uso

Baixe o `usb-video-player.exe` do [último release](../../releases/latest), conecte o adaptador e execute.

| Tecla | Ação |
|---|---|
| `F` / `F11` / clique duplo | Tela cheia |
| `Esc` | Sai da tela cheia |
| `R` | Alterna 1080p (30 fps) / 720p (60 fps) |
| `M` | Mudo |
| `↑` / `↓` | Volume |
| `S` | Inverte canais esquerdo/direito |

### Sem som depois de reconectar o USB

Alguns MS2109 voltam de uma reconexão USB com vídeo mas áudio mudo (o próprio adaptador envia silêncio). Tire o cabo **HDMI** do adaptador por 5 segundos e recoloque, deixando o USB conectado.

## Compilar

```powershell
cargo build --release
```

Builds locais usam o toolchain `stable-x86_64-pc-windows-gnullvm` (ver `rust-toolchain.toml`), que precisa do [llvm-mingw](https://github.com/mstorsjo/llvm-mingw) no `PATH`. Com o Visual Studio Build Tools instalado, use MSVC: `cargo +stable-x86_64-pc-windows-msvc build --release`.

Todo push no `master` compila no GitHub Actions e publica um release novo.
