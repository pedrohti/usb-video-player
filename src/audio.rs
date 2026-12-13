//! Captura o áudio do adaptador e toca na saída padrão do Windows.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::Shared;

const DEVICE_NAME: &str = "USB Digital Audio";
/// Áudio mantido em buffer. Menor = menos atraso, maior = menos risco de estalos.
const TARGET_LATENCY: f64 = 0.040;
/// O adaptador envia áudio sem parar (até silêncio); passar disso sem nada = desconectado.
const INPUT_TIMEOUT: Duration = Duration::from_secs(2);

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Frame = [f32; 2];

/// Roda para sempre: reabre quando o adaptador cai ou a saída padrão muda.
pub fn run(shared: Arc<Shared>) {
    loop {
        if let Err(e) = play(&shared) {
            *shared.audio_status.lock().unwrap() = format!("{e} (tentando de novo...)");
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

fn play(shared: &Arc<Shared>) -> Result<()> {
    let host = cpal::default_host();
    let input = host
        .input_devices()?
        .find(|d| d.description().is_ok_and(|n| n.name().contains(DEVICE_NAME)))
        .ok_or_else(|| format!("\"{DEVICE_NAME}\" não encontrado"))?;
    let output = host.default_output_device().ok_or("nenhuma saída de áudio")?;
    let output_id = output.id()?;

    let in_cfg = input.default_input_config()?.config();
    let out_cfg = output.default_output_config()?.config();
    let (in_ch, out_ch) = (in_cfg.channels as usize, out_cfg.channels as usize);
    // O MS2109 se anuncia como 96 kHz mono, mas envia 48 kHz estéreo intercalado (L, R, L, R...).
    let interleaved = in_ch == 1 && in_cfg.sample_rate == 96_000;
    let in_rate = if interleaved { 48_000 } else { in_cfg.sample_rate };

    let buffer = Arc::new(Mutex::new(Resampler::new(in_rate, out_cfg.sample_rate)));
    let failed = Arc::new(AtomicBool::new(false));
    let received = Arc::new(AtomicBool::new(false));
    let on_error = || {
        let failed = failed.clone();
        move |e: cpal::Error| {
            if e.kind() != cpal::ErrorKind::Xrun {
                failed.store(true, Relaxed);
            }
        }
    };

    let (b, s, got, mut left) = (buffer.clone(), shared.clone(), received.clone(), None);
    // O MS2109 começa o fluxo com uma amostra solta; o driver do Linux também a descarta
    // (stream_offset_adj). Começar diferente de `swap_lr` faz o primeiro bloco pular uma.
    let mut swapped = !s.swap_lr.load(Relaxed);
    let in_stream = input.build_input_stream::<f32, _, _>(
        in_cfg,
        move |data, _| {
            got.store(true, Relaxed);
            let mut b = b.lock().unwrap();
            if interleaved {
                // `left` sobrevive entre callbacks: um bloco ímpar não pode trocar L com R.
                let swap = s.swap_lr.load(Relaxed);
                let skip = usize::from(swap != swapped).min(data.len());
                swapped = swap;
                for &x in &data[skip..] {
                    match left.take() {
                        Some(l) => b.push([l, x]),
                        None => left = Some(x),
                    }
                }
            } else {
                for f in data.chunks_exact(in_ch) {
                    b.push([f[0], f[in_ch.min(2) - 1]]);
                }
            }
        },
        on_error(),
        None,
    )?;

    let (b, s) = (buffer.clone(), shared.clone());
    let out_stream = output.build_output_stream::<f32, _, _>(
        out_cfg,
        move |data, _| {
            let gain = f32::from_bits(s.gain.load(Relaxed));
            let mut b = b.lock().unwrap();
            for out in data.chunks_exact_mut(out_ch) {
                let [l, r] = b.next().map(|v| v * gain);
                out.fill(0.0);
                if out_ch == 1 {
                    out[0] = (l + r) * 0.5;
                } else {
                    out[0] = l;
                    out[1] = r;
                }
            }
        },
        on_error(),
        None,
    )?;

    in_stream.play()?;
    out_stream.play()?;

    let out_name = output.description()?.name().to_owned();
    // Ao tirar o USB, o WASAPI só para de sinalizar e o cpal espera para sempre, sem erro.
    let mut last_input = Instant::now();
    while !failed.load(Relaxed) && last_input.elapsed() < INPUT_TIMEOUT {
        std::thread::sleep(Duration::from_millis(500));
        if received.swap(false, Relaxed) {
            last_input = Instant::now();
        }
        let (ms, peak) = {
            let mut b = buffer.lock().unwrap();
            (b.queue.len() as f32 * 1000.0 / in_rate as f32, std::mem::take(&mut b.peak))
        };
        let level = if peak < 0.0005 { "silêncio".into() } else { format!("pico {:.0} dB", 20.0 * peak.log10()) };
        *shared.audio_status.lock().unwrap() =
            format!("{out_name}, {} kHz estéreo, buffer {ms:.0} ms, {level}", in_rate / 1000);
        if host.default_output_device().and_then(|d| d.id().ok()).as_ref() != Some(&output_id) {
            return Ok(()); // saída padrão mudou: reabre nela
        }
    }
    Err("dispositivo de áudio desconectado".into())
}

/// Fila com resampler linear. Entrada e saída têm relógios distintos, então a velocidade é
/// ajustada em até ±0,5% para manter a fila perto do alvo sem estalos nem atraso crescente.
// ponytail: interpolação linear; trocar por sinc (crate rubato) se 48→44,1 kHz soar mal.
struct Resampler {
    queue: VecDeque<Frame>,
    ratio: f64,
    target: f64,
    level: f64,
    pos: f64,
    playing: bool,
    peak: f32,
}

impl Resampler {
    fn new(in_rate: u32, out_rate: u32) -> Self {
        let target = in_rate as f64 * TARGET_LATENCY;
        Self {
            queue: VecDeque::new(),
            ratio: in_rate as f64 / out_rate as f64,
            target,
            level: target,
            pos: 0.0,
            playing: false,
            peak: 0.0,
        }
    }

    fn push(&mut self, f: Frame) {
        self.peak = self.peak.max(f[0].abs()).max(f[1].abs());
        self.queue.push_back(f);
        // Saída travou por um tempo: descarta o atraso acumulado.
        if self.queue.len() as f64 > self.target * 4.0 {
            let excess = self.queue.len() - self.target as usize;
            self.queue.drain(..excess);
        }
    }

    fn next(&mut self) -> Frame {
        if !self.playing {
            if (self.queue.len() as f64) < self.target {
                return [0.0; 2];
            }
            self.playing = true;
            self.level = self.target;
        }
        if self.queue.len() < 3 {
            self.playing = false; // esvaziou: silêncio até encher de novo
            return [0.0; 2];
        }
        let (a, b, t) = (self.queue[0], self.queue[1], self.pos as f32);
        let out = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];

        self.level += (self.queue.len() as f64 - self.level) * 0.0001;
        let drift = ((self.level - self.target) / self.target * 0.01).clamp(-0.005, 0.005);
        self.pos += self.ratio * (1.0 + drift);
        while self.pos >= 1.0 && !self.queue.is_empty() {
            self.queue.pop_front();
            self.pos -= 1.0;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 60 s com relógio de entrada 0,1% rápido/lento: buffer estável e nenhuma interrupção.
    #[test]
    fn compensa_diferenca_de_relogio() {
        for (out_rate, in_per_10ms) in [(48_000, 480.48), (48_000, 479.52), (44_100, 480.48)] {
            let mut r = Resampler::new(48_000, out_rate);
            let (mut owed, mut gaps) = (0.0, 0);
            for tick in 0..6000 {
                owed += in_per_10ms;
                while owed >= 1.0 {
                    r.push([0.5, -0.5]);
                    owed -= 1.0;
                }
                for _ in 0..out_rate / 100 {
                    let f = r.next();
                    if tick > 10 && f != [0.5, -0.5] {
                        gaps += 1;
                    }
                }
            }
            let ms = r.queue.len() as f64 / 48.0;
            assert_eq!(gaps, 0, "saída {out_rate}");
            assert!((15.0..80.0).contains(&ms), "buffer {ms} ms");
        }
    }
}
