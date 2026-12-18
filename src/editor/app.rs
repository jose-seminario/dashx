use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui::{self, Color32, Key, PointerButton, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, TextureOptions, Vec2, ViewportCommand};

use crate::config::model::{
    builtin_catalog, AdsAction, AdsTrigger, AppConfig, CatalogItem, CenterAlignment,
    CrosshairShape, KeyBinding, LineCapStyle, TShapeMode, ThicknessPreset,
};
use crate::config::persistence::{
    assets_dir, config_file_path, load_config_from, save_config_atomic, set_autostart_enabled,
};
use crate::config::share::{decode_dx1, encode_dx1, export_profile_svg};
use crate::editor::preview::{pixmap_to_color_image, CrosshairPreviewWidget};
use crate::ipc::pipe::{IpcMessage, PipeClient};
use crate::overlay::win32_window::{enumerate_monitors, MonitorInfo};
use crate::renderer::assets::LoadedAsset;
use crate::renderer::skia::{render_crosshair_rgba, save_pixmap_png, RenderState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditorTab {
    Hipfire,
    Ads,
    Catalog,
    ActivationAndScreen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CatalogFilter {
    All,
    Dots,
    Crosses,
    Special,
}

impl CatalogFilter {
    fn label(self) -> &'static str {
        match self {
            Self::All => "Todas (40)",
            Self::Dots => "Puntos (8)",
            Self::Crosses => "Cruces (16)",
            Self::Special => "Especiales (16)",
        }
    }

    fn matches(self, category: &str) -> bool {
        match self {
            Self::All => true,
            Self::Dots => category == "Puntos",
            Self::Crosses => category == "Cruces",
            Self::Special => category == "Especiales",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaptureTarget {
    Activation,
    CycleProfile,
}

pub struct DashXEditorApp {
    config: AppConfig,
    pipe: Option<PipeClient>,
    monitors: Vec<MonitorInfo>,
    tab: EditorTab,
    preview: CrosshairPreviewWidget,
    cached_asset_path: String,
    cached_asset: Option<LoadedAsset>,
    capturing: Option<CaptureTarget>,
    dx1_input: String,
    exe_input: String,
    status_msg: Option<(String, bool)>,
    last_focused: bool,
    preview_on_screen: bool,
    dirty_preview: bool,
    saved_and_closing: bool,
    catalog: Vec<CatalogItem>,
    catalog_filter: CatalogFilter,
    catalog_thumbs: HashMap<String, TextureHandle>,
    selected_catalog_id: Option<String>,
}

impl DashXEditorApp {
    pub fn new(pipe_name: Option<String>) -> Self {
        let config = load_config_from(&config_file_path());
        let pipe = pipe_name.and_then(|name| PipeClient::connect(&name).ok());
        let exe_input = config.active_profile().exe_filters.join(", ");
        let mut app = Self {
            config,
            pipe,
            monitors: enumerate_monitors(),
            tab: EditorTab::Hipfire,
            preview: CrosshairPreviewWidget::default(),
            cached_asset_path: String::new(),
            cached_asset: None,
            capturing: None,
            dx1_input: String::new(),
            exe_input,
            status_msg: None,
            last_focused: false,
            preview_on_screen: false,
            dirty_preview: true,
            saved_and_closing: false,
            catalog: builtin_catalog(),
            catalog_filter: CatalogFilter::All,
            catalog_thumbs: HashMap::new(),
            selected_catalog_id: None,
        };
        app.reload_asset_if_needed();
        app
    }

    fn reload_asset_if_needed(&mut self) {
        let shape = self.config.active_profile().hipfire.shape;
        let path = self.config.active_profile().hipfire.asset.path.clone();
        if shape != CrosshairShape::CustomAsset || path.is_empty() {
            self.cached_asset_path.clear();
            self.cached_asset = None;
            return;
        }
        if self.cached_asset_path != path {
            self.cached_asset_path = path.clone();
            match LoadedAsset::from_path(&PathBuf::from(&path)) {
                Ok(loaded) => self.cached_asset = Some(loaded),
                Err(err) => {
                    self.cached_asset = None;
                    self.set_status(err, true);
                }
            }
        }
    }

    fn send_ipc(&mut self, msg: IpcMessage) {
        if let Some(ref mut pipe) = self.pipe
            && pipe.send(&msg).is_err()
        {
            self.pipe = None;
        }
    }

    fn push_live_preview(&mut self) {
        self.dirty_preview = true;
        self.reload_asset_if_needed();
        if self.preview_on_screen {
            let prof = self.config.active_profile().clone();
            self.send_ipc(IpcMessage::PreviewProfile(prof));
        }
    }

    fn commit_and_save(&mut self) {
        // When connected to daemon, let daemon write config.json atomically to avoid cross-process races
        if self.pipe.is_some() {
            let cfg = self.config.clone();
            self.send_ipc(IpcMessage::CommitConfig(cfg));
        } else {
            let _ = save_config_atomic(&config_file_path(), &self.config);
            if let Ok(exe) = std::env::current_exe() {
                let _ = set_autostart_enabled(self.config.start_with_windows, &exe);
            }
        }
    }

    fn set_status(&mut self, msg: impl Into<String>, is_err: bool) {
        self.status_msg = Some((msg.into(), is_err));
    }

    fn handle_key_capture(&mut self, ctx: &egui::Context) {
        let Some(target) = self.capturing else {
            return;
        };

        let mut captured: Option<KeyBinding> = None;
        let mut cancelled = false;

        ctx.input(|i| {
            if i.key_pressed(Key::Escape) {
                cancelled = true;
                return;
            }
            if i.pointer.button_pressed(PointerButton::Extra1) {
                captured = Some(KeyBinding {
                    vk_code: 0x05,
                    ctrl: i.modifiers.ctrl,
                    alt: i.modifiers.alt,
                    shift: i.modifiers.shift,
                    label: format_binding_label(i.modifiers, "Mouse4"),
                });
                return;
            }
            if i.pointer.button_pressed(PointerButton::Extra2) {
                captured = Some(KeyBinding {
                    vk_code: 0x06,
                    ctrl: i.modifiers.ctrl,
                    alt: i.modifiers.alt,
                    shift: i.modifiers.shift,
                    label: format_binding_label(i.modifiers, "Mouse5"),
                });
                return;
            }
            for ev in &i.events {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } = ev
                    && let Some((vk, name)) = egui_key_to_vk(*key)
                {
                    captured = Some(KeyBinding {
                        vk_code: vk,
                        ctrl: modifiers.ctrl,
                        alt: modifiers.alt,
                        shift: modifiers.shift,
                        label: format_binding_label(*modifiers, name),
                    });
                    break;
                }
            }
        });

        if cancelled {
            self.capturing = None;
        } else if let Some(bind) = captured {
            match target {
                CaptureTarget::Activation => self.config.activation_hotkey = Some(bind),
                CaptureTarget::CycleProfile => self.config.cycle_profile_hotkey = Some(bind),
            }
            self.capturing = None;
            self.commit_and_save();
            self.set_status("Botón actualizado y guardado", false);
        }
    }

    fn render_top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.heading(RichText::new("DashX").strong());
            ui.separator();

            // Profile selector
            let active_name = self.config.active_profile().name.clone();
            egui::ComboBox::from_id_salt("profile_select")
                .selected_text(active_name)
                .width(200.0)
                .show_ui(ui, |ui| {
                    let mut chosen = None;
                    for p in &self.config.profiles {
                        if ui
                            .selectable_label(p.id == self.config.active_profile_id, &p.name)
                            .clicked()
                        {
                            chosen = Some((p.id.clone(), p.exe_filters.join(", ")));
                        }
                    }
                    if let Some((id, exes)) = chosen {
                        self.config.active_profile_id = id;
                        self.exe_input = exes;
                        self.push_live_preview();
                        self.commit_and_save();
                    }
                });

            if ui.button("+ Duplicar").clicked() {
                let mut cloned = self.config.active_profile().clone();
                let mut n = self.config.profiles.len() + 1;
                while self.config.profiles.iter().any(|p| p.id == format!("custom-{n}")) {
                    n += 1;
                }
                cloned.id = format!("custom-{n}");
                cloned.name = format!("{} ({n})", cloned.name);
                cloned.exe_filters.clear();
                self.exe_input.clear();
                self.config.active_profile_id = cloned.id.clone();
                self.config.profiles.push(cloned);
                self.push_live_preview();
                self.commit_and_save();
            }

            ui.separator();

            // Activation capture button right in header
            let act_label = match self.capturing {
                Some(CaptureTarget::Activation) => "Presiona tecla o Mouse4/5...".to_string(),
                _ => format!(
                    "Botón de activar: {}",
                    self.config
                        .activation_hotkey
                        .as_ref()
                        .map(|b| b.label.as_str())
                        .unwrap_or("Sin asignar")
                ),
            };
            if ui.button(act_label).clicked() {
                self.capturing = Some(CaptureTarget::Activation);
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button(RichText::new("Guardar y Minimizar").strong())
                    .clicked()
                {
                    self.saved_and_closing = true;
                    self.commit_and_save();
                    self.send_ipc(IpcMessage::CloseEditor);
                    ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                }
                if ui
                    .toggle_value(&mut self.preview_on_screen, "Probar en pantalla")
                    .changed()
                {
                    self.send_ipc(IpcMessage::SetForceVisible(self.preview_on_screen));
                    if self.preview_on_screen {
                        let prof = self.config.active_profile().clone();
                        self.send_ipc(IpcMessage::PreviewProfile(prof));
                    }
                }
            });
        });

        ui.add_space(4.0);

        // 3 Delicate Thickness Presets bar
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Grosor delicado:").weak());
            let cur_preset = self.config.active_profile().hipfire.thickness_preset;
            for (preset, label) in [
                (ThicknessPreset::Delicate, "1. Fino (1 px)"),
                (ThicknessPreset::Balanced, "2. Medio (2 px)"),
                (ThicknessPreset::Defined, "3. Marcado (3 px)"),
            ] {
                if ui.selectable_label(cur_preset == preset, label).clicked() {
                    let p = self.config.active_profile_mut();
                    p.hipfire.thickness_preset = preset;
                    let t = preset.resolve_thickness();
                    p.hipfire.lines.thickness = t;
                    if p.hipfire.shape == CrosshairShape::DotOnly {
                        p.hipfire.dot.size = (t + 0.5).clamp(1.2, 5.0);
                    }
                    let (ow, oa) = preset.default_outline();
                    p.hipfire.outline.thickness = ow;
                    p.hipfire.outline.opacity = oa;
                    self.push_live_preview();
                }
            }
            if let ThicknessPreset::Custom(_) = cur_preset {
                ui.label(RichText::new("(Personalizado)").weak());
            }

            ui.separator();

            let is_custom = self.config.active_profile().hipfire.shape == CrosshairShape::CustomAsset;
            if ui
                .add_enabled(!is_custom, egui::Button::new("Copiar DX1"))
                .on_disabled_hover_text("Las imágenes propias se exportan como archivo")
                .clicked()
            {
                match encode_dx1(self.config.active_profile()) {
                    Ok(code) => {
                        ui.ctx().copy_text(code);
                        self.set_status("Código DX1 copiado al portapapeles", false);
                    }
                    Err(e) => self.set_status(e.to_string(), true),
                }
            }
            if ui.button("Exportar PNG").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_file_name("dashx-crosshair.png")
                    .add_filter("PNG", &["png"])
                    .save_file()
            {
                let pix = render_crosshair_rgba(
                    self.config.active_profile(),
                    RenderState::default(),
                    self.cached_asset.as_ref(),
                );
                match save_pixmap_png(&pix, &path) {
                    Ok(()) => self.set_status("PNG exportado", false),
                    Err(e) => self.set_status(e, true),
                }
            }
            if ui.button("Exportar SVG").clicked() {
                if self.config.active_profile().hipfire.shape == CrosshairShape::CustomAsset {
                    self.set_status("Las imágenes personalizadas no se exportan a SVG", true);
                } else if let Some(path) = rfd::FileDialog::new()
                    .set_file_name("dashx-crosshair.svg")
                    .add_filter("SVG", &["svg"])
                    .save_file()
                {
                    let svg = export_profile_svg(&self.config.active_profile().hipfire);
                    match std::fs::write(&path, svg) {
                        Ok(()) => self.set_status("SVG vectorial exportado", false),
                        Err(e) => self.set_status(format!("Error: {e}"), true),
                    }
                }
            }
        });
    }

    fn render_hipfire_tab(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        let p = self.config.active_profile_mut();

        ui.horizontal(|ui| {
            ui.label("Forma:");
            let shapes = [
                (CrosshairShape::Cross, "Cruz clásica"),
                (CrosshairShape::DotOnly, "Solo Punto"),
                (CrosshairShape::Ring, "Anillo / Círculo"),
                (CrosshairShape::Chevron, "Chevron (^)"),
                (CrosshairShape::DiagonalX, "Cruz Diagonal (X)"),
                (CrosshairShape::Brackets, "Corchetes ([ ])"),
                (CrosshairShape::InvertedV, "Patas en ángulo (/ \\)"),
                (CrosshairShape::TaperedCross, "Sniper Afilada"),
                (CrosshairShape::Wings, "Alas Tácticas"),
                (CrosshairShape::TargetCircle, "Diana (Aro + Ticks)"),
                (CrosshairShape::CustomAsset, "Imagen / SVG propio"),
            ];
            let cur_label = shapes
                .iter()
                .find(|(s, _)| *s == p.hipfire.shape)
                .map(|(_, l)| *l)
                .unwrap_or("Cruz");
            egui::ComboBox::from_id_salt("shape_combo")
                .selected_text(cur_label)
                .show_ui(ui, |ui| {
                    for (s, l) in shapes {
                        if ui.selectable_value(&mut p.hipfire.shape, s, l).changed() {
                            changed = true;
                        }
                    }
                });
        });

        ui.add_space(4.0);

        let mut picked_asset_error: Option<String> = None;
        let mut invalidate_asset_cache = false;

        if p.hipfire.shape == CrosshairShape::CustomAsset {
            ui.horizontal(|ui| {
                if ui.button("Cargar PNG / WebP / SVG...").clicked()
                    && let Some(src) = rfd::FileDialog::new()
                        .add_filter("Imagen o Vector", &["png", "webp", "svg", "svgz"])
                        .pick_file()
                {
                    let dest_dir = assets_dir();
                    let _ = std::fs::create_dir_all(&dest_dir);
                    let file_name = src
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string();
                    let dest = dest_dir.join(file_name);
                    let copy_ok = if src == dest {
                        Ok(0)
                    } else {
                        std::fs::copy(&src, &dest)
                    };
                    match copy_ok {
                        Ok(_) => {
                            p.hipfire.asset.path = dest.to_string_lossy().to_string();
                            invalidate_asset_cache = true;
                            changed = true;
                        }
                        Err(e) => picked_asset_error = Some(format!("Error copiando archivo: {e}")),
                    }
                }
                if !p.hipfire.asset.path.is_empty() {
                    let fname = std::path::Path::new(&p.hipfire.asset.path)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("archivo");
                    ui.label(RichText::new(fname).weak());
                }
            });
            changed |= ui
                .add(egui::Slider::new(&mut p.hipfire.asset.scale, 0.2..=3.0).text("Escala"))
                .changed();
            changed |= ui
                .add(egui::Slider::new(&mut p.hipfire.asset.opacity, 0.1..=1.0).text("Opacidad"))
                .changed();
            changed |= ui
                .add(egui::Slider::new(&mut p.hipfire.asset.rotation_deg, -180.0..=180.0).text("Rotación"))
                .changed();
            changed |= ui
                .checkbox(&mut p.hipfire.bloom.scale_custom_asset, "Escalar imagen con bloom")
                .changed();
        } else {
            ui.horizontal(|ui| {
                ui.label("Color de cadera:");
                let mut col = Color32::from_rgba_unmultiplied(
                    p.hipfire.lines.color_rgba[0],
                    p.hipfire.lines.color_rgba[1],
                    p.hipfire.lines.color_rgba[2],
                    p.hipfire.lines.color_rgba[3],
                );
                if ui.color_edit_button_srgba(&mut col).changed() {
                    let c = col.to_srgba_unmultiplied();
                    if p.hipfire.dot.color_rgba == p.hipfire.lines.color_rgba {
                        p.hipfire.dot.color_rgba = c;
                    }
                    p.hipfire.lines.color_rgba = c;
                    changed = true;
                }
                for (hex, c) in [
                    ("Menta", [0, 255, 170, 255]),
                    ("Cian", [0, 229, 255, 255]),
                    ("Blanco", [255, 255, 255, 255]),
                    ("Coral", [255, 59, 107, 255]),
                ] {
                    if ui.small_button(hex).clicked() {
                        if p.hipfire.dot.color_rgba == p.hipfire.lines.color_rgba {
                            p.hipfire.dot.color_rgba = c;
                        }
                        p.hipfire.lines.color_rgba = c;
                        changed = true;
                    }
                }
            });

            if p.hipfire.shape != CrosshairShape::DotOnly {
                if ui
                    .add(egui::Slider::new(&mut p.hipfire.lines.thickness, 0.5..=6.0).text("Grosor (px)"))
                    .changed()
                {
                    p.hipfire.thickness_preset = ThicknessPreset::Custom(p.hipfire.lines.thickness);
                    changed = true;
                }
                changed |= ui
                    .add(egui::Slider::new(&mut p.hipfire.lines.length, 2.0..=28.0).text("Largo"))
                    .changed();
                changed |= ui
                    .add(egui::Slider::new(&mut p.hipfire.lines.gap, 0.0..=18.0).text("Separación (Gap)"))
                    .changed();
                changed |= ui
                    .add(egui::Slider::new(&mut p.hipfire.lines.opacity, 0.1..=1.0).text("Opacidad"))
                    .changed();
                changed |= ui
                    .add(egui::Slider::new(&mut p.hipfire.lines.rotation_deg, 0.0..=45.0).text("Rotación (°)"))
                    .changed();
                changed |= ui
                    .add(egui::Slider::new(&mut p.hipfire.lines.blur, 0.0..=4.0).text("Desenfoque"))
                    .changed();
            }

            ui.separator();
            ui.horizontal(|ui| {
                changed |= ui.checkbox(&mut p.hipfire.dot.enabled, "Punto central").changed();
                if p.hipfire.dot.enabled || p.hipfire.shape == CrosshairShape::DotOnly {
                    changed |= ui
                        .add(egui::Slider::new(&mut p.hipfire.dot.size, 1.0..=8.0).text("Tamaño punto"))
                        .changed();
                }
            });

            ui.horizontal(|ui| {
                changed |= ui.checkbox(&mut p.hipfire.outline.enabled, "Contorno sutil").changed();
                if p.hipfire.outline.enabled {
                    changed |= ui
                        .add(egui::Slider::new(&mut p.hipfire.outline.opacity, 0.1..=1.0).text("Opacidad"))
                        .changed();
                }
            });

            ui.horizontal(|ui| {
                changed |= ui.checkbox(&mut p.hipfire.bloom.enabled, "Bloom al disparar").changed();
                if p.hipfire.shape == CrosshairShape::Cross {
                    let t_opts = [
                        (TShapeMode::Never, "T-Shape: Nunca"),
                        (TShapeMode::Always, "T-Shape: Siempre"),
                        (TShapeMode::OnlyWhileFiring, "T-Shape: Al disparar"),
                    ];
                    let t_label = t_opts
                        .iter()
                        .find(|(m, _)| *m == p.hipfire.lines.t_shape)
                        .map(|(_, l)| *l)
                        .unwrap_or("T-Shape: Nunca");
                    egui::ComboBox::from_id_salt("tshape_combo")
                        .selected_text(t_label)
                        .show_ui(ui, |ui| {
                            for (m, l) in t_opts {
                                if ui.selectable_value(&mut p.hipfire.lines.t_shape, m, l).changed() {
                                    changed = true;
                                }
                            }
                        });
                }
            });

            if p.hipfire.bloom.enabled && p.hipfire.shape != CrosshairShape::DotOnly {
                changed |= ui
                    .add(egui::Slider::new(&mut p.hipfire.bloom.fire_impulse, 1.0..=10.0).text("Impulso bloom"))
                    .changed();
                changed |= ui
                    .add(egui::Slider::new(&mut p.hipfire.bloom.hold_max_spread, 3.0..=24.0).text("Tope apertura"))
                    .changed();
                changed |= ui
                    .add(egui::Slider::new(&mut p.hipfire.bloom.recovery_speed, 2.0..=24.0).text("Velocidad recuperación"))
                    .changed();
            }

            ui.horizontal(|ui| {
                let mut snap = p.hipfire.placement.alignment == CenterAlignment::CrispPixelSnap;
                if ui.checkbox(&mut snap, "Pixel Snap (nitidez)").changed() {
                    p.hipfire.placement.alignment = if snap {
                        CenterAlignment::CrispPixelSnap
                    } else {
                        CenterAlignment::TrueGeometricCenter
                    };
                    changed = true;
                }
                let mut round_cap = p.hipfire.lines.cap == LineCapStyle::SoftRound;
                if ui.checkbox(&mut round_cap, "Puntas suaves").changed() {
                    p.hipfire.lines.cap = if round_cap {
                        LineCapStyle::SoftRound
                    } else {
                        LineCapStyle::Sharp
                    };
                    changed = true;
                }
            });
        }

        if invalidate_asset_cache {
            self.cached_asset_path.clear();
        }
        if let Some(err) = picked_asset_error {
            self.set_status(err, true);
        }
        if changed {
            self.push_live_preview();
        }
    }

    fn render_ads_tab(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        let p = self.config.active_profile_mut();

        ui.label(
            RichText::new(
                "Al apuntar con clic derecho, cualquier mira de cadera cambia automáticamente a un punto fino en el centro.",
            )
            .weak(),
        );
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            ui.label("Acción clic derecho:");
            for (act, label) in [
                (AdsAction::FineDot, "Punto Fino"),
                (AdsAction::Hide, "Ocultar mira"),
                (AdsAction::Disabled, "Desactivado"),
            ] {
                if ui.selectable_label(p.ads.action == act, label).clicked() {
                    p.ads.action = act;
                    changed = true;
                }
            }
        });

        ui.horizontal(|ui| {
            ui.label("Modo de activación:");
            changed |= ui
                .selectable_value(&mut p.ads.trigger, AdsTrigger::HoldRightClick, "Mantener clic derecho")
                .changed();
            changed |= ui
                .selectable_value(&mut p.ads.trigger, AdsTrigger::ToggleRightClick, "Alternar con clic")
                .changed();
        });

        ui.separator();

        if p.ads.action == AdsAction::FineDot {
            ui.horizontal(|ui| {
                ui.label("Color al apuntar (ADS):");
                let mut col = Color32::from_rgba_unmultiplied(
                    p.ads.fine_dot.color_rgba[0],
                    p.ads.fine_dot.color_rgba[1],
                    p.ads.fine_dot.color_rgba[2],
                    p.ads.fine_dot.color_rgba[3],
                );
                if ui.color_edit_button_srgba(&mut col).changed() {
                    p.ads.fine_dot.color_rgba = col.to_srgba_unmultiplied();
                    changed = true;
                }
                for (name, c) in [
                    ("Coral", [255, 59, 107, 255]),
                    ("Menta", [0, 255, 170, 255]),
                    ("Blanco", [255, 255, 255, 255]),
                    ("Amarillo", [255, 230, 0, 255]),
                ] {
                    if ui.small_button(name).clicked() {
                        p.ads.fine_dot.color_rgba = c;
                        changed = true;
                    }
                }
            });

            changed |= ui
                .add(egui::Slider::new(&mut p.ads.fine_dot.size_px, 1.0..=5.0).text("Tamaño punto ADS (px)"))
                .changed();
            changed |= ui
                .add(egui::Slider::new(&mut p.ads.fine_dot.opacity, 0.2..=1.0).text("Opacidad punto ADS"))
                .changed();
            changed |= ui
                .checkbox(&mut p.ads.fine_dot.outline_enabled, "Contorno sutil en punto ADS")
                .changed();
            if p.ads.fine_dot.outline_enabled {
                changed |= ui
                    .add(egui::Slider::new(&mut p.ads.fine_dot.outline_alpha, 0.1..=1.0).text("Opacidad contorno"))
                    .changed();
            }
            changed |= ui
                .checkbox(&mut p.ads.fine_dot.shape_circle, "Forma circular (si no, cuadrado)")
                .changed();
        }

        if changed {
            self.push_live_preview();
        }
    }

    fn render_activation_tab(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;

        ui.checkbox(
            &mut self.config.start_in_standby,
            "Iniciar en Standby (mira oculta hasta activar)",
        );
        ui.checkbox(
            &mut self.config.auto_show_on_matched_game,
            "Activar automáticamente al detectar un juego vinculado",
        );
        if ui
            .checkbox(
                &mut self.config.start_with_windows,
                "Iniciar automáticamente con Windows (en Standby)",
            )
            .changed()
        {
            self.commit_and_save();
        }
        ui.checkbox(
            &mut self.config.show_osd_toast,
            "Mostrar mini aviso de 1s al activar / cambiar perfil",
        );

        ui.separator();

        ui.horizontal(|ui| {
            let cyc_label = match self.capturing {
                Some(CaptureTarget::CycleProfile) => "Presiona tecla...".to_string(),
                _ => format!(
                    "Atajo cambiar perfil: {}",
                    self.config
                        .cycle_profile_hotkey
                        .as_ref()
                        .map(|b| b.label.as_str())
                        .unwrap_or("Ninguno")
                ),
            };
            if ui.button(cyc_label).clicked() {
                self.capturing = Some(CaptureTarget::CycleProfile);
            }
            if self.config.cycle_profile_hotkey.is_some() && ui.small_button("Quitar").clicked() {
                self.config.cycle_profile_hotkey = None;
                self.commit_and_save();
            }
        });

        ui.separator();

        // Monitor & fine X/Y offset
        let p = self.config.active_profile_mut();
        ui.horizontal(|ui| {
            ui.label("Monitor:");
            let cur_mon = p
                .hipfire
                .placement
                .monitor_id
                .clone()
                .and_then(|id| self.monitors.iter().find(|m| m.id == id).map(|m| m.label.clone()))
                .unwrap_or_else(|| "Principal (automático)".to_string());
            egui::ComboBox::from_id_salt("monitor_combo")
                .selected_text(cur_mon)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_value(&mut p.hipfire.placement.monitor_id, None, "Principal (automático)")
                        .changed()
                    {
                        changed = true;
                    }
                    for m in &self.monitors {
                        if ui
                            .selectable_value(
                                &mut p.hipfire.placement.monitor_id,
                                Some(m.id.clone()),
                                &m.label,
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    }
                });
        });

        ui.horizontal(|ui| {
            ui.label("Ajuste fino centro (px):");
            changed |= ui
                .add(egui::DragValue::new(&mut p.hipfire.placement.offset_x).prefix("X: ").range(-200..=200))
                .changed();
            changed |= ui
                .add(egui::DragValue::new(&mut p.hipfire.placement.offset_y).prefix("Y: ").range(-200..=200))
                .changed();
            if ui.small_button("Centrar (0,0)").clicked() {
                p.hipfire.placement.offset_x = 0;
                p.hipfire.placement.offset_y = 0;
                changed = true;
            }
        });

        ui.separator();
        ui.label("Ejecutables vinculados a este perfil (separados por coma, ej: cod.exe, cod24.exe):");
        if ui.text_edit_singleline(&mut self.exe_input).changed() {
            p.exe_filters = self
                .exe_input
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            changed = true;
        }

        ui.separator();
        ui.label("Importar código DX1:");
        ui.horizontal(|ui| {
            ui.text_edit_singleline(&mut self.dx1_input);
            if ui.button("Aplicar DX1").clicked() {
                match decode_dx1(&self.dx1_input) {
                    Ok(portable) => {
                        let target = self.config.active_profile_mut();
                        target.hipfire = portable.hipfire;
                        target.ads = portable.ads;
                        self.dx1_input.clear();
                        changed = true;
                        self.set_status("Código DX1 aplicado al perfil actual", false);
                    }
                    Err(e) => self.set_status(e.to_string(), true),
                }
            }
        });

        if changed {
            self.push_live_preview();
        }
    }

    fn render_catalog_tab(&mut self, ctx: &egui::Context, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for f in [
                CatalogFilter::All,
                CatalogFilter::Dots,
                CatalogFilter::Crosses,
                CatalogFilter::Special,
            ] {
                ui.selectable_value(&mut self.catalog_filter, f, f.label());
            }
        });
        ui.label(
            RichText::new(
                "Haz clic en cualquier mira para usarla (tu punto ADS al apuntar se mantiene). Luego ajusta el tamaño arriba o en Mira de Cadera.",
            )
            .small()
            .weak(),
        );
        ui.add_space(6.0);

        let template_ads = self.config.active_profile().ads.clone();
        let mut chosen: Option<CatalogItem> = None;
        let filtered: Vec<CatalogItem> = self
            .catalog
            .iter()
            .filter(|item| self.catalog_filter.matches(&item.category))
            .cloned()
            .collect();

        // Ensure thumbnails exist once per catalog item
        for item in &filtered {
            if !self.catalog_thumbs.contains_key(&item.id) {
                let dummy = crate::config::model::Profile {
                    id: item.id.clone(),
                    name: item.name.clone(),
                    exe_filters: Vec::new(),
                    hipfire: item.hipfire.clone(),
                    ads: template_ads.clone(),
                };
                let pix = render_crosshair_rgba(&dummy, RenderState::default(), None);
                let img = pixmap_to_color_image(&pix);
                let tex = ctx.load_texture(
                    format!("cat_thumb_{}", item.id),
                    img,
                    TextureOptions::NEAREST,
                );
                self.catalog_thumbs.insert(item.id.clone(), tex);
            }
        }

        let cols = ((ui.available_width() / 116.0).floor() as usize).clamp(2, 4);
        egui::ScrollArea::vertical()
            .id_salt("catalog_scroll")
            .max_height(360.0)
            .show(ui, |ui| {
            for row in filtered.chunks(cols) {
                ui.horizontal(|ui| {
                    let card_w = ((ui.available_width() - (cols as f32 - 1.0) * 8.0) / cols as f32)
                        .max(92.0);
                    for item in row {
                        let is_selected = self.selected_catalog_id.as_deref() == Some(&item.id);
                        let card_size = Vec2::new(card_w, 92.0);
                        let (rect, resp) = ui.allocate_exact_size(card_size, Sense::click());
                        let painter = ui.painter_at(rect);

                        let bg = if is_selected {
                            Color32::from_rgb(38, 46, 56)
                        } else if resp.hovered() {
                            Color32::from_rgb(34, 36, 41)
                        } else {
                            Color32::from_rgb(26, 27, 30)
                        };
                        let border = if is_selected {
                            Stroke::new(1.5, Color32::from_rgb(0, 225, 170))
                        } else if resp.hovered() {
                            Stroke::new(1.0, Color32::from_gray(95))
                        } else {
                            Stroke::new(1.0, Color32::from_gray(52))
                        };
                        painter.rect_filled(rect, 6.0, bg);
                        painter.rect_stroke(rect, 6.0, border, egui::StrokeKind::Inside);

                        if let Some(tex) = self.catalog_thumbs.get(&item.id) {
                            let icon_center = Pos2::new(rect.center().x, rect.top() + 36.0);
                            let sz = tex.resolution_vec2().min(Vec2::splat(56.0));
                            let icon_rect = Rect::from_center_size(icon_center, sz);
                            painter.image(
                                tex.id(),
                                icon_rect,
                                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        }

                        painter.text(
                            Pos2::new(rect.center().x, rect.bottom() - 12.0),
                            egui::Align2::CENTER_CENTER,
                            &item.name,
                            egui::FontId::proportional(10.5),
                            Color32::from_gray(205),
                        );

                        if resp.clicked() {
                            chosen = Some(item.clone());
                        }
                    }
                });
                ui.add_space(6.0);
            }
        });

        if let Some(item) = chosen {
            let cur = self.config.active_profile_mut();
            let preserved_placement = cur.hipfire.placement.clone();
            cur.hipfire = item.hipfire.clone();
            cur.hipfire.placement = preserved_placement;
            self.selected_catalog_id = Some(item.id);
            self.push_live_preview();
            self.set_status(
                format!("'{}' aplicada (punto ADS conservado)", item.name),
                false,
            );
        }
    }
}

impl eframe::App for DashXEditorApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let focused = ctx.input(|i| i.focused);
        if focused != self.last_focused {
            self.last_focused = focused;
            self.send_ipc(IpcMessage::EditorFocused(focused));
        }

        if ctx.input(|i| i.viewport().close_requested()) && !self.saved_and_closing {
            self.saved_and_closing = true;
            self.commit_and_save();
            self.send_ipc(IpcMessage::CloseEditor);
        }

        self.handle_key_capture(&ctx);

        egui::Panel::top("dashx_top").show(ui, |ui| {
            ui.add_space(4.0);
            self.render_top_bar(ui);
            ui.add_space(4.0);
        });

        egui::CentralPanel::default().show(ui, |ui| {
            ui.columns(2, |cols| {
                // Left column: Tabs + Controls
                cols[0].horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.tab, EditorTab::Hipfire, "Mira de Cadera");
                    ui.selectable_value(&mut self.tab, EditorTab::Ads, "Al Apuntar (ADS)");
                    ui.selectable_value(&mut self.tab, EditorTab::Catalog, "Catálogo");
                    ui.selectable_value(&mut self.tab, EditorTab::ActivationAndScreen, "Activación & Pantalla");
                });
                cols[0].separator();
                if self.tab == EditorTab::Catalog {
                    self.render_catalog_tab(&ctx, &mut cols[0]);
                } else {
                    egui::ScrollArea::vertical().show(&mut cols[0], |ui| match self.tab {
                        EditorTab::Hipfire => self.render_hipfire_tab(ui),
                        EditorTab::Ads => self.render_ads_tab(ui),
                        EditorTab::ActivationAndScreen => self.render_activation_tab(ui),
                        EditorTab::Catalog => {}
                    });
                }

                // Right column: Live tiny-skia preview + Options Legend
                let profile_snap = self.config.active_profile().clone();
                let asset_ref = self.cached_asset.as_ref();
                let force = self.dirty_preview;
                self.dirty_preview = false;
                self.preview.show(&mut cols[1], &profile_snap, asset_ref, force);

                cols[1].add_space(8.0);
                egui::Frame::group(cols[1].style()).show(&mut cols[1], |ui| {
                    ui.columns(2, |lcols| {
                        lcols[0].label(RichText::new("¿Qué hace cada opción?").strong().small());
                        lcols[0].label(RichText::new("• Punto central: micro-punto en el centro exacto para fijar la vista.").small());
                        lcols[0].label(RichText::new("• Bloom al disparar: abre los brazos suavemente al disparar.").small());
                        lcols[0].label(RichText::new("• Pixel Snap: alinea trazos impares (1/3 px) sin borrosidad.").small());

                        lcols[1].label(RichText::new("Opciones de T-Shape").strong().small());
                        lcols[1].label(RichText::new("• Nunca: mantiene los 4 brazos siempre.").small());
                        lcols[1].label(RichText::new("• Siempre: quita el brazo superior para despejar la vista.").small());
                        lcols[1].label(RichText::new("• Al disparar: quita el brazo superior solo durante el disparo.").small());
                    });
                });

                if let Some((ref msg, is_err)) = self.status_msg {
                    cols[1].add_space(4.0);
                    let color = if is_err {
                        Color32::from_rgb(255, 110, 110)
                    } else {
                        Color32::from_rgb(100, 235, 170)
                    };
                    cols[1].label(RichText::new(msg).color(color).small());
                }
            });
        });
    }
}

pub fn run_editor(pipe_name: Option<String>) -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([960.0, 620.0])
            .with_min_inner_size([800.0, 520.0])
            .with_title("DashX"),
        ..Default::default()
    };
    eframe::run_native(
        "DashX",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(DashXEditorApp::new(pipe_name)))
        }),
    )
    .map_err(|e| format!("Error iniciando editor: {e}"))
}

fn format_binding_label(mods: egui::Modifiers, key: &str) -> String {
    let mut parts = Vec::new();
    if mods.ctrl {
        parts.push("Ctrl");
    }
    if mods.alt {
        parts.push("Alt");
    }
    if mods.shift {
        parts.push("Shift");
    }
    parts.push(key);
    parts.join("+")
}

fn egui_key_to_vk(key: Key) -> Option<(u16, &'static str)> {
    Some(match key {
        Key::F1 => (0x70, "F1"),
        Key::F2 => (0x71, "F2"),
        Key::F3 => (0x72, "F3"),
        Key::F4 => (0x73, "F4"),
        Key::F5 => (0x74, "F5"),
        Key::F6 => (0x75, "F6"),
        Key::F7 => (0x76, "F7"),
        Key::F8 => (0x77, "F8"),
        Key::F9 => (0x78, "F9"),
        Key::F10 => (0x79, "F10"),
        Key::F11 => (0x7A, "F11"),
        Key::F12 => (0x7B, "F12"),
        Key::Insert => (0x2D, "Insert"),
        Key::Home => (0x24, "Home"),
        Key::End => (0x23, "End"),
        Key::PageUp => (0x21, "RePág"),
        Key::PageDown => (0x22, "AvPág"),
        Key::Delete => (0x2E, "Supr"),
        Key::Enter => (0x0D, "Enter"),
        Key::Backspace => (0x08, "Retroceso"),
        Key::ArrowUp => (0x26, "Arriba"),
        Key::ArrowDown => (0x28, "Abajo"),
        Key::ArrowLeft => (0x25, "Izquierda"),
        Key::ArrowRight => (0x27, "Derecha"),
        Key::Tab => (0x09, "Tab"),
        Key::Space => (0x20, "Espacio"),
        Key::A => (b'A' as u16, "A"),
        Key::B => (b'B' as u16, "B"),
        Key::C => (b'C' as u16, "C"),
        Key::D => (b'D' as u16, "D"),
        Key::E => (b'E' as u16, "E"),
        Key::F => (b'F' as u16, "F"),
        Key::G => (b'G' as u16, "G"),
        Key::H => (b'H' as u16, "H"),
        Key::I => (b'I' as u16, "I"),
        Key::J => (b'J' as u16, "J"),
        Key::K => (b'K' as u16, "K"),
        Key::L => (b'L' as u16, "L"),
        Key::M => (b'M' as u16, "M"),
        Key::N => (b'N' as u16, "N"),
        Key::O => (b'O' as u16, "O"),
        Key::P => (b'P' as u16, "P"),
        Key::Q => (b'Q' as u16, "Q"),
        Key::R => (b'R' as u16, "R"),
        Key::S => (b'S' as u16, "S"),
        Key::T => (b'T' as u16, "T"),
        Key::U => (b'U' as u16, "U"),
        Key::V => (b'V' as u16, "V"),
        Key::W => (b'W' as u16, "W"),
        Key::X => (b'X' as u16, "X"),
        Key::Y => (b'Y' as u16, "Y"),
        Key::Z => (b'Z' as u16, "Z"),
        Key::Num0 => (b'0' as u16, "0"),
        Key::Num1 => (b'1' as u16, "1"),
        Key::Num2 => (b'2' as u16, "2"),
        Key::Num3 => (b'3' as u16, "3"),
        Key::Num4 => (b'4' as u16, "4"),
        Key::Num5 => (b'5' as u16, "5"),
        Key::Num6 => (b'6' as u16, "6"),
        Key::Num7 => (b'7' as u16, "7"),
        Key::Num8 => (b'8' as u16, "8"),
        Key::Num9 => (b'9' as u16, "9"),
        _ => return None,
    })
}
