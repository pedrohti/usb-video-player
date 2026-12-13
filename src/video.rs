//! Captura MJPEG do adaptador via Media Foundation e decodifica para RGBA.

use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, ColorImage};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Power::{
    ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
};
use windows::core::PWSTR;
use zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
use zune_jpeg::JpegDecoder;

use crate::{MODES, Shared};

const DEVICE_NAME: &str = "USB Video";
const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Roda para sempre: reabre o dispositivo quando ele cai ou quando a resolução muda.
pub fn run(shared: Arc<Shared>, ctx: egui::Context) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        // Impede a tela de apagar enquanto o player está aberto.
        SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
    }
    loop {
        if let Err(e) = capture(&shared, &ctx) {
            *shared.frame.lock().unwrap() = None;
            shared.video_lost.store(true, Relaxed);
            *shared.video_status.lock().unwrap() = format!("{e} (tentando de novo...)");
            ctx.request_repaint();
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

/// Encerra o dispositivo em qualquer saída de `capture`.
struct Source(IMFMediaSource);
impl Drop for Source {
    fn drop(&mut self) {
        let _ = unsafe { self.0.Shutdown() };
    }
}

fn find_device() -> Result<Source> {
    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.ok_or("MFCreateAttributes falhou")?;
        attrs.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;

        let (mut list, mut count) = (std::ptr::null_mut(), 0);
        MFEnumDeviceSources(&attrs, &mut list, &mut count)?;
        let mut found = None;
        for i in 0..count as usize {
            // `take` assume a referência de cada item, liberada no fim da iteração.
            let Some(dev) = (*list.add(i)).take() else { continue };
            let (mut name, mut len) = (PWSTR::null(), 0);
            if dev
                .GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &mut name, &mut len)
                .is_ok()
            {
                if found.is_none() && name.to_string().is_ok_and(|n| n == DEVICE_NAME) {
                    found = Some(dev);
                }
                CoTaskMemFree(Some(name.0 as _));
            }
        }
        CoTaskMemFree(Some(list as _));

        let dev = found.ok_or_else(|| format!("\"{DEVICE_NAME}\" não encontrado"))?;
        Ok(Source(dev.ActivateObject()?))
    }
}

/// Tipo nativo MJPEG na resolução pedida, com a maior taxa de quadros.
fn find_format(reader: &IMFSourceReader, width: u32, height: u32) -> Result<IMFMediaType> {
    let size = (width as u64) << 32 | height as u64;
    let mut best: Option<(f64, IMFMediaType)> = None;
    for i in 0.. {
        let Ok(t) = (unsafe { reader.GetNativeMediaType(STREAM, i) }) else { break };
        let (subtype, frame_size, rate) = unsafe {
            (t.GetGUID(&MF_MT_SUBTYPE)?, t.GetUINT64(&MF_MT_FRAME_SIZE)?, t.GetUINT64(&MF_MT_FRAME_RATE)?)
        };
        let fps = (rate >> 32) as f64 / (rate as u32).max(1) as f64;
        if subtype == MFVideoFormat_MJPG
            && frame_size == size
            && best.as_ref().is_none_or(|(b, _)| fps > *b)
        {
            best = Some((fps, t));
        }
    }
    Ok(best.ok_or_else(|| format!("sem MJPEG {width}x{height}"))?.1)
}

fn capture(shared: &Shared, ctx: &egui::Context) -> Result<()> {
    let mode = shared.mode.load(Relaxed);
    let (width, height, _) = MODES[mode];

    let source = find_device()?;
    let reader = unsafe {
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs = attrs.ok_or("MFCreateAttributes falhou")?;
        attrs.SetUINT32(&MF_LOW_LATENCY, 1)?;
        MFCreateSourceReaderFromMediaSource(&source.0, &attrs)?
    };
    let format = find_format(&reader, width, height)?;
    unsafe { reader.SetCurrentMediaType(STREAM, None, &format)? };

    let (mut frames, mut decode_time, mut since) = (0u32, Duration::ZERO, Instant::now());
    while shared.mode.load(Relaxed) == mode {
        let (mut flags, mut sample) = (0u32, None);
        unsafe { reader.ReadSample(STREAM, 0, None, Some(&mut flags), None, Some(&mut sample))? };
        if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) as u32 != 0 {
            return Err("captura interrompida".into());
        }
        let Some(sample) = sample else { continue };

        let start = Instant::now();
        // Quadros vazios (4 bytes, comuns no MS2109 em 1080p) ou corrompidos são pulados.
        if let Some(image) = decode_sample(&sample)? {
            *shared.frame.lock().unwrap() = Some(image);
            shared.video_lost.store(false, Relaxed);
            ctx.request_repaint();
            frames += 1;
            decode_time += start.elapsed();
        }

        let elapsed = since.elapsed();
        if elapsed >= Duration::from_secs(1) {
            *shared.video_status.lock().unwrap() = format!(
                "{width}x{height}, {:.0} fps, decode {:.1} ms",
                frames as f32 / elapsed.as_secs_f32(),
                decode_time.as_secs_f32() * 1000.0 / frames.max(1) as f32,
            );
            (frames, decode_time, since) = (0, Duration::ZERO, Instant::now());
        }
    }
    Ok(())
}

fn decode_sample(sample: &IMFSample) -> Result<Option<ColorImage>> {
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut ptr, mut len) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut ptr, None, Some(&mut len))?;
        let image = decode(std::slice::from_raw_parts(ptr, len as usize));
        buffer.Unlock()?;
        Ok(image)
    }
}

fn decode(jpeg: &[u8]) -> Option<ColorImage> {
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return None;
    }
    let options = DecoderOptions::new_fast().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
    decoder.decode_headers().ok()?;
    let (w, h) = decoder.dimensions()?;
    let mut image = ColorImage::filled([w, h], Color32::BLACK);
    decoder.decode_into(image.as_raw_mut()).ok()?;
    Some(image)
}

#[cfg(test)]
mod tests {
    #[test]
    fn pula_quadros_vazios_e_corrompidos() {
        assert!(super::decode(&[]).is_none());
        assert!(super::decode(&[0, 0, 0, 0]).is_none());
        assert!(super::decode(&[0xFF, 0xD8, 0xFF, 0xD9]).is_none());
    }
}
