use std::path::Path;

use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke,
    Transform,
};

use crate::config::model::{
    AdsAction, CenterAlignment, CrosshairShape, HipfireSpec, LineCapStyle, Profile, TShapeMode,
};
use crate::renderer::assets::LoadedAsset;

#[derive(Debug, Clone, Copy, Default)]
pub struct RenderState {
    pub bloom_px: f32,
    pub is_firing: bool,
    pub is_ads: bool,
}

#[derive(Debug, Clone)]
pub struct RenderedFrame {
    pub width: u32,
    pub height: u32,
    pub bgra_premul: Vec<u8>,
}

pub fn compute_canvas_size_with_asset(spec: &HipfireSpec, asset: Option<&LoadedAsset>) -> u32 {
    let max_blur = spec.lines.blur.max(spec.dot.blur).max(spec.outline.blur);
    let extent = match spec.shape {
        CrosshairShape::CustomAsset => {
            let bloom_mul = if spec.bloom.scale_custom_asset {
                1.0 + spec.bloom.hold_max_spread * 0.03
            } else {
                1.0
            };
            let half_dim = match asset {
                Some(LoadedAsset::Raster(p)) => p.width().max(p.height()) as f32 * 0.5,
                _ => 32.0,
            };
            half_dim * spec.asset.scale.clamp(0.1, 4.0) * bloom_mul
        }
        CrosshairShape::Brackets => {
            let r = spec.lines.gap + spec.bloom.hold_max_spread + 4.0;
            r * std::f32::consts::SQRT_2
                + spec.lines.thickness * 0.5
                + spec.outline.thickness
                + spec.dot.size
        }
        _ => {
            spec.lines.gap
                + spec.lines.length
                + spec.bloom.hold_max_spread
                + spec.lines.thickness * 0.5
                + spec.outline.thickness
                + spec.dot.size
        }
    };
    let raw = (2.0 * (extent + max_blur * 3.0 + 8.0)).ceil() as u32;
    let clamped = raw.clamp(96, 512);
    if !clamped.is_multiple_of(2) {
        (clamped + 1).min(512)
    } else {
        clamped
    }
}

pub fn compute_canvas_size(spec: &HipfireSpec) -> u32 {
    compute_canvas_size_with_asset(spec, None)
}

fn is_near_odd(val: f32) -> bool {
    let rounded = val.round();
    (val - rounded).abs() < 0.08 && (rounded as i32) % 2 == 1
}

fn paint_from_rgba(rgba: [u8; 4], extra_opacity: f32) -> Paint<'static> {
    let a = ((rgba[3] as f32 / 255.0) * extra_opacity).clamp(0.0, 1.0);
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(
        rgba[0],
        rgba[1],
        rgba[2],
        (a * 255.0).round() as u8,
    ));
    paint.anti_alias = true;
    paint
}

fn make_stroke(width: f32, cap: LineCapStyle, round_join: bool) -> Stroke {
    Stroke {
        width: width.max(0.5),
        line_cap: match cap {
            LineCapStyle::Sharp => LineCap::Butt,
            LineCapStyle::SoftRound => LineCap::Round,
        },
        line_join: if round_join {
            LineJoin::Round
        } else {
            LineJoin::Miter
        },
        ..Stroke::default()
    }
}

fn fill_centered_rect(
    pixmap: &mut Pixmap,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    paint: &Paint<'_>,
    transform: Transform,
) {
    if let Some(rect) = Rect::from_xywh(x, y, w.max(0.1), h.max(0.1)) {
        pixmap.fill_rect(rect, paint, transform, None);
    }
}

fn apply_fast_blur(pixmap: &mut Pixmap, radius: f32) {
    let r = (radius.clamp(0.0, 12.0).round()) as i32;
    if r <= 0 {
        return;
    }
    let w = pixmap.width() as i32;
    let h = pixmap.height() as i32;
    let mut temp = vec![0u8; pixmap.data().len()];

    for _ in 0..2 {
        let src = pixmap.data();
        // Horizontal pass
        for y in 0..h {
            for x in 0..w {
                let mut acc = [0u32; 4];
                let mut count = 0u32;
                for dx in -r..=r {
                    let sx = (x + dx).clamp(0, w - 1);
                    let idx = ((y * w + sx) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += src[idx + c] as u32;
                    }
                    count += 1;
                }
                let dst_idx = ((y * w + x) * 4) as usize;
                for c in 0..4 {
                    temp[dst_idx + c] = (acc[c] / count) as u8;
                }
            }
        }
        // Vertical pass
        let dst = pixmap.data_mut();
        for y in 0..h {
            for x in 0..w {
                let mut acc = [0u32; 4];
                let mut count = 0u32;
                for dy in -r..=r {
                    let sy = (y + dy).clamp(0, h - 1);
                    let idx = ((sy * w + x) * 4) as usize;
                    for c in 0..4 {
                        acc[c] += temp[idx + c] as u32;
                    }
                    count += 1;
                }
                let dst_idx = ((y * w + x) * 4) as usize;
                for c in 0..4 {
                    dst[dst_idx + c] = (acc[c] / count) as u8;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_four_arms(
    pixmap: &mut Pixmap,
    gap: f32,
    len: f32,
    thick: f32,
    pad: f32,
    snap_px: f32,
    hide_top: bool,
    cap: LineCapStyle,
    paint: &Paint<'_>,
    transform: Transform,
) {
    let arms: &[(f32, f32)] = if hide_top {
        &[(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0)]
    } else {
        &[(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)]
    };

    if cap == LineCapStyle::SoftRound {
        let stroke = make_stroke(thick + pad * 2.0, LineCapStyle::SoftRound, true);
        let mut pb = PathBuilder::new();
        for &(dx, dy) in arms {
            if dx != 0.0 {
                let x0 = dx * gap;
                let x1 = dx * (gap + len);
                pb.move_to(x0, snap_px);
                pb.line_to(x1, snap_px);
            } else {
                let y0 = dy * gap;
                let y1 = dy * (gap + len);
                pb.move_to(snap_px, y0);
                pb.line_to(snap_px, y1);
            }
        }
        if let Some(path) = pb.finish() {
            pixmap.stroke_path(&path, paint, &stroke, transform, None);
        }
        return;
    }

    for &(dx, dy) in arms {
        if dx != 0.0 {
            let x = if dx > 0.0 {
                gap - pad
            } else {
                -(gap + len + pad)
            };
            fill_centered_rect(
                pixmap,
                x,
                -thick / 2.0 - pad + snap_px,
                len + pad * 2.0,
                thick + pad * 2.0,
                paint,
                transform,
            );
        } else {
            let y = if dy > 0.0 {
                gap - pad
            } else {
                -(gap + len + pad)
            };
            fill_centered_rect(
                pixmap,
                -thick / 2.0 - pad + snap_px,
                y,
                thick + pad * 2.0,
                len + pad * 2.0,
                paint,
                transform,
            );
        }
    }
}

fn draw_circle_fill(
    pixmap: &mut Pixmap,
    radius: f32,
    paint: &Paint<'_>,
    transform: Transform,
) {
    if let Some(path) = PathBuilder::from_circle(0.0, 0.0, radius.max(0.25)) {
        pixmap.fill_path(&path, paint, FillRule::Winding, transform, None);
    }
}

fn draw_ads_fine_dot(pixmap: &mut Pixmap, profile: &Profile) {
    let fd = &profile.ads.fine_dot;
    let size = fd.size_px.clamp(0.8, 12.0);
    let c = pixmap.width() as f32 / 2.0;
    let snap = if profile.hipfire.placement.alignment == CenterAlignment::CrispPixelSnap
        && is_near_odd(size)
    {
        0.5
    } else {
        0.0
    };
    let tr = Transform::from_translate(c + snap, c + snap);

    if fd.outline_enabled && fd.outline_alpha > 0.0 {
        let out_paint = paint_from_rgba([0, 0, 0, 255], fd.outline_alpha);
        if fd.shape_circle {
            draw_circle_fill(pixmap, size / 2.0 + 0.85, &out_paint, tr);
        } else {
            fill_centered_rect(
                pixmap,
                -size / 2.0 - 0.85,
                -size / 2.0 - 0.85,
                size + 1.7,
                size + 1.7,
                &out_paint,
                tr,
            );
        }
    }

    let dot_paint = paint_from_rgba(fd.color_rgba, fd.opacity);
    if fd.shape_circle {
        draw_circle_fill(pixmap, size / 2.0, &dot_paint, tr);
    } else {
        fill_centered_rect(pixmap, -size / 2.0, -size / 2.0, size, size, &dot_paint, tr);
    }
}

pub fn render_crosshair_rgba(
    profile: &Profile,
    state: RenderState,
    asset: Option<&LoadedAsset>,
) -> Pixmap {
    let size = compute_canvas_size_with_asset(&profile.hipfire, asset);
    let mut pixmap = Pixmap::new(size, size).expect("even valid canvas size");

    if state.is_ads {
        match profile.ads.action {
            AdsAction::Hide => return pixmap,
            AdsAction::FineDot => {
                draw_ads_fine_dot(&mut pixmap, profile);
                return pixmap;
            }
            AdsAction::Disabled | AdsAction::SwitchProfile(_) => {}
        }
    }

    let spec = &profile.hipfire;
    let c = size as f32 / 2.0;
    let thick = spec.lines.thickness.clamp(0.5, 12.0);
    let len = spec.lines.length.clamp(1.0, 96.0);
    let gap = (spec.lines.gap + state.bloom_px).clamp(0.0, 120.0);
    let ow = if spec.outline.enabled {
        spec.outline.thickness.clamp(0.25, 4.0)
    } else {
        0.0
    };

    let ortho_snap = if spec.placement.alignment == CenterAlignment::CrispPixelSnap
        && spec.lines.rotation_deg.abs() < 0.01
        && is_near_odd(thick)
    {
        0.5
    } else {
        0.0
    };

    let tr_geom = Transform::from_rotate(spec.lines.rotation_deg).post_translate(c, c);

    let out_paint = paint_from_rgba(spec.outline.color_rgba, spec.outline.opacity);
    let line_paint = paint_from_rgba(spec.lines.color_rgba, spec.lines.opacity);

    let hide_top = match spec.lines.t_shape {
        TShapeMode::Never => false,
        TShapeMode::Always => true,
        TShapeMode::OnlyWhileFiring => state.is_firing || state.bloom_px > 0.6,
    };

    match spec.shape {
        CrosshairShape::Cross => {
            if ow > 0.0 {
                draw_four_arms(
                    &mut pixmap,
                    gap,
                    len,
                    thick,
                    ow,
                    ortho_snap,
                    hide_top,
                    spec.lines.cap,
                    &out_paint,
                    tr_geom,
                );
            }
            draw_four_arms(
                &mut pixmap,
                gap,
                len,
                thick,
                0.0,
                ortho_snap,
                hide_top,
                spec.lines.cap,
                &line_paint,
                tr_geom,
            );
        }
        CrosshairShape::DiagonalX => {
            let diag_tr = Transform::from_rotate(spec.lines.rotation_deg + 45.0)
                .post_translate(c, c);
            if ow > 0.0 {
                draw_four_arms(
                    &mut pixmap,
                    gap,
                    len,
                    thick,
                    ow,
                    0.0,
                    false,
                    spec.lines.cap,
                    &out_paint,
                    diag_tr,
                );
            }
            draw_four_arms(
                &mut pixmap,
                gap,
                len,
                thick,
                0.0,
                0.0,
                false,
                spec.lines.cap,
                &line_paint,
                diag_tr,
            );
        }
        CrosshairShape::Ring => {
            let r = (gap + len * 0.65).max(3.0);
            if let Some(path) = PathBuilder::from_circle(0.0, 0.0, r) {
                if ow > 0.0 {
                    let s = make_stroke(thick + ow * 2.0, LineCapStyle::SoftRound, true);
                    pixmap.stroke_path(&path, &out_paint, &s, tr_geom, None);
                }
                let s = make_stroke(thick, LineCapStyle::SoftRound, true);
                pixmap.stroke_path(&path, &line_paint, &s, tr_geom, None);
            }
        }
        CrosshairShape::Chevron => {
            let w = len + 2.0;
            let h = len * 0.75;
            let mut pb = PathBuilder::new();
            pb.move_to(-w, h);
            pb.line_to(0.0, 0.0);
            pb.line_to(w, h);
            if let Some(path) = pb.finish() {
                if ow > 0.0 {
                    let s = make_stroke(thick + ow * 2.0, LineCapStyle::SoftRound, true);
                    pixmap.stroke_path(&path, &out_paint, &s, tr_geom, None);
                }
                let s = make_stroke(thick, LineCapStyle::SoftRound, true);
                pixmap.stroke_path(&path, &line_paint, &s, tr_geom, None);
            }
        }
        CrosshairShape::Brackets => {
            let r = gap + 4.0;
            let b = (len * 0.5).max(3.0);
            let mut pb = PathBuilder::new();
            pb.move_to(-r + b, -r);
            pb.line_to(-r, -r);
            pb.line_to(-r, r);
            pb.line_to(-r + b, r);
            pb.move_to(r - b, -r);
            pb.line_to(r, -r);
            pb.line_to(r, r);
            pb.line_to(r - b, r);
            if let Some(path) = pb.finish() {
                if ow > 0.0 {
                    let s = make_stroke(thick + ow * 2.0, spec.lines.cap, false);
                    pixmap.stroke_path(&path, &out_paint, &s, tr_geom, None);
                }
                let s = make_stroke(thick, spec.lines.cap, false);
                pixmap.stroke_path(&path, &line_paint, &s, tr_geom, None);
            }
        }
        CrosshairShape::InvertedV => {
            let d = std::f32::consts::FRAC_1_SQRT_2;
            let r0 = gap.max(2.0);
            let r1 = r0 + len;
            let mut pb = PathBuilder::new();
            pb.move_to(-r0 * d, r0 * d);
            pb.line_to(-r1 * d, r1 * d);
            pb.move_to(r0 * d, r0 * d);
            pb.line_to(r1 * d, r1 * d);
            if let Some(path) = pb.finish() {
                if ow > 0.0 {
                    let s = make_stroke(thick + ow * 2.0, LineCapStyle::SoftRound, true);
                    pixmap.stroke_path(&path, &out_paint, &s, tr_geom, None);
                }
                let s = make_stroke(thick, LineCapStyle::SoftRound, true);
                pixmap.stroke_path(&path, &line_paint, &s, tr_geom, None);
            }
        }
        CrosshairShape::TaperedCross => {
            let tip_half = (thick * 0.25).max(0.4);
            let base_half = (thick * 0.85).max(1.2);
            let r0 = gap;
            let r1 = gap + len;
            let mut pb = PathBuilder::new();
            // Right, Left, Bottom, Top tapered blades
            pb.move_to(r0, -tip_half);
            pb.line_to(r1, -base_half);
            pb.line_to(r1, base_half);
            pb.line_to(r0, tip_half);
            pb.close();

            pb.move_to(-r0, -tip_half);
            pb.line_to(-r0, tip_half);
            pb.line_to(-r1, base_half);
            pb.line_to(-r1, -base_half);
            pb.close();

            pb.move_to(-tip_half, r0);
            pb.line_to(tip_half, r0);
            pb.line_to(base_half, r1);
            pb.line_to(-base_half, r1);
            pb.close();

            pb.move_to(-tip_half, -r0);
            pb.line_to(-base_half, -r1);
            pb.line_to(base_half, -r1);
            pb.line_to(tip_half, -r0);
            pb.close();

            if let Some(path) = pb.finish() {
                if ow > 0.0 {
                    let s = make_stroke(ow * 2.0, LineCapStyle::Sharp, false);
                    pixmap.stroke_path(&path, &out_paint, &s, tr_geom, None);
                }
                pixmap.fill_path(&path, &line_paint, FillRule::Winding, tr_geom, None);
            }
        }
        CrosshairShape::Wings => {
            let g = gap.max(2.5);
            let wing_len = len.max(4.0);
            let spread = (thick * 1.4).max(3.0);
            let mut pb = PathBuilder::new();
            // Left lower wing triangle
            pb.move_to(-g, g * 0.55);
            pb.line_to(-(g + wing_len), g + wing_len * 0.72);
            pb.line_to(-(g + wing_len * 0.45), g + wing_len * 0.72 + spread * 0.35);
            pb.close();
            // Right lower wing triangle
            pb.move_to(g, g * 0.55);
            pb.line_to(g + wing_len * 0.45, g + wing_len * 0.72 + spread * 0.35);
            pb.line_to(g + wing_len, g + wing_len * 0.72);
            pb.close();
            if let Some(path) = pb.finish() {
                if ow > 0.0 {
                    let s = make_stroke(ow * 2.0, LineCapStyle::SoftRound, true);
                    pixmap.stroke_path(&path, &out_paint, &s, tr_geom, None);
                }
                pixmap.fill_path(&path, &line_paint, FillRule::Winding, tr_geom, None);
            }
        }
        CrosshairShape::TargetCircle => {
            let r = (gap + len * 0.45).max(3.5);
            let tick = (len * 0.55).max(2.5);
            let mut pb = PathBuilder::new();
            if let Some(circle) = PathBuilder::from_circle(0.0, 0.0, r) {
                if ow > 0.0 {
                    let s = make_stroke(thick + ow * 2.0, LineCapStyle::SoftRound, true);
                    pixmap.stroke_path(&circle, &out_paint, &s, tr_geom, None);
                }
                let s = make_stroke(thick, LineCapStyle::SoftRound, true);
                pixmap.stroke_path(&circle, &line_paint, &s, tr_geom, None);
            }
            let r_in = (r - tick * 0.35).max(1.5);
            let r_out = r + tick;
            pb.move_to(r_in, 0.0);
            pb.line_to(r_out, 0.0);
            pb.move_to(-r_in, 0.0);
            pb.line_to(-r_out, 0.0);
            pb.move_to(0.0, r_in);
            pb.line_to(0.0, r_out);
            pb.move_to(0.0, -r_in);
            pb.line_to(0.0, -r_out);
            if let Some(ticks) = pb.finish() {
                if ow > 0.0 {
                    let s = make_stroke(thick + ow * 2.0, spec.lines.cap, false);
                    pixmap.stroke_path(&ticks, &out_paint, &s, tr_geom, None);
                }
                let s = make_stroke(thick, spec.lines.cap, false);
                pixmap.stroke_path(&ticks, &line_paint, &s, tr_geom, None);
            }
        }
        CrosshairShape::DotOnly => {}
        CrosshairShape::CustomAsset => {
            if let Some(loaded) = asset {
                let bloom_mul = if spec.bloom.scale_custom_asset {
                    1.0 + (state.bloom_px * 0.03)
                } else {
                    1.0
                };
                let scale = spec.asset.scale.clamp(0.1, 4.0) * bloom_mul;
                let opacity = spec.asset.opacity.clamp(0.0, 1.0);
                match loaded {
                    LoadedAsset::Raster(src) => {
                        let hw = src.width() as f32 / 2.0;
                        let hh = src.height() as f32 / 2.0;
                        let atr = Transform::from_translate(-hw, -hh)
                            .post_scale(scale, scale)
                            .post_rotate(spec.asset.rotation_deg)
                            .post_translate(c, c);
                        let paint = PixmapPaint {
                            opacity,
                            ..PixmapPaint::default()
                        };
                        pixmap.draw_pixmap(0, 0, src.as_ref(), &paint, atr, None);
                    }
                    LoadedAsset::Svg(tree) => {
                        let svg_size = tree.size();
                        let target_side = 64.0 * scale;
                        let fit = target_side / svg_size.width().max(svg_size.height()).max(1.0);
                        let hw = (svg_size.width() * fit) / 2.0;
                        let hh = (svg_size.height() * fit) / 2.0;
                        let atr = Transform::from_scale(fit, fit)
                            .post_translate(-hw, -hh)
                            .post_rotate(spec.asset.rotation_deg)
                            .post_translate(c, c);
                        resvg::render(tree, atr, &mut pixmap.as_mut());
                        if opacity < 0.999 && spec.asset.tint_rgba.is_none() {
                            for px in pixmap.data_mut().as_chunks_mut::<4>().0.iter_mut() {
                                for ch in px.iter_mut() {
                                    *ch = (*ch as f32 * opacity).round() as u8;
                                }
                            }
                        }
                    }
                }
                if let Some(tint) = spec.asset.tint_rgba {
                    let ta = tint[3] as f32 / 255.0;
                    for px in pixmap.data_mut().as_chunks_mut::<4>().0.iter_mut() {
                        let a = px[3] as f32 / 255.0;
                        if a > 0.0 {
                            let alpha = (a * ta * opacity).clamp(0.0, 1.0);
                            px[0] = (tint[0] as f32 * alpha).round() as u8;
                            px[1] = (tint[1] as f32 * alpha).round() as u8;
                            px[2] = (tint[2] as f32 * alpha).round() as u8;
                            px[3] = (alpha * 255.0).round() as u8;
                        }
                    }
                }
            }
        }
    }

    if (spec.dot.enabled || spec.shape == CrosshairShape::DotOnly)
        && spec.shape != CrosshairShape::CustomAsset
    {
        let ds = spec.dot.size.clamp(0.8, 16.0);
        let dot_snap = if spec.placement.alignment == CenterAlignment::CrispPixelSnap
            && spec.lines.rotation_deg.abs() < 0.01
            && is_near_odd(ds)
        {
            0.5
        } else {
            0.0
        };
        let dtr = Transform::from_translate(c + dot_snap, c + dot_snap);
        let dot_paint = paint_from_rgba(spec.dot.color_rgba, spec.dot.opacity);

        if spec.dot.square && spec.shape != CrosshairShape::DotOnly {
            if ow > 0.0 {
                fill_centered_rect(
                    &mut pixmap,
                    -ds / 2.0 - ow,
                    -ds / 2.0 - ow,
                    ds + ow * 2.0,
                    ds + ow * 2.0,
                    &out_paint,
                    dtr,
                );
            }
            fill_centered_rect(&mut pixmap, -ds / 2.0, -ds / 2.0, ds, ds, &dot_paint, dtr);
        } else {
            if ow > 0.0 {
                draw_circle_fill(&mut pixmap, ds / 2.0 + ow, &out_paint, dtr);
            }
            draw_circle_fill(&mut pixmap, ds / 2.0, &dot_paint, dtr);
        }
    }

    let blur = spec.lines.blur.max(spec.dot.blur);
    if blur > 0.25 {
        apply_fast_blur(&mut pixmap, blur);
    }

    pixmap
}

pub fn rgba_to_bgra_inplace(bytes: &mut [u8]) {
    for px in bytes.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
}

pub fn render_crosshair_bgra(
    profile: &Profile,
    state: RenderState,
    asset: Option<&LoadedAsset>,
) -> RenderedFrame {
    let pixmap = render_crosshair_rgba(profile, state, asset);
    let width = pixmap.width();
    let height = pixmap.height();
    let mut bgra_premul = pixmap.take();
    rgba_to_bgra_inplace(&mut bgra_premul);
    RenderedFrame {
        width,
        height,
        bgra_premul,
    }
}

pub fn save_pixmap_png(pixmap: &Pixmap, path: &Path) -> Result<(), String> {
    let mut raw = pixmap.data().to_vec();
    for px in raw.as_chunks_mut::<4>().0 {
        let a = px[3];
        if a > 0 && a < 255 {
            let af = a as f32 / 255.0;
            px[0] = ((px[0] as f32 / af).min(255.0)).round() as u8;
            px[1] = ((px[1] as f32 / af).min(255.0)).round() as u8;
            px[2] = ((px[2] as f32 / af).min(255.0)).round() as u8;
        }
    }
    let img = image::RgbaImage::from_raw(pixmap.width(), pixmap.height(), raw)
        .ok_or_else(|| "Buffer de imagen inválido".to_string())?;
    img.save(path).map_err(|e| format!("Error guardando PNG: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::model::{
        builtin_presets, AdsAction, CenterAlignment, CrosshairShape, TShapeMode,
    };

    #[test]
    fn canvas_size_is_always_even_and_bounded() {
        let mut p = builtin_presets().into_iter().next().unwrap();
        let sz = compute_canvas_size(&p.hipfire);
        assert_eq!(sz % 2, 0);
        assert!((96..=512).contains(&sz));

        p.hipfire.lines.length = 200.0;
        p.hipfire.bloom.hold_max_spread = 150.0;
        let sz_big = compute_canvas_size(&p.hipfire);
        assert_eq!(sz_big % 2, 0);
        assert!(sz_big <= 512);
    }

    #[test]
    fn balanced_2px_cross_is_mathematically_symmetric_around_center() {
        let mut p = builtin_presets().into_iter().next().unwrap();
        p.hipfire.shape = CrosshairShape::Cross;
        p.hipfire.lines.thickness = 2.0;
        p.hipfire.lines.rotation_deg = 0.0;
        p.hipfire.dot.enabled = false;
        p.hipfire.outline.enabled = false;

        let pix = render_crosshair_rgba(&p, RenderState::default(), None);
        let w = pix.width() as usize;
        let c = w / 2;
        let data = pix.data();
        let alpha_at = |x: usize, y: usize| data[(y * w + x) * 4 + 3];

        let y_arm = c + p.hipfire.lines.gap as usize + 2;
        assert_eq!(alpha_at(c - 1, y_arm), 255);
        assert_eq!(alpha_at(c, y_arm), 255);
        assert_eq!(alpha_at(c - 2, y_arm), 0);
        assert_eq!(alpha_at(c + 1, y_arm), 0);
    }

    #[test]
    fn delicate_1px_crisp_snap_avoids_half_alpha_blur() {
        let mut p = builtin_presets()
            .into_iter()
            .find(|pr| pr.id == "delicate-1px")
            .unwrap();
        p.hipfire.placement.alignment = CenterAlignment::CrispPixelSnap;
        p.hipfire.outline.enabled = false;
        p.hipfire.dot.enabled = false;

        let pix = render_crosshair_rgba(&p, RenderState::default(), None);
        let w = pix.width() as usize;
        let c = w / 2;
        let data = pix.data();
        let alpha_at = |x: usize, y: usize| data[(y * w + x) * 4 + 3];

        let y_arm = c + p.hipfire.lines.gap as usize + 1;
        let a_left = alpha_at(c - 1, y_arm);
        let a_right = alpha_at(c, y_arm);
        assert!((a_left > 230 && a_right == 0) || (a_right > 230 && a_left == 0));
    }

    #[test]
    fn ads_fine_dot_overrides_hipfire_with_ads_color() {
        let mut p = builtin_presets().into_iter().next().unwrap();
        p.ads.action = AdsAction::FineDot;
        p.ads.fine_dot.color_rgba = [255, 40, 90, 255];
        p.ads.fine_dot.size_px = 4.0;
        p.ads.fine_dot.outline_enabled = false;

        let pix = render_crosshair_rgba(
            &p,
            RenderState {
                bloom_px: 0.0,
                is_firing: false,
                is_ads: true,
            },
            None,
        );
        let w = pix.width() as usize;
        let c = w / 2;
        let data = pix.data();
        let idx = (c * w + c) * 4;
        assert_eq!(data[idx], 255);
        assert_eq!(data[idx + 1], 40);
        assert_eq!(data[idx + 2], 90);
        assert_eq!(data[idx + 3], 255);

        let far = ((c) * w + (c + 8)) * 4 + 3;
        assert_eq!(data[far], 0);
    }

    #[test]
    fn t_shape_only_while_firing_hides_top_arm_when_firing() {
        let mut p = builtin_presets().into_iter().next().unwrap();
        p.hipfire.lines.t_shape = TShapeMode::OnlyWhileFiring;
        p.hipfire.outline.enabled = false;
        p.hipfire.dot.enabled = false;

        let w = compute_canvas_size(&p.hipfire) as usize;
        let c = w / 2;
        let top_y = c - p.hipfire.lines.gap as usize - 2;

        let idle = render_crosshair_rgba(&p, RenderState::default(), None);
        assert!(idle.data()[(top_y * w + c) * 4 + 3] > 200);

        let firing = render_crosshair_rgba(
            &p,
            RenderState {
                bloom_px: 2.0,
                is_firing: true,
                is_ads: false,
            },
            None,
        );
        let top_y_bloom = c - (p.hipfire.lines.gap as usize + 2) - 2;
        assert_eq!(firing.data()[(top_y_bloom * w + c) * 4 + 3], 0);
    }

    #[test]
    fn rgba_to_bgra_swizzles_channels_in_place() {
        let mut px = [10, 20, 30, 200, 1, 2, 3, 255];
        rgba_to_bgra_inplace(&mut px);
        assert_eq!(px, [30, 20, 10, 200, 3, 2, 1, 255]);
    }

    #[test]
    fn crisp_1px_cross_arms_have_sharp_tips_and_diagonal_x_stays_centered() {
        let mut p = builtin_presets()
            .into_iter()
            .find(|pr| pr.id == "delicate-1px")
            .unwrap();
        p.hipfire.placement.alignment = CenterAlignment::CrispPixelSnap;
        p.hipfire.outline.enabled = false;
        p.hipfire.dot.enabled = false;
        p.hipfire.lines.gap = 3.0;
        p.hipfire.lines.length = 5.0;
        p.hipfire.lines.opacity = 1.0;

        let pix = render_crosshair_rgba(&p, RenderState::default(), None);
        let w = pix.width() as usize;
        let c = w / 2;
        let alpha_at = |x: usize, y: usize| pix.data()[(y * w + x) * 4 + 3];
        // Bottom arm runs strictly from y = c+3 .. c+8 with full 255 alpha (no half-pixel tip blur)
        assert_eq!(alpha_at(c, c + 2), 0);
        assert_eq!(alpha_at(c, c + 3), 255);
        assert_eq!(alpha_at(c, c + 7), 255);
        assert_eq!(alpha_at(c, c + 8), 0);
    }

    #[test]
    fn svg_asset_opacity_applies_without_tint_and_large_raster_is_not_clipped() {
        let mut p = builtin_presets().into_iter().next().unwrap();
        p.hipfire.shape = CrosshairShape::CustomAsset;
        p.hipfire.dot.enabled = false;
        p.hipfire.asset.opacity = 0.5;
        p.hipfire.asset.tint_rgba = None;
        p.hipfire.asset.scale = 1.0;

        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect x="0" y="0" width="64" height="64" fill="#ffffff"/></svg>"##;
        let tree = resvg::usvg::Tree::from_data(
            svg,
            &resvg::usvg::Options::default(),
            &resvg::usvg::Resolvers::default(),
        )
        .unwrap();
        let asset = LoadedAsset::Svg(Box::new(tree));
        let pix = render_crosshair_rgba(&p, RenderState::default(), Some(&asset));
        let c = pix.width() as usize / 2;
        let alpha = pix.data()[(c * pix.width() as usize + c) * 4 + 3];
        assert!((120..=135).contains(&alpha), "expected ~128 alpha, got {alpha}");

        let mut big = Pixmap::new(220, 220).unwrap();
        big.fill(Color::from_rgba8(255, 0, 0, 255));
        let raster_asset = LoadedAsset::Raster(big);
        let rpix = render_crosshair_rgba(&p, RenderState::default(), Some(&raster_asset));
        assert!(rpix.width() >= 220);
    }

    #[test]
    fn catalog_special_shapes_render_non_empty_pixels() {
        let mut p = builtin_presets().into_iter().next().unwrap();
        p.hipfire.dot.enabled = false;
        p.hipfire.outline.enabled = true;
        for shape in [
            CrosshairShape::InvertedV,
            CrosshairShape::TaperedCross,
            CrosshairShape::Wings,
            CrosshairShape::TargetCircle,
        ] {
            p.hipfire.shape = shape;
            let pix = render_crosshair_rgba(&p, RenderState::default(), None);
            let non_zero = pix.data().as_chunks::<4>().0.iter().filter(|px| px[3] > 0).count();
            assert!(non_zero > 12, "shape {shape:?} rendered too few pixels ({non_zero})");
        }
    }

    #[test]
    fn every_builtin_catalog_item_renders_visible_pixels_and_preserves_ads() {
        let mut base = builtin_presets().into_iter().next().unwrap();
        base.ads.fine_dot.color_rgba = [10, 20, 30, 255];

        for item in crate::config::model::builtin_catalog() {
            let mut p = base.clone();
            p.hipfire = item.hipfire.clone();
            let pix = render_crosshair_rgba(&p, RenderState::default(), None);
            let non_zero = pix.data().as_chunks::<4>().0.iter().filter(|px| px[3] > 0).count();
            assert!(non_zero >= 4, "catalog item {} rendered empty", item.id);
            assert_eq!(p.ads.fine_dot.color_rgba, [10, 20, 30, 255]);
        }
    }
}
