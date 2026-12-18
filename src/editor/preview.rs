use std::time::Instant;

use eframe::egui::{
    self, Color32, ColorImage, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, TextureOptions,
    Vec2,
};
use tiny_skia::Pixmap;

use crate::config::model::Profile;
use crate::editor::theme::{
    pill_button, BG_CARD, BORDER_STRONG, BORDER_SUBTLE, TEXT_MUTED, TEXT_SECONDARY,
};
use crate::renderer::assets::LoadedAsset;
use crate::renderer::skia::{render_crosshair_rgba, RenderState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewBackdrop {
    DarkCoD,
    BrightSky,
    Foliage,
}

impl PreviewBackdrop {
    pub fn label(self) -> &'static str {
        match self {
            Self::DarkCoD => "CoD Oscuro",
            Self::BrightSky => "Cielo Claro",
            Self::Foliage => "Mapa Verde",
        }
    }
}

pub struct CrosshairPreviewWidget {
    pub backdrop: PreviewBackdrop,
    pub bloom_px: f32,
    pub is_firing: bool,
    pub is_ads: bool,
    pub ads_preview_locked: bool,
    last_frame: Instant,
    cached_tex: Option<TextureHandle>,
    cached_loupe_tex: Option<TextureHandle>,
    cached_hash: u64,
}

impl Default for CrosshairPreviewWidget {
    fn default() -> Self {
        Self {
            backdrop: PreviewBackdrop::DarkCoD,
            bloom_px: 0.0,
            is_firing: false,
            is_ads: false,
            ads_preview_locked: false,
            last_frame: Instant::now(),
            cached_tex: None,
            cached_loupe_tex: None,
            cached_hash: 0,
        }
    }
}

impl CrosshairPreviewWidget {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        profile: &Profile,
        asset: Option<&LoadedAsset>,
        force_redraw: bool,
    ) {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.001, 0.05);
        self.last_frame = now;

        let bloom_cfg = &profile.hipfire.bloom;
        if self.is_firing && bloom_cfg.enabled {
            self.bloom_px = (self.bloom_px + bloom_cfg.fire_impulse * 2.5 * dt)
                .min(bloom_cfg.hold_max_spread);
            ui.ctx().request_repaint();
        } else if self.bloom_px > 0.0 {
            self.bloom_px *= (-bloom_cfg.recovery_speed.max(1.0) * dt).exp();
            if self.bloom_px < 0.05 {
                self.bloom_px = 0.0;
            } else {
                ui.ctx().request_repaint();
            }
        }

        let in_ads = self.is_ads || self.ads_preview_locked;
        let state = RenderState {
            bloom_px: self.bloom_px,
            is_firing: self.is_firing,
            is_ads: in_ads,
        };

        let avail_w = ui.available_width().max(240.0);
        let canvas_size = Vec2::new(avail_w, (avail_w * 0.72).clamp(210.0, 290.0));
        let (rect, response) = ui.allocate_exact_size(canvas_size, Sense::click_and_drag());

        // Interactive LMB bloom + RMB ADS on the preview pad
        if response.hovered() {
            let l_down = ui.input(|i| i.pointer.primary_down());
            let l_pressed = ui.input(|i| i.pointer.primary_pressed());
            let r_down = ui.input(|i| i.pointer.secondary_down());
            if l_pressed && bloom_cfg.enabled {
                self.bloom_px =
                    (self.bloom_px + bloom_cfg.fire_impulse).min(bloom_cfg.hold_max_spread);
            }
            self.is_firing = l_down;
            self.is_ads = r_down;
            if l_down || l_pressed {
                ui.ctx().request_repaint();
            }
        } else {
            self.is_firing = false;
            self.is_ads = false;
        }

        // Paint backdrop
        let painter = ui.painter_at(rect);
        let bg_color = match self.backdrop {
            PreviewBackdrop::DarkCoD => Color32::from_rgb(18, 22, 31),
            PreviewBackdrop::BrightSky => Color32::from_rgb(142, 192, 232),
            PreviewBackdrop::Foliage => Color32::from_rgb(42, 70, 44),
        };
        painter.rect_filled(rect, 8.0, bg_color);
        painter.rect_stroke(
            rect,
            8.0,
            Stroke::new(1.0, BORDER_SUBTLE),
            egui::StrokeKind::Inside,
        );

        // Subtle target silhouette for context
        let center = rect.center();
        if self.backdrop == PreviewBackdrop::DarkCoD {
            painter.rect_filled(
                Rect::from_center_size(center + Vec2::new(0.0, 8.0), Vec2::new(20.0, 44.0)),
                3.0,
                Color32::from_rgb(30, 36, 50),
            );
            painter.circle_filled(
                center - Vec2::new(0.0, 20.0),
                8.0,
                Color32::from_rgb(30, 36, 50),
            );
        }

        // Render crosshair via tiny-skia (exact same engine as overlay)
        let state_hash = (self.bloom_px.to_bits() as u64)
            ^ ((self.is_firing as u64) << 33)
            ^ ((in_ads as u64) << 34)
            ^ ((self.backdrop as u64) << 35);

        if force_redraw || self.cached_tex.is_none() || self.cached_hash != state_hash {
            self.cached_hash = state_hash;
            let pix = render_crosshair_rgba(profile, state, asset);
            let img = pixmap_to_color_image(&pix);
            let loupe_img = extract_center_loupe(&pix, bg_color, 16);

            let tex = ui
                .ctx()
                .load_texture("dashx_preview", img, TextureOptions::NEAREST);
            let loupe_tex =
                ui.ctx()
                    .load_texture("dashx_loupe", loupe_img, TextureOptions::NEAREST);
            self.cached_tex = Some(tex);
            self.cached_loupe_tex = Some(loupe_tex);
        }

        if let Some(ref tex) = self.cached_tex {
            let sz = tex.resolution_vec2();
            let img_rect = Rect::from_center_size(center, sz);
            painter.image(
                tex.id(),
                img_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }

        // Subtle corner state pill
        let mode_text = if in_ads { "ADS" } else { "Cadera" };
        painter.text(
            Pos2::new(rect.left() + 10.0, rect.top() + 10.0),
            egui::Align2::LEFT_TOP,
            mode_text,
            egui::FontId::proportional(11.0),
            if self.backdrop == PreviewBackdrop::BrightSky {
                Color32::from_rgb(35, 45, 60)
            } else {
                TEXT_SECONDARY
            },
        );

        // Draw 8x center pixel loupe in bottom-right corner
        if let Some(ref ltex) = self.cached_loupe_tex {
            let loupe_size = Vec2::splat(84.0);
            let lrect = Rect::from_min_size(
                Pos2::new(
                    rect.right() - loupe_size.x - 10.0,
                    rect.bottom() - loupe_size.y - 10.0,
                ),
                loupe_size,
            );
            painter.rect_filled(lrect.expand(2.0), 6.0, BG_CARD);
            painter.image(
                ltex.id(),
                lrect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
            painter.rect_stroke(
                lrect.expand(1.0),
                5.0,
                Stroke::new(1.0, BORDER_STRONG),
                egui::StrokeKind::Inside,
            );
        }

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for bg in [
                PreviewBackdrop::DarkCoD,
                PreviewBackdrop::BrightSky,
                PreviewBackdrop::Foliage,
            ] {
                if pill_button(ui, self.backdrop == bg, bg.label()).clicked() {
                    self.backdrop = bg;
                }
            }
        });
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            if pill_button(ui, self.ads_preview_locked, "Fijar vista ADS").clicked() {
                self.ads_preview_locked = !self.ads_preview_locked;
            }
            ui.label(
                RichText::new("Clic izq: bloom · der: ADS")
                    .size(11.0)
                    .color(TEXT_MUTED),
            );
        });
    }
}

pub fn pixmap_to_color_image(pix: &Pixmap) -> ColorImage {
    let w = pix.width() as usize;
    let h = pix.height() as usize;
    let mut pixels = Vec::with_capacity(w * h);
    for px in pix.data().as_chunks::<4>().0 {
        // egui ColorImage expects premultiplied RGBA as Color32
        pixels.push(Color32::from_rgba_premultiplied(px[0], px[1], px[2], px[3]));
    }
    ColorImage::new([w, h], pixels)
}

fn extract_center_loupe(pix: &Pixmap, bg: Color32, patch: usize) -> ColorImage {
    let w = pix.width() as usize;
    let h = pix.height() as usize;
    let start_x = (w / 2).saturating_sub(patch / 2);
    let start_y = (h / 2).saturating_sub(patch / 2);
    let data = pix.data();
    let mut pixels = Vec::with_capacity(patch * patch);

    for py in 0..patch {
        for px_i in 0..patch {
            let x = (start_x + px_i).min(w - 1);
            let y = (start_y + py).min(h - 1);
            let idx = (y * w + x) * 4;
            let a = data[idx + 3] as f32 / 255.0;
            let inv = 1.0 - a;
            let r = (data[idx] as f32 + bg.r() as f32 * inv).min(255.0) as u8;
            let g = (data[idx + 1] as f32 + bg.g() as f32 * inv).min(255.0) as u8;
            let b = (data[idx + 2] as f32 + bg.b() as f32 * inv).min(255.0) as u8;
            pixels.push(Color32::from_rgb(r, g, b));
        }
    }
    ColorImage::new([patch, patch], pixels)
}
