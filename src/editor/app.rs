use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui::{
    self, Color32, CornerRadius, Key, Margin, PointerButton, Pos2, Rect, RichText, Sense, Stroke,
    TextureHandle, TextureOptions, Vec2, ViewportCommand,
};

use crate::config::model::{
    builtin_catalog, AdsAction, AdsTrigger, AppConfig, CatalogItem, CenterAlignment,
    CrosshairShape, KeyBinding, LineCapStyle, TShapeMode, ThicknessPreset,
};
use crate::config::persistence::{
    assets_dir, config_file_path, load_config_from, save_config_atomic, set_autostart_enabled,
};
use crate::config::share::{decode_dx1, encode_dx1, export_profile_svg};
use crate::editor::preview::{pixmap_to_color_image, CrosshairPreviewWidget};
use crate::editor::theme::{
    accent_tint, apply_dashx_theme, pill_button, primary_cta_button, section_card, ACCENT,
    ACCENT_DEEP, ACCENT_FG, BG_CANVAS, BG_CARD, BG_ELEVATED, BG_HOVER, BG_SIDEBAR, BORDER_STRONG,
    BORDER_SUBTLE, DANGER, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY,
};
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

    fn render_sidebar(&mut self, ui: &mut egui::Ui) {
        // Brand mark + wordmark
        ui.horizontal(|ui| {
            let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
            let p = ui.painter_at(icon_rect);
            let c = icon_rect.center();
            p.rect_filled(icon_rect, 5.0, accent_tint());
            p.rect_stroke(
                icon_rect,
                5.0,
                Stroke::new(1.0, ACCENT),
                egui::StrokeKind::Inside,
            );
            p.line_segment(
                [Pos2::new(c.x - 6.0, c.y), Pos2::new(c.x - 2.5, c.y)],
                Stroke::new(1.6, ACCENT),
            );
            p.line_segment(
                [Pos2::new(c.x + 2.5, c.y), Pos2::new(c.x + 6.0, c.y)],
                Stroke::new(1.6, ACCENT),
            );
            p.line_segment(
                [Pos2::new(c.x, c.y - 6.0), Pos2::new(c.x, c.y - 2.5)],
                Stroke::new(1.6, ACCENT),
            );
            p.line_segment(
                [Pos2::new(c.x, c.y + 2.5), Pos2::new(c.x, c.y + 6.0)],
                Stroke::new(1.6, ACCENT),
            );
            p.circle_filled(c, 1.3, TEXT_PRIMARY);

            ui.label(RichText::new("DashX").size(16.0).strong().color(TEXT_PRIMARY));
        });

        ui.add_space(14.0);

        // Vertical nav links
        for (tab, label) in [
            (EditorTab::Hipfire, "Mira de Cadera"),
            (EditorTab::Ads, "Al Apuntar (ADS)"),
            (EditorTab::Catalog, "Catálogo (40)"),
            (EditorTab::ActivationAndScreen, "Activación & Pantalla"),
        ] {
            let selected = self.tab == tab;
            let row_size = Vec2::new(ui.available_width(), 34.0);
            let (rect, resp) = ui.allocate_exact_size(row_size, Sense::click());
            let painter = ui.painter_at(rect);

            let bg = if selected {
                ACCENT
            } else if resp.hovered() {
                BG_HOVER
            } else {
                Color32::TRANSPARENT
            };
            painter.rect_filled(rect, 6.0, bg);

            if selected {
                let bar = Rect::from_min_size(
                    Pos2::new(rect.left() + 3.0, rect.top() + 8.0),
                    Vec2::new(3.0, rect.height() - 16.0),
                );
                painter.rect_filled(bar, 2.0, ACCENT_DEEP);
            }

            let text_col = if selected {
                ACCENT_FG
            } else if resp.hovered() {
                TEXT_PRIMARY
            } else {
                TEXT_SECONDARY
            };
            painter.text(
                Pos2::new(rect.left() + 14.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(13.0),
                text_col,
            );
            if resp.clicked() {
                self.tab = tab;
            }
        }

        // Bottom dock: Profile + Activation button + Save CTA
        ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
            if primary_cta_button(ui, "Guardar y Minimizar").clicked() {
                self.saved_and_closing = true;
                self.commit_and_save();
                self.send_ipc(IpcMessage::CloseEditor);
                ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            }

            ui.add_space(6.0);

            let act_label = match self.capturing {
                Some(CaptureTarget::Activation) => "Presiona tecla / Mouse4...".to_string(),
                _ => format!(
                    "Activar: {}",
                    self.config
                        .activation_hotkey
                        .as_ref()
                        .map(|b| b.label.as_str())
                        .unwrap_or("Sin asignar")
                ),
            };
            if ui
                .add(
                    egui::Button::new(RichText::new(act_label).size(12.0).color(ACCENT))
                        .fill(BG_CARD)
                        .stroke(Stroke::new(1.0, BORDER_STRONG))
                        .corner_radius(CornerRadius::same(6))
                        .min_size(Vec2::new(ui.available_width(), 28.0)),
                )
                .clicked()
            {
                self.capturing = Some(CaptureTarget::Activation);
            }

            ui.add_space(6.0);

            // Profile selector + duplicate
            ui.horizontal(|ui| {
                let active_name = self.config.active_profile().name.clone();
                egui::ComboBox::from_id_salt("profile_select")
                    .selected_text(RichText::new(active_name).size(12.0))
                    .width((ui.available_width() - 34.0).max(90.0))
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

                if ui
                    .add(egui::Button::new("+").min_size(Vec2::new(26.0, 26.0)))
                    .on_hover_text("Duplicar perfil actual")
                    .clicked()
                {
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
            });
            ui.label(RichText::new("PERFIL ACTIVO").size(10.5).color(TEXT_MUTED));
        });
    }

    fn render_thickness_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Grosor:").size(12.0).color(TEXT_SECONDARY));
            let cur_preset = self.config.active_profile().hipfire.thickness_preset;
            for (preset, label) in [
                (ThicknessPreset::Delicate, "1. Fino (1 px)"),
                (ThicknessPreset::Balanced, "2. Medio (2 px)"),
                (ThicknessPreset::Defined, "3. Marcado (3 px)"),
            ] {
                if pill_button(ui, cur_preset == preset, label).clicked() {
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
                ui.label(RichText::new("Libre").size(11.5).color(ACCENT));
            }
        });
    }

    fn render_hipfire_tab(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        let mut picked_asset_error: Option<String> = None;
        let mut invalidate_asset_cache = false;
        let p = self.config.active_profile_mut();

        section_card(ui, "Forma y Trazo", |ui| {
            egui::Grid::new("hip_geom_grid")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Forma").color(TEXT_SECONDARY));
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
                        .width(180.0)
                        .show_ui(ui, |ui| {
                            for (s, l) in shapes {
                                if ui.selectable_value(&mut p.hipfire.shape, s, l).changed() {
                                    changed = true;
                                }
                            }
                        });
                    ui.end_row();

                    if p.hipfire.shape == CrosshairShape::CustomAsset {
                        ui.label(RichText::new("Archivo").color(TEXT_SECONDARY));
                        ui.horizontal(|ui| {
                            if ui.button("Cargar PNG / SVG...").clicked()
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
                                    Err(e) => {
                                        picked_asset_error = Some(format!("Error copiando: {e}"))
                                    }
                                }
                            }
                            if !p.hipfire.asset.path.is_empty() {
                                let fname = std::path::Path::new(&p.hipfire.asset.path)
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("archivo");
                                ui.label(RichText::new(fname).size(11.5).color(TEXT_MUTED));
                            }
                        });
                        ui.end_row();

                        ui.label(RichText::new("Escala").color(TEXT_SECONDARY));
                        changed |= ui
                            .add(egui::Slider::new(&mut p.hipfire.asset.scale, 0.2..=3.0))
                            .changed();
                        ui.end_row();

                        ui.label(RichText::new("Opacidad").color(TEXT_SECONDARY));
                        changed |= ui
                            .add(egui::Slider::new(&mut p.hipfire.asset.opacity, 0.1..=1.0))
                            .changed();
                        ui.end_row();

                        ui.label(RichText::new("Rotación").color(TEXT_SECONDARY));
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut p.hipfire.asset.rotation_deg, -180.0..=180.0)
                                    .suffix("°"),
                            )
                            .changed();
                        ui.end_row();

                        ui.label("");
                        changed |= ui
                            .checkbox(
                                &mut p.hipfire.bloom.scale_custom_asset,
                                "Escalar imagen con bloom",
                            )
                            .changed();
                        ui.end_row();
                    } else {
                        ui.label(RichText::new("Color").color(TEXT_SECONDARY));
                        ui.horizontal(|ui| {
                            let target_col = if p.hipfire.shape == CrosshairShape::DotOnly {
                                &mut p.hipfire.dot.color_rgba
                            } else {
                                &mut p.hipfire.lines.color_rgba
                            };
                            let mut col = Color32::from_rgba_unmultiplied(
                                target_col[0],
                                target_col[1],
                                target_col[2],
                                target_col[3],
                            );
                            if ui.color_edit_button_srgba(&mut col).changed() {
                                let c = col.to_srgba_unmultiplied();
                                if p.hipfire.shape != CrosshairShape::DotOnly
                                    && p.hipfire.dot.color_rgba == p.hipfire.lines.color_rgba
                                {
                                    p.hipfire.dot.color_rgba = c;
                                }
                                if p.hipfire.shape == CrosshairShape::DotOnly {
                                    p.hipfire.dot.color_rgba = c;
                                } else {
                                    p.hipfire.lines.color_rgba = c;
                                }
                                changed = true;
                            }
                            for c in [
                                [16, 216, 144, 255],
                                [0, 229, 255, 255],
                                [255, 255, 255, 255],
                                [255, 59, 95, 255],
                            ] {
                                let sw_col = Color32::from_rgb(c[0], c[1], c[2]);
                                let (sw_rect, sw_resp) =
                                    ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                                ui.painter().circle_filled(sw_rect.center(), 7.0, sw_col);
                                if sw_resp.clicked() {
                                    if p.hipfire.shape != CrosshairShape::DotOnly
                                        && p.hipfire.dot.color_rgba == p.hipfire.lines.color_rgba
                                    {
                                        p.hipfire.dot.color_rgba = c;
                                    }
                                    if p.hipfire.shape == CrosshairShape::DotOnly {
                                        p.hipfire.dot.color_rgba = c;
                                    } else {
                                        p.hipfire.lines.color_rgba = c;
                                    }
                                    changed = true;
                                }
                            }
                        });
                        ui.end_row();

                        if p.hipfire.shape != CrosshairShape::DotOnly {
                            ui.label(RichText::new("Grosor").color(TEXT_SECONDARY));
                            if ui
                                .add(
                                    egui::Slider::new(&mut p.hipfire.lines.thickness, 0.5..=6.0)
                                        .suffix(" px"),
                                )
                                .changed()
                            {
                                p.hipfire.thickness_preset =
                                    ThicknessPreset::Custom(p.hipfire.lines.thickness);
                                changed = true;
                            }
                            ui.end_row();

                            ui.label(RichText::new("Largo").color(TEXT_SECONDARY));
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut p.hipfire.lines.length, 2.0..=28.0)
                                        .suffix(" px"),
                                )
                                .changed();
                            ui.end_row();

                            ui.label(RichText::new("Separación").color(TEXT_SECONDARY));
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut p.hipfire.lines.gap, 0.0..=18.0)
                                        .suffix(" px"),
                                )
                                .changed();
                            ui.end_row();

                            ui.label(RichText::new("Opacidad").color(TEXT_SECONDARY));
                            changed |= ui
                                .add(egui::Slider::new(&mut p.hipfire.lines.opacity, 0.1..=1.0))
                                .changed();
                            ui.end_row();

                            ui.label(RichText::new("Rotación").color(TEXT_SECONDARY));
                            changed |= ui
                                .add(
                                    egui::Slider::new(&mut p.hipfire.lines.rotation_deg, 0.0..=45.0)
                                        .suffix("°"),
                                )
                                .changed();
                            ui.end_row();

                            ui.label(RichText::new("Desenfoque").color(TEXT_SECONDARY));
                            changed |= ui
                                .add(egui::Slider::new(&mut p.hipfire.lines.blur, 0.0..=4.0))
                                .changed();
                            ui.end_row();
                        }
                    }
                });
        });

        if p.hipfire.shape != CrosshairShape::CustomAsset {
            ui.add_space(10.0);
            section_card(ui, "Centro, Contorno y Precisión", |ui| {
                ui.horizontal(|ui| {
                    changed |= ui
                        .checkbox(&mut p.hipfire.dot.enabled, "Punto central")
                        .on_hover_text("Añade un micro-punto en el centro exacto para fijar la vista")
                        .changed();
                    if p.hipfire.dot.enabled || p.hipfire.shape == CrosshairShape::DotOnly {
                        let mut dcol = Color32::from_rgba_unmultiplied(
                            p.hipfire.dot.color_rgba[0],
                            p.hipfire.dot.color_rgba[1],
                            p.hipfire.dot.color_rgba[2],
                            p.hipfire.dot.color_rgba[3],
                        );
                        if ui.color_edit_button_srgba(&mut dcol).changed() {
                            p.hipfire.dot.color_rgba = dcol.to_srgba_unmultiplied();
                            changed = true;
                        }
                        changed |= ui
                            .add(egui::Slider::new(&mut p.hipfire.dot.size, 1.0..=8.0).suffix(" px"))
                            .changed();
                    }
                });

                ui.horizontal(|ui| {
                    changed |= ui
                        .checkbox(&mut p.hipfire.outline.enabled, "Contorno sutil")
                        .changed();
                    if p.hipfire.outline.enabled {
                        let mut ocol = Color32::from_rgba_unmultiplied(
                            p.hipfire.outline.color_rgba[0],
                            p.hipfire.outline.color_rgba[1],
                            p.hipfire.outline.color_rgba[2],
                            p.hipfire.outline.color_rgba[3],
                        );
                        if ui.color_edit_button_srgba(&mut ocol).changed() {
                            p.hipfire.outline.color_rgba = ocol.to_srgba_unmultiplied();
                            changed = true;
                        }
                        changed |= ui
                            .add(egui::Slider::new(
                                &mut p.hipfire.outline.opacity,
                                0.1..=1.0,
                            ))
                            .changed();
                    }
                });

                if p.hipfire.shape == CrosshairShape::Cross {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("T-Shape:").color(TEXT_SECONDARY))
                            .on_hover_text("Quita el brazo superior para despejar la cabeza del enemigo");
                        for (m, l) in [
                            (TShapeMode::Never, "Nunca"),
                            (TShapeMode::Always, "Siempre"),
                            (TShapeMode::OnlyWhileFiring, "Al disparar"),
                        ] {
                            if pill_button(ui, p.hipfire.lines.t_shape == m, l).clicked() {
                                p.hipfire.lines.t_shape = m;
                                changed = true;
                            }
                        }
                    });
                }

                ui.horizontal(|ui| {
                    let mut snap = p.hipfire.placement.alignment == CenterAlignment::CrispPixelSnap;
                    if ui
                        .checkbox(&mut snap, "Pixel Snap (nitidez)")
                        .on_hover_text(
                            "Alinea trazos impares (1 px / 3 px) al píxel exacto sin borrosidad",
                        )
                        .changed()
                    {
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
            });

            if p.hipfire.shape != CrosshairShape::DotOnly {
                ui.add_space(10.0);
                section_card(ui, "Bloom Dinámico", |ui| {
                    changed |= ui
                        .checkbox(&mut p.hipfire.bloom.enabled, "Activar bloom al disparar")
                        .on_hover_text("Abre suavemente la mira al mantener clic izquierdo")
                        .changed();
                    if p.hipfire.bloom.enabled {
                        egui::Grid::new("bloom_grid")
                            .num_columns(2)
                            .spacing([12.0, 6.0])
                            .show(ui, |ui| {
                                ui.label(RichText::new("Impulso").color(TEXT_SECONDARY));
                                changed |= ui
                                    .add(egui::Slider::new(
                                        &mut p.hipfire.bloom.fire_impulse,
                                        1.0..=10.0,
                                    ))
                                    .changed();
                                ui.end_row();

                                ui.label(RichText::new("Tope máximo").color(TEXT_SECONDARY));
                                changed |= ui
                                    .add(
                                        egui::Slider::new(
                                            &mut p.hipfire.bloom.hold_max_spread,
                                            3.0..=24.0,
                                        )
                                        .suffix(" px"),
                                    )
                                    .changed();
                                ui.end_row();

                                ui.label(RichText::new("Recuperación").color(TEXT_SECONDARY));
                                changed |= ui
                                    .add(egui::Slider::new(
                                        &mut p.hipfire.bloom.recovery_speed,
                                        2.0..=24.0,
                                    ))
                                    .changed();
                                ui.end_row();
                            });
                    }
                });
            }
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

        section_card(ui, "Comportamiento al Apuntar (Clic Derecho)", |ui| {
            ui.label(
                RichText::new(
                    "Al pulsar clic derecho en partida, cualquier mira de cadera cambia automáticamente a tu punto fino central.",
                )
                .size(12.0)
                .color(TEXT_MUTED),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Acción:").color(TEXT_SECONDARY));
                for (act, label) in [
                    (AdsAction::FineDot, "Punto Fino"),
                    (AdsAction::Hide, "Ocultar mira"),
                    (AdsAction::Disabled, "Desactivado"),
                ] {
                    if pill_button(ui, p.ads.action == act, label).clicked() {
                        p.ads.action = act;
                        changed = true;
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Activación:").color(TEXT_SECONDARY));
                if pill_button(
                    ui,
                    p.ads.trigger == AdsTrigger::HoldRightClick,
                    "Mantener clic derecho",
                )
                .clicked()
                {
                    p.ads.trigger = AdsTrigger::HoldRightClick;
                    changed = true;
                }
                if pill_button(
                    ui,
                    p.ads.trigger == AdsTrigger::ToggleRightClick,
                    "Alternar con clic",
                )
                .clicked()
                {
                    p.ads.trigger = AdsTrigger::ToggleRightClick;
                    changed = true;
                }
            });
        });

        if p.ads.action == AdsAction::FineDot {
            ui.add_space(10.0);
            section_card(ui, "Estilo del Punto Fino (ADS)", |ui| {
                egui::Grid::new("ads_style_grid")
                    .num_columns(2)
                    .spacing([12.0, 8.0])
                    .show(ui, |ui| {
                        ui.label(RichText::new("Color al apuntar").color(TEXT_SECONDARY));
                        ui.horizontal(|ui| {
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
                            for c in [
                                [255, 59, 107, 255],
                                [16, 216, 144, 255],
                                [255, 255, 255, 255],
                                [255, 230, 0, 255],
                            ] {
                                let sw_col = Color32::from_rgb(c[0], c[1], c[2]);
                                let (sw_rect, sw_resp) =
                                    ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                                ui.painter().circle_filled(sw_rect.center(), 7.0, sw_col);
                                if sw_resp.clicked() {
                                    p.ads.fine_dot.color_rgba = c;
                                    changed = true;
                                }
                            }
                        });
                        ui.end_row();

                        ui.label(RichText::new("Tamaño punto").color(TEXT_SECONDARY));
                        changed |= ui
                            .add(
                                egui::Slider::new(&mut p.ads.fine_dot.size_px, 1.0..=5.0)
                                    .suffix(" px"),
                            )
                            .changed();
                        ui.end_row();

                        ui.label(RichText::new("Opacidad").color(TEXT_SECONDARY));
                        changed |= ui
                            .add(egui::Slider::new(&mut p.ads.fine_dot.opacity, 0.2..=1.0))
                            .changed();
                        ui.end_row();

                        ui.label(RichText::new("Contorno sutil").color(TEXT_SECONDARY));
                        ui.horizontal(|ui| {
                            changed |= ui
                                .checkbox(&mut p.ads.fine_dot.outline_enabled, "Activo")
                                .changed();
                            if p.ads.fine_dot.outline_enabled {
                                changed |= ui
                                    .add(egui::Slider::new(
                                        &mut p.ads.fine_dot.outline_alpha,
                                        0.1..=1.0,
                                    ))
                                    .changed();
                            }
                        });
                        ui.end_row();

                        ui.label(RichText::new("Forma").color(TEXT_SECONDARY));
                        ui.horizontal(|ui| {
                            if pill_button(ui, p.ads.fine_dot.shape_circle, "Circular").clicked() {
                                p.ads.fine_dot.shape_circle = true;
                                changed = true;
                            }
                            if pill_button(ui, !p.ads.fine_dot.shape_circle, "Cuadrado").clicked() {
                                p.ads.fine_dot.shape_circle = false;
                                changed = true;
                            }
                        });
                        ui.end_row();
                    });
            });
        }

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
                if pill_button(ui, self.catalog_filter == f, f.label()).clicked() {
                    self.catalog_filter = f;
                }
            }
        });
        ui.label(
            RichText::new(
                "Haz clic en cualquier mira para cargarla (tu punto ADS al apuntar se conserva). Ajusta su tamaño arriba.",
            )
            .size(11.5)
            .color(TEXT_MUTED),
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

        let cols = ((ui.available_width() / 130.0).floor() as usize).clamp(2, 4);
        egui::ScrollArea::vertical()
            .id_salt("catalog_scroll")
            .show(ui, |ui| {
                for row in filtered.chunks(cols) {
                    ui.horizontal(|ui| {
                        let card_w = ((ui.available_width() - (cols as f32 - 1.0) * 8.0)
                            / cols as f32)
                            .max(104.0);
                        for item in row {
                            let is_selected =
                                self.selected_catalog_id.as_deref() == Some(&item.id);
                            let card_size = Vec2::new(card_w, 94.0);
                            let (rect, resp) = ui.allocate_exact_size(card_size, Sense::click());
                            let painter = ui.painter_at(rect);

                            let bg = if is_selected {
                                Color32::from_rgb(44, 20, 27)
                            } else if resp.hovered() {
                                BG_HOVER
                            } else {
                                BG_CARD
                            };
                            let border = if is_selected {
                                Stroke::new(1.5, ACCENT)
                            } else if resp.hovered() {
                                Stroke::new(1.0, BORDER_STRONG)
                            } else {
                                Stroke::new(1.0, BORDER_SUBTLE)
                            };
                            painter.rect_filled(rect, 8.0, bg);
                            painter.rect_stroke(rect, 8.0, border, egui::StrokeKind::Inside);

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
                                Pos2::new(rect.center().x, rect.bottom() - 13.0),
                                egui::Align2::CENTER_CENTER,
                                &item.name,
                                egui::FontId::proportional(11.0),
                                if is_selected {
                                    TEXT_PRIMARY
                                } else {
                                    TEXT_SECONDARY
                                },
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

    fn render_activation_tab(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;

        section_card(ui, "Arranque y Standby", |ui| {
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

            ui.add_space(4.0);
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
                if self.config.cycle_profile_hotkey.is_some() && ui.small_button("Quitar").clicked()
                {
                    self.config.cycle_profile_hotkey = None;
                    self.commit_and_save();
                }
            });
        });

        ui.add_space(10.0);

        let p = self.config.active_profile_mut();
        section_card(ui, "Monitor y Posición Exacta", |ui| {
            egui::Grid::new("screen_grid")
                .num_columns(2)
                .spacing([12.0, 8.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Monitor").color(TEXT_SECONDARY));
                    let cur_mon = p
                        .hipfire
                        .placement
                        .monitor_id
                        .clone()
                        .and_then(|id| {
                            self.monitors
                                .iter()
                                .find(|m| m.id == id)
                                .map(|m| m.label.clone())
                        })
                        .unwrap_or_else(|| "Principal (automático)".to_string());
                    egui::ComboBox::from_id_salt("monitor_combo")
                        .selected_text(cur_mon)
                        .width(200.0)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_value(
                                    &mut p.hipfire.placement.monitor_id,
                                    None,
                                    "Principal (automático)",
                                )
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
                    ui.end_row();

                    ui.label(RichText::new("Ajuste centro (px)").color(TEXT_SECONDARY));
                    ui.horizontal(|ui| {
                        changed |= ui
                            .add(
                                egui::DragValue::new(&mut p.hipfire.placement.offset_x)
                                    .prefix("X: ")
                                    .range(-200..=200),
                            )
                            .changed();
                        changed |= ui
                            .add(
                                egui::DragValue::new(&mut p.hipfire.placement.offset_y)
                                    .prefix("Y: ")
                                    .range(-200..=200),
                            )
                            .changed();
                        if ui.button("0, 0").clicked() {
                            p.hipfire.placement.offset_x = 0;
                            p.hipfire.placement.offset_y = 0;
                            changed = true;
                        }
                    });
                    ui.end_row();
                });
        });

        ui.add_space(10.0);

        section_card(ui, "Juegos Vinculados y Código DX1", |ui| {
            ui.label(
                RichText::new("Ejecutables para auto-activar este perfil (ej: cod.exe, cod24.exe):")
                    .size(12.0)
                    .color(TEXT_MUTED),
            );
            if ui
                .add(
                    egui::TextEdit::singleline(&mut self.exe_input)
                        .desired_width(ui.available_width()),
                )
                .changed()
            {
                self.config.active_profile_mut().exe_filters = self
                    .exe_input
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                changed = true;
            }

            ui.add_space(6.0);
            ui.label(RichText::new("Pegar código DX1:").size(12.0).color(TEXT_MUTED));
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.dx1_input)
                        .desired_width((ui.available_width() - 92.0).max(120.0)),
                );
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
        });

        if changed {
            self.push_live_preview();
        }
    }

    fn render_right_preview_panel(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Vista Previa").size(13.0).strong().color(TEXT_PRIMARY));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if pill_button(ui, self.preview_on_screen, "Probar en pantalla").clicked() {
                    self.preview_on_screen = !self.preview_on_screen;
                    self.send_ipc(IpcMessage::SetForceVisible(self.preview_on_screen));
                    if self.preview_on_screen {
                        let prof = self.config.active_profile().clone();
                        self.send_ipc(IpcMessage::PreviewProfile(prof));
                    }
                }
            });
        });

        ui.add_space(6.0);

        let profile_snap = self.config.active_profile().clone();
        let asset_ref = self.cached_asset.as_ref();
        let force = self.dirty_preview;
        self.dirty_preview = false;
        self.preview.show(ui, &profile_snap, asset_ref, force);

        ui.add_space(10.0);

        section_card(ui, "Compartir y Exportar", |ui| {
            ui.horizontal(|ui| {
                let is_custom =
                    self.config.active_profile().hipfire.shape == CrosshairShape::CustomAsset;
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
                if ui.button("PNG").clicked()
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
                if ui.button("SVG").clicked() {
                    if self.config.active_profile().hipfire.shape == CrosshairShape::CustomAsset {
                        self.set_status("Las imágenes propias no se exportan a SVG", true);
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
        });

        if let Some((ref msg, is_err)) = self.status_msg {
            ui.add_space(8.0);
            let col = if is_err { DANGER } else { ACCENT };
            egui::Frame::new()
                .fill(BG_ELEVATED)
                .stroke(Stroke::new(1.0, col))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.label(RichText::new(msg).size(12.0).color(col));
                });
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

        // Left navigation rail
        egui::Panel::left("dashx_sidebar")
            .exact_size(198.0)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(BG_SIDEBAR)
                    .inner_margin(Margin::symmetric(12, 14))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
            )
            .show(ui, |ui| {
                self.render_sidebar(ui);
            });

        // Right live preview dock
        egui::Panel::right("dashx_preview_panel")
            .exact_size(340.0)
            .resizable(false)
            .frame(
                egui::Frame::new()
                    .fill(BG_CANVAS)
                    .inner_margin(Margin::symmetric(14, 14))
                    .stroke(Stroke::new(1.0, BORDER_SUBTLE)),
            )
            .show(ui, |ui| {
                self.render_right_preview_panel(ui);
            });

        // Center workspace
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(BG_CANVAS)
                    .inner_margin(Margin::symmetric(16, 14)),
            )
            .show(ui, |ui| {
                if self.tab != EditorTab::ActivationAndScreen {
                    self.render_thickness_bar(ui);
                    ui.add_space(10.0);
                }

                if self.tab == EditorTab::Catalog {
                    self.render_catalog_tab(&ctx, ui);
                } else {
                    egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                        EditorTab::Hipfire => self.render_hipfire_tab(ui),
                        EditorTab::Ads => self.render_ads_tab(ui),
                        EditorTab::ActivationAndScreen => self.render_activation_tab(ui),
                        EditorTab::Catalog => {}
                    });
                }
            });
    }
}

pub fn run_editor(pipe_name: Option<String>) -> Result<(), String> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1060.0, 660.0])
            .with_min_inner_size([920.0, 560.0])
            .with_title("DashX"),
        ..Default::default()
    };
    eframe::run_native(
        "DashX",
        options,
        Box::new(move |cc| {
            apply_dashx_theme(&cc.egui_ctx);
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
