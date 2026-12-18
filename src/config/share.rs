use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::{Read, Write};

use crate::config::model::{AdsSpec, CrosshairShape, HipfireSpec, Profile, TShapeMode};

const MAX_CODE_LEN: usize = 8192;
const MAX_DECOMPRESSED_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PortableCrosshair {
    pub hipfire: HipfireSpec,
    pub ads: AdsSpec,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareError {
    CustomAssetUnsupported,
    InvalidPrefix,
    InvalidBase64,
    TooLarge,
    InvalidCompression,
    InvalidPayload,
}

impl fmt::Display for ShareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CustomAssetUnsupported => {
                write!(f, "Las miras con imagen propia se exportan como archivo, no como código DX1")
            }
            Self::InvalidPrefix => write!(f, "El código debe comenzar con DX1:"),
            Self::InvalidBase64 => write!(f, "Código DX1 con formato Base64 inválido"),
            Self::TooLarge => write!(f, "El código DX1 excede el tamaño máximo permitido"),
            Self::InvalidCompression => write!(f, "No se pudo descomprimir el código DX1"),
            Self::InvalidPayload => write!(f, "Los datos de mira en el código DX1 son inválidos"),
        }
    }
}

impl std::error::Error for ShareError {}

pub fn encode_dx1(profile: &Profile) -> Result<String, ShareError> {
    if profile.hipfire.shape == CrosshairShape::CustomAsset {
        return Err(ShareError::CustomAssetUnsupported);
    }
    let mut hipfire = profile.hipfire.clone();
    hipfire.placement.monitor_id = None;
    hipfire.asset.path.clear();

    let payload = PortableCrosshair {
        hipfire,
        ads: profile.ads.clone(),
    };
    let json = serde_json::to_vec(&payload).map_err(|_| ShareError::InvalidPayload)?;
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
    encoder
        .write_all(&json)
        .map_err(|_| ShareError::InvalidCompression)?;
    let compressed = encoder
        .finish()
        .map_err(|_| ShareError::InvalidCompression)?;
    Ok(format!("DX1:{}", URL_SAFE_NO_PAD.encode(compressed)))
}

pub fn decode_dx1(code: &str) -> Result<PortableCrosshair, ShareError> {
    let trimmed = code.trim();
    if trimmed.len() > MAX_CODE_LEN {
        return Err(ShareError::TooLarge);
    }
    let body = trimmed
        .strip_prefix("DX1:")
        .ok_or(ShareError::InvalidPrefix)?;
    let compressed = URL_SAFE_NO_PAD
        .decode(body)
        .map_err(|_| ShareError::InvalidBase64)?;
    let decoder = DeflateDecoder::new(compressed.as_slice());
    let mut limited = decoder.take(MAX_DECOMPRESSED_BYTES + 1);
    let mut out = Vec::new();
    limited
        .read_to_end(&mut out)
        .map_err(|_| ShareError::InvalidCompression)?;
    if out.len() as u64 > MAX_DECOMPRESSED_BYTES {
        return Err(ShareError::TooLarge);
    }
    let mut portable: PortableCrosshair =
        serde_json::from_slice(&out).map_err(|_| ShareError::InvalidPayload)?;
    portable.hipfire.placement.monitor_id = None;
    portable.hipfire.asset.path.clear();
    if portable.hipfire.shape == CrosshairShape::CustomAsset {
        return Err(ShareError::CustomAssetUnsupported);
    }
    Ok(portable)
}

fn rgba_hex(rgba: [u8; 4], extra_opacity: f32) -> (String, f32) {
    let hex = format!("#{:02x}{:02x}{:02x}", rgba[0], rgba[1], rgba[2]);
    let alpha = ((rgba[3] as f32) / 255.0 * extra_opacity).clamp(0.0, 1.0);
    (hex, alpha)
}

pub fn export_profile_svg(spec: &HipfireSpec) -> String {
    let size = 128.0_f32;
    let c = size / 2.0;
    let t = spec.lines.thickness.clamp(0.5, 12.0);
    let len = spec.lines.length.clamp(1.0, 48.0);
    let gap = spec.lines.gap.clamp(0.0, 32.0);
    let (fill_hex, fill_alpha) = rgba_hex(spec.lines.color_rgba, spec.lines.opacity);
    let (out_hex, out_alpha) = rgba_hex(spec.outline.color_rgba, spec.outline.opacity);
    let ow = if spec.outline.enabled {
        spec.outline.thickness.clamp(0.25, 4.0)
    } else {
        0.0
    };

    let mut body = String::new();
    let rot = spec.lines.rotation_deg;
    body.push_str(&format!(r#"<g transform="rotate({rot} {c} {c})">"#));

    let push_arm_rects = |buf: &mut String, color: &str, alpha: f32, pad: f32| {
        let hide_top = spec.lines.t_shape == TShapeMode::Always;
        // Right, Left, Bottom, (Top)
        let rects = [
            (c + gap - pad, c - t / 2.0 - pad, len + pad * 2.0, t + pad * 2.0),
            (c - gap - len - pad, c - t / 2.0 - pad, len + pad * 2.0, t + pad * 2.0),
            (c - t / 2.0 - pad, c + gap - pad, t + pad * 2.0, len + pad * 2.0),
        ];
        for (x, y, w, h) in rects {
            buf.push_str(&format!(
                r#"<rect x="{x:.2}" y="{y:.2}" width="{w:.2}" height="{h:.2}" fill="{color}" fill-opacity="{alpha:.3}"/>"#
            ));
        }
        if !hide_top {
            let (x, y, w, h) = (c - t / 2.0 - pad, c - gap - len - pad, t + pad * 2.0, len + pad * 2.0);
            buf.push_str(&format!(
                r#"<rect x="{x:.2}" y="{y:.2}" width="{w:.2}" height="{h:.2}" fill="{color}" fill-opacity="{alpha:.3}"/>"#
            ));
        }
    };

    match spec.shape {
        CrosshairShape::Cross => {
            if ow > 0.0 {
                push_arm_rects(&mut body, &out_hex, out_alpha, ow);
            }
            push_arm_rects(&mut body, &fill_hex, fill_alpha, 0.0);
        }
        CrosshairShape::DiagonalX => {
            body.push_str(&format!(r#"<g transform="rotate(45 {c} {c})">"#));
            if ow > 0.0 {
                push_arm_rects(&mut body, &out_hex, out_alpha, ow);
            }
            push_arm_rects(&mut body, &fill_hex, fill_alpha, 0.0);
            body.push_str("</g>");
        }
        CrosshairShape::Ring => {
            let r = (gap + len * 0.65).max(3.0);
            if ow > 0.0 {
                body.push_str(&format!(
                    r#"<circle cx="{c}" cy="{c}" r="{r:.2}" fill="none" stroke="{out_hex}" stroke-opacity="{out_alpha:.3}" stroke-width="{:.2}"/>"#,
                    t + ow * 2.0
                ));
            }
            body.push_str(&format!(
                r#"<circle cx="{c}" cy="{c}" r="{r:.2}" fill="none" stroke="{fill_hex}" stroke-opacity="{fill_alpha:.3}" stroke-width="{t:.2}"/>"#
            ));
        }
        CrosshairShape::Chevron => {
            let w = len + 2.0;
            let h = len * 0.75;
            let path = format!("M {:.2} {:.2} L {c:.2} {c:.2} L {:.2} {:.2}", c - w, c + h, c + w, c + h);
            if ow > 0.0 {
                body.push_str(&format!(
                    r#"<path d="{path}" fill="none" stroke="{out_hex}" stroke-opacity="{out_alpha:.3}" stroke-width="{:.2}" stroke-linecap="round" stroke-linejoin="round"/>"#,
                    t + ow * 2.0
                ));
            }
            body.push_str(&format!(
                r#"<path d="{path}" fill="none" stroke="{fill_hex}" stroke-opacity="{fill_alpha:.3}" stroke-width="{t:.2}" stroke-linecap="round" stroke-linejoin="round"/>"#
            ));
        }
        CrosshairShape::Brackets => {
            let r = gap + 4.0;
            let b = (len * 0.5).max(3.0);
            let path = format!(
                "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2}",
                c - r + b, c - r, c - r, c - r, c - r, c + r, c - r + b, c + r,
                c + r - b, c - r, c + r, c - r, c + r, c + r, c + r - b, c + r
            );
            if ow > 0.0 {
                body.push_str(&format!(
                    r#"<path d="{path}" fill="none" stroke="{out_hex}" stroke-opacity="{out_alpha:.3}" stroke-width="{:.2}"/>"#,
                    t + ow * 2.0
                ));
            }
            body.push_str(&format!(
                r#"<path d="{path}" fill="none" stroke="{fill_hex}" stroke-opacity="{fill_alpha:.3}" stroke-width="{t:.2}"/>"#
            ));
        }
        CrosshairShape::InvertedV => {
            let d = std::f32::consts::FRAC_1_SQRT_2;
            let r0 = gap.max(2.0);
            let r1 = r0 + len;
            let path = format!(
                "M {:.2} {:.2} L {:.2} {:.2} M {:.2} {:.2} L {:.2} {:.2}",
                c - r0 * d, c + r0 * d, c - r1 * d, c + r1 * d,
                c + r0 * d, c + r0 * d, c + r1 * d, c + r1 * d
            );
            if ow > 0.0 {
                body.push_str(&format!(
                    r#"<path d="{path}" fill="none" stroke="{out_hex}" stroke-opacity="{out_alpha:.3}" stroke-width="{:.2}" stroke-linecap="round"/>"#,
                    t + ow * 2.0
                ));
            }
            body.push_str(&format!(
                r#"<path d="{path}" fill="none" stroke="{fill_hex}" stroke-opacity="{fill_alpha:.3}" stroke-width="{t:.2}" stroke-linecap="round"/>"#
            ));
        }
        CrosshairShape::TaperedCross => {
            let th = (t * 0.25).max(0.4);
            let bh = (t * 0.85).max(1.2);
            let r0 = gap;
            let r1 = gap + len;
            let path = format!(
                "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} Z M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} Z M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} Z M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} Z",
                c + r0, c - th, c + r1, c - bh, c + r1, c + bh, c + r0, c + th,
                c - r0, c - th, c - r0, c + th, c - r1, c + bh, c - r1, c - bh,
                c - th, c + r0, c + th, c + r0, c + bh, c + r1, c - bh, c + r1,
                c - th, c - r0, c - bh, c - r1, c + bh, c - r1, c + th, c - r0
            );
            if ow > 0.0 {
                body.push_str(&format!(
                    r#"<path d="{path}" fill="{fill_hex}" fill-opacity="{fill_alpha:.3}" stroke="{out_hex}" stroke-opacity="{out_alpha:.3}" stroke-width="{:.2}"/>"#,
                    ow * 2.0
                ));
            } else {
                body.push_str(&format!(
                    r#"<path d="{path}" fill="{fill_hex}" fill-opacity="{fill_alpha:.3}"/>"#
                ));
            }
        }
        CrosshairShape::Wings => {
            let g = gap.max(2.5);
            let wl = len.max(4.0);
            let sp = (t * 1.4).max(3.0);
            let path = format!(
                "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} Z M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} Z",
                c - g, c + g * 0.55, c - g - wl, c + g + wl * 0.72, c - g - wl * 0.45, c + g + wl * 0.72 + sp * 0.35,
                c + g, c + g * 0.55, c + g + wl * 0.45, c + g + wl * 0.72 + sp * 0.35, c + g + wl, c + g + wl * 0.72
            );
            if ow > 0.0 {
                body.push_str(&format!(
                    r#"<path d="{path}" fill="{fill_hex}" fill-opacity="{fill_alpha:.3}" stroke="{out_hex}" stroke-opacity="{out_alpha:.3}" stroke-width="{:.2}" stroke-linejoin="round"/>"#,
                    ow * 2.0
                ));
            } else {
                body.push_str(&format!(
                    r#"<path d="{path}" fill="{fill_hex}" fill-opacity="{fill_alpha:.3}"/>"#
                ));
            }
        }
        CrosshairShape::TargetCircle => {
            let r = (gap + len * 0.45).max(3.5);
            let tick = (len * 0.55).max(2.5);
            let r_in = (r - tick * 0.35).max(1.5);
            let r_out = r + tick;
            let ticks = format!(
                "M {:.2} {c:.2} L {:.2} {c:.2} M {:.2} {c:.2} L {:.2} {c:.2} M {c:.2} {:.2} L {c:.2} {:.2} M {c:.2} {:.2} L {c:.2} {:.2}",
                c + r_in, c + r_out, c - r_in, c - r_out, c + r_in, c + r_out, c - r_in, c - r_out
            );
            if ow > 0.0 {
                body.push_str(&format!(
                    r#"<circle cx="{c}" cy="{c}" r="{r:.2}" fill="none" stroke="{out_hex}" stroke-opacity="{out_alpha:.3}" stroke-width="{:.2}"/>"#,
                    t + ow * 2.0
                ));
                body.push_str(&format!(
                    r#"<path d="{ticks}" fill="none" stroke="{out_hex}" stroke-opacity="{out_alpha:.3}" stroke-width="{:.2}"/>"#,
                    t + ow * 2.0
                ));
            }
            body.push_str(&format!(
                r#"<circle cx="{c}" cy="{c}" r="{r:.2}" fill="none" stroke="{fill_hex}" stroke-opacity="{fill_alpha:.3}" stroke-width="{t:.2}"/>"#
            ));
            body.push_str(&format!(
                r#"<path d="{ticks}" fill="none" stroke="{fill_hex}" stroke-opacity="{fill_alpha:.3}" stroke-width="{t:.2}"/>"#
            ));
        }
        CrosshairShape::DotOnly | CrosshairShape::CustomAsset => {}
    }

    if spec.dot.enabled || spec.shape == CrosshairShape::DotOnly {
        let (dot_hex, dot_alpha) = rgba_hex(spec.dot.color_rgba, spec.dot.opacity);
        let ds = spec.dot.size.clamp(1.0, 16.0);
        if spec.dot.square && spec.shape != CrosshairShape::DotOnly {
            if ow > 0.0 {
                body.push_str(&format!(
                    r#"<rect x="{:.2}" y="{:.2}" width="{:.2}" height="{:.2}" fill="{out_hex}" fill-opacity="{out_alpha:.3}"/>"#,
                    c - ds / 2.0 - ow, c - ds / 2.0 - ow, ds + ow * 2.0, ds + ow * 2.0
                ));
            }
            body.push_str(&format!(
                r#"<rect x="{:.2}" y="{:.2}" width="{ds:.2}" height="{ds:.2}" fill="{dot_hex}" fill-opacity="{dot_alpha:.3}"/>"#,
                c - ds / 2.0, c - ds / 2.0
            ));
        } else {
            if ow > 0.0 {
                body.push_str(&format!(
                    r#"<circle cx="{c}" cy="{c}" r="{:.2}" fill="{out_hex}" fill-opacity="{out_alpha:.3}"/>"#,
                    ds / 2.0 + ow
                ));
            }
            body.push_str(&format!(
                r#"<circle cx="{c}" cy="{c}" r="{:.2}" fill="{dot_hex}" fill-opacity="{dot_alpha:.3}"/>"#,
                ds / 2.0
            ));
        }
    }

    body.push_str("</g>");
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="128" height="128" viewBox="0 0 128 128">{body}</svg>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::model::builtin_presets;

    #[test]
    fn dx1_roundtrip_preserves_hipfire_and_ads_and_strips_monitor_id() {
        let mut profile = builtin_presets().into_iter().next().unwrap();
        profile.hipfire.placement.monitor_id = Some("DISPLAY-1".to_string());
        profile.hipfire.placement.offset_x = 2;
        profile.ads.fine_dot.color_rgba = [12, 34, 56, 255];

        let code = encode_dx1(&profile).unwrap();
        assert!(code.starts_with("DX1:"));

        let decoded = decode_dx1(&code).unwrap();
        assert_eq!(decoded.hipfire.placement.monitor_id, None);
        assert_eq!(decoded.hipfire.placement.offset_x, 2);
        assert_eq!(decoded.ads.fine_dot.color_rgba, [12, 34, 56, 255]);
    }

    #[test]
    fn dx1_rejects_custom_asset_and_malformed_inputs() {
        let mut profile = builtin_presets().into_iter().next().unwrap();
        profile.hipfire.shape = CrosshairShape::CustomAsset;
        assert_eq!(encode_dx1(&profile), Err(ShareError::CustomAssetUnsupported));

        assert_eq!(decode_dx1("MX1:abc"), Err(ShareError::InvalidPrefix));
        assert_eq!(decode_dx1("DX1:!!!notbase64!!!"), Err(ShareError::InvalidBase64));
        assert_eq!(decode_dx1("DX1:AAAA"), Err(ShareError::InvalidCompression));
        let huge = format!("DX1:{}", "A".repeat(MAX_CODE_LEN + 10));
        assert_eq!(decode_dx1(&huge), Err(ShareError::TooLarge));
    }

    #[test]
    fn export_svg_outputs_valid_svg_for_all_procedural_shapes() {
        let mut profile = builtin_presets().into_iter().next().unwrap();
        for shape in [
            CrosshairShape::Cross,
            CrosshairShape::DotOnly,
            CrosshairShape::Ring,
            CrosshairShape::Chevron,
            CrosshairShape::DiagonalX,
            CrosshairShape::Brackets,
            CrosshairShape::InvertedV,
            CrosshairShape::TaperedCross,
            CrosshairShape::Wings,
            CrosshairShape::TargetCircle,
        ] {
            profile.hipfire.shape = shape;
            let svg = export_profile_svg(&profile.hipfire);
            assert!(svg.starts_with("<svg ") && svg.contains("</svg>"));
        }
    }
}
