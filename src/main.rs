#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod video;

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Key, ViewportCommand};

/// Modos oferecidos. No MS2109, 1080p "60 fps" entrega só 30 quadros reais; 720p entrega 60.
pub const MODES: [(u32, u32, &str); 2] =
    [(1920, 1080, "1080p (30 fps)"), (1280, 720, "720p (60 fps)")];

const HUD_TIMEOUT: Duration = Duration::from_millis(2500);

/// Estado compartilhado entre UI, thread de vídeo e thread/callbacks de áudio.
#[derive(Default)]
pub struct Shared {
    pub frame: Mutex<Option<egui::ColorImage>>,
    pub mode: AtomicUsize,
    /// Ganho efetivo (f32 em bits), já considerando o mudo.
    pub gain: AtomicU32,
    /// Cada mudança desloca o fluxo de áudio em uma amostra, trocando L com R.
    pub swap_lr: AtomicBool,
    /// Captura caiu: a UI apaga o último quadro em vez de congelar nele.
    pub video_lost: AtomicBool,
    pub video_status: Mutex<String>,
    pub audio_status: Mutex<String>,
}

struct App {
    shared: Arc<Shared>,
    texture: Option<egui::TextureHandle>,
    volume: f32,
    muted: bool,
    last_activity: Instant,
}

impl App {
    fn toggle_fullscreen(ctx: &egui::Context) {
        let on = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!on));
    }

    fn toggle_mode(&self) {
        self.shared.mode.store((self.shared.mode.load(Relaxed) + 1) % MODES.len(), Relaxed);
    }

    fn swap_lr(&self) {
        self.shared.swap_lr.fetch_xor(true, Relaxed);
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.text_edit_focused() {
            return; // digitando o volume
        }
        // Alternadores ignoram a repetição de tecla segurada.
        let pressed = |k| {
            ctx.input(|i| {
                i.events.iter().any(|e| {
                    matches!(e, egui::Event::Key { key, pressed: true, repeat: false, .. } if *key == k)
                })
            })
        };
        if pressed(Key::F) || pressed(Key::F11) {
            Self::toggle_fullscreen(ctx);
        }
        if pressed(Key::Escape) {
            ctx.send_viewport_cmd(ViewportCommand::Fullscreen(false));
        }
        if pressed(Key::M) {
            self.muted = !self.muted;
        }
        if pressed(Key::R) {
            self.toggle_mode();
        }
        if pressed(Key::S) {
            self.swap_lr();
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowUp)) {
            self.volume = (self.volume + 0.05).min(1.0);
        }
        if ctx.input(|i| i.key_pressed(Key::ArrowDown)) {
            self.volume = (self.volume - 0.05).max(0.0);
        }
    }

    fn hud(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button(if self.muted { "Ativar som (M)" } else { "Mudo (M)" }).clicked() {
                self.muted = !self.muted;
            }
            ui.add(
                egui::Slider::new(&mut self.volume, 0.0..=1.0)
                    .text("Volume")
                    .custom_formatter(|v, _| format!("{:.0}%", v * 100.0))
                    .custom_parser(|s| Some(s.trim().trim_end_matches('%').trim().parse::<f64>().ok()? / 100.0)),
            );
            let mode = self.shared.mode.load(Relaxed);
            if ui.button(format!("{} (R)", MODES[mode].2)).clicked() {
                self.toggle_mode();
            }
            if ui.button("Trocar L/R (S)").clicked() {
                self.swap_lr();
            }
            if ui.button("Tela cheia (F)").clicked() {
                Self::toggle_fullscreen(ui.ctx());
            }
        });
        ui.label(format!("Vídeo: {}", self.shared.video_status.lock().unwrap()));
        ui.label(format!("Áudio: {}", self.shared.audio_status.lock().unwrap()));
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.shortcuts(&ctx);

        if self.shared.video_lost.load(Relaxed) {
            self.texture = None;
        }
        if let Some(image) = self.shared.frame.lock().unwrap().take() {
            let opts = egui::TextureOptions::LINEAR;
            match &mut self.texture {
                Some(t) => t.set(image, opts),
                None => self.texture = Some(ctx.load_texture("video", image, opts)),
            }
        }

        let area = ui.max_rect();
        ui.painter().rect_filled(area, 0.0, Color32::BLACK);
        if let Some(t) = &self.texture {
            let size = t.resolution_vec2();
            let scale = (area.width() / size.x).min(area.height() / size.y);
            egui::Image::new((t.id(), size))
                .paint_at(ui, egui::Rect::from_center_size(area.center(), size * scale));
        }
        if ui.interact(area, egui::Id::unique("video"), egui::Sense::click()).double_clicked() {
            Self::toggle_fullscreen(&ctx);
        }

        // Controles aparecem com qualquer interação e somem sozinhos.
        if ctx.input(|i| !i.events.is_empty()) {
            self.last_activity = Instant::now();
        }
        if self.last_activity.elapsed() < HUD_TIMEOUT || self.texture.is_none() {
            egui::Area::new(egui::Id::unique("hud"))
                .anchor(egui::Align2::CENTER_BOTTOM, [0.0, -16.0])
                .show(&ctx, |ui| {
                    egui::Frame::popup(ui.style()).show(ui, |ui| self.hud(ui));
                });
            ctx.request_repaint_after(Duration::from_millis(250));
        } else {
            ctx.set_cursor_icon(egui::CursorIcon::None);
        }

        let gain = if self.muted { 0.0 } else { self.volume };
        self.shared.gain.store(gain.to_bits(), Relaxed);
    }
}

fn main() -> eframe::Result {
    let shared = Arc::new(Shared::default());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 720.0]),
        ..Default::default()
    };
    eframe::run_native(
        "USB Video",
        options,
        Box::new(move |cc| {
            let (s, ctx) = (shared.clone(), cc.egui_ctx.clone());
            std::thread::spawn(move || video::run(s, ctx));
            let s = shared.clone();
            std::thread::spawn(move || audio::run(s));
            Ok(Box::new(App {
                shared,
                texture: None,
                volume: 1.0,
                muted: false,
                last_activity: Instant::now(),
            }))
        }),
    )
}
