use eframe::egui::{
    self, Color32, CornerRadius, Margin, RichText, Stroke, ThemePreference, Vec2,
};

pub const BG_CANVAS: Color32 = Color32::from_rgb(14, 15, 19);
pub const BG_SIDEBAR: Color32 = Color32::from_rgb(18, 19, 24);
pub const BG_CARD: Color32 = Color32::from_rgb(23, 25, 32);
pub const BG_INPUT: Color32 = Color32::from_rgb(11, 12, 16);
pub const BG_ELEVATED: Color32 = Color32::from_rgb(31, 34, 43);
pub const BG_HOVER: Color32 = Color32::from_rgb(42, 45, 56);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(36, 40, 50);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(54, 58, 72);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 239, 244);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(158, 166, 178);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(104, 112, 126);

// Medium wine-red accent with crisp black foreground text when selected
pub const ACCENT: Color32 = Color32::from_rgb(218, 74, 96);
pub const ACCENT_DEEP: Color32 = Color32::from_rgb(156, 36, 58);
pub const ACCENT_FG: Color32 = Color32::from_rgb(10, 11, 14);
pub const DANGER: Color32 = Color32::from_rgb(245, 95, 105);

pub fn accent_tint() -> Color32 {
    Color32::from_rgba_unmultiplied(186, 46, 70, 48)
}

pub fn apply_dashx_theme(ctx: &egui::Context) {
    // Force dark theme regardless of Windows light/dark mode setting
    ctx.set_theme(ThemePreference::Dark);

    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(11.0, 6.0);
        style.spacing.interact_size = Vec2::new(40.0, 26.0);
        style.spacing.slider_width = 156.0;
        style.spacing.window_margin = Margin::same(12);
        style.spacing.menu_margin = Margin::same(8);

        let v = &mut style.visuals;
        v.dark_mode = true;
        v.panel_fill = BG_CANVAS;
        v.window_fill = BG_SIDEBAR;
        v.faint_bg_color = BG_CARD;
        v.extreme_bg_color = BG_INPUT;
        v.window_corner_radius = CornerRadius::same(10);
        v.menu_corner_radius = CornerRadius::same(8);
        v.window_stroke = Stroke::new(1.0, BORDER_STRONG);

        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1.0, ACCENT_FG);

        v.widgets.noninteractive.bg_fill = BG_CARD;
        v.widgets.noninteractive.weak_bg_fill = BG_CARD;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_SECONDARY);
        v.widgets.noninteractive.corner_radius = CornerRadius::same(6);

        v.widgets.inactive.bg_fill = BG_ELEVATED;
        v.widgets.inactive.weak_bg_fill = BG_ELEVATED;
        v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
        v.widgets.inactive.corner_radius = CornerRadius::same(6);

        v.widgets.hovered.bg_fill = BG_HOVER;
        v.widgets.hovered.weak_bg_fill = BG_HOVER;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
        v.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
        v.widgets.hovered.corner_radius = CornerRadius::same(6);

        v.widgets.active.bg_fill = ACCENT;
        v.widgets.active.weak_bg_fill = ACCENT;
        v.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
        v.widgets.active.fg_stroke = Stroke::new(1.0, ACCENT_FG);
        v.widgets.active.corner_radius = CornerRadius::same(6);

        v.widgets.open.bg_fill = BG_HOVER;
        v.widgets.open.weak_bg_fill = BG_HOVER;
        v.widgets.open.bg_stroke = Stroke::new(1.0, ACCENT);
        v.widgets.open.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
        v.widgets.open.corner_radius = CornerRadius::same(6);

        v.slider_trailing_fill = true;
    });
}

pub fn section_card<R>(
    ui: &mut egui::Ui,
    title: &str,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    egui::Frame::new()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new(title)
                    .size(13.0)
                    .strong()
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(6.0);
            add_contents(ui)
        })
        .inner
}

pub fn pill_button(ui: &mut egui::Ui, selected: bool, label: &str) -> egui::Response {
    let (fill, stroke, text_col) = if selected {
        (ACCENT, Stroke::new(1.0, ACCENT), ACCENT_FG)
    } else {
        (BG_ELEVATED, Stroke::new(1.0, BORDER_SUBTLE), TEXT_SECONDARY)
    };
    let text = if selected {
        RichText::new(label).size(12.0).strong().color(text_col)
    } else {
        RichText::new(label).size(12.0).color(text_col)
    };
    ui.add(
        egui::Button::new(text)
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(6)),
    )
}

pub fn primary_cta_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(12.5).strong().color(ACCENT_FG))
            .fill(ACCENT)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(7))
            .min_size(Vec2::new(ui.available_width(), 32.0)),
    )
}
