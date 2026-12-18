use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ThicknessPreset {
    Delicate,
    Balanced,
    Defined,
    Custom(f32),
}

impl ThicknessPreset {
    pub fn resolve_thickness(&self) -> f32 {
        match *self {
            Self::Delicate => 1.0,
            Self::Balanced => 2.0,
            Self::Defined => 3.0,
            Self::Custom(v) => v.clamp(0.5, 12.0),
        }
    }

    pub fn default_outline(&self) -> (f32, f32) {
        match *self {
            Self::Delicate => (0.75, 0.55),
            Self::Balanced => (0.85, 0.65),
            Self::Defined => (1.0, 0.75),
            Self::Custom(_) => (0.85, 0.65),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CrosshairShape {
    Cross,
    DotOnly,
    Ring,
    Chevron,
    DiagonalX,
    Brackets,
    InvertedV,
    TaperedCross,
    Wings,
    TargetCircle,
    CustomAsset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TShapeMode {
    Never,
    Always,
    OnlyWhileFiring,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LineCapStyle {
    Sharp,
    SoftRound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CenterAlignment {
    CrispPixelSnap,
    TrueGeometricCenter,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AdsTrigger {
    HoldRightClick,
    ToggleRightClick,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AdsAction {
    FineDot,
    Hide,
    SwitchProfile(String),
    Disabled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FineDotSpec {
    pub size_px: f32,
    pub color_rgba: [u8; 4],
    pub opacity: f32,
    pub outline_enabled: bool,
    pub outline_alpha: f32,
    pub shape_circle: bool,
}

impl Default for FineDotSpec {
    fn default() -> Self {
        Self {
            size_px: 2.0,
            color_rgba: [255, 59, 107, 255],
            opacity: 1.0,
            outline_enabled: true,
            outline_alpha: 0.6,
            shape_circle: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AdsSpec {
    pub trigger: AdsTrigger,
    pub action: AdsAction,
    pub fine_dot: FineDotSpec,
}

impl Default for AdsSpec {
    fn default() -> Self {
        Self {
            trigger: AdsTrigger::HoldRightClick,
            action: AdsAction::FineDot,
            fine_dot: FineDotSpec::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LineSpec {
    pub length: f32,
    pub thickness: f32,
    pub gap: f32,
    pub opacity: f32,
    pub color_rgba: [u8; 4],
    pub blur: f32,
    pub rotation_deg: f32,
    pub cap: LineCapStyle,
    pub t_shape: TShapeMode,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DotSpec {
    pub enabled: bool,
    pub size: f32,
    pub opacity: f32,
    pub color_rgba: [u8; 4],
    pub blur: f32,
    pub square: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutlineSpec {
    pub enabled: bool,
    pub thickness: f32,
    pub opacity: f32,
    pub color_rgba: [u8; 4],
    pub blur: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BloomSpec {
    pub enabled: bool,
    pub fire_impulse: f32,
    pub hold_max_spread: f32,
    pub recovery_speed: f32,
    pub scale_custom_asset: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AssetSpec {
    pub path: String,
    pub scale: f32,
    pub opacity: f32,
    pub tint_rgba: Option<[u8; 4]>,
    pub rotation_deg: f32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlacementSpec {
    pub monitor_id: Option<String>,
    pub offset_x: i32,
    pub offset_y: i32,
    pub alignment: CenterAlignment,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HipfireSpec {
    pub shape: CrosshairShape,
    pub thickness_preset: ThicknessPreset,
    pub lines: LineSpec,
    pub dot: DotSpec,
    pub outline: OutlineSpec,
    pub bloom: BloomSpec,
    pub asset: AssetSpec,
    pub placement: PlacementSpec,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyBinding {
    pub vk_code: u16,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub label: String,
}

impl Default for KeyBinding {
    fn default() -> Self {
        Self {
            vk_code: 0x75, // VK_F6
            ctrl: false,
            alt: false,
            shift: false,
            label: "F6".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub exe_filters: Vec<String>,
    pub hipfire: HipfireSpec,
    pub ads: AdsSpec,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppConfig {
    pub active_profile_id: String,
    pub profiles: Vec<Profile>,
    pub start_in_standby: bool,
    pub auto_show_on_matched_game: bool,
    pub start_with_windows: bool,
    pub show_osd_toast: bool,
    pub activation_hotkey: Option<KeyBinding>,
    pub cycle_profile_hotkey: Option<KeyBinding>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let profiles = builtin_presets();
        let active_profile_id = profiles
            .first()
            .map(|p| p.id.clone())
            .unwrap_or_else(|| "cod-dual".to_string());
        Self {
            active_profile_id,
            profiles,
            start_in_standby: true,
            auto_show_on_matched_game: true,
            start_with_windows: false,
            show_osd_toast: true,
            activation_hotkey: Some(KeyBinding::default()),
            cycle_profile_hotkey: None,
        }
    }
}

impl AppConfig {
    pub fn active_profile(&self) -> &Profile {
        self.profiles
            .iter()
            .find(|p| p.id == self.active_profile_id)
            .or_else(|| self.profiles.first())
            .expect("AppConfig always retains at least one profile")
    }

    pub fn active_profile_mut(&mut self) -> &mut Profile {
        let idx = self
            .profiles
            .iter()
            .position(|p| p.id == self.active_profile_id)
            .unwrap_or(0);
        &mut self.profiles[idx]
    }
}

pub fn builtin_presets() -> Vec<Profile> {
    const PRESETS_JSON: &str = include_str!("../../assets/presets.json");
    serde_json::from_str(PRESETS_JSON).expect("embedded presets.json must be valid")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogItem {
    pub id: String,
    pub name: String,
    pub category: String,
    pub hipfire: HipfireSpec,
}

pub fn builtin_catalog() -> Vec<CatalogItem> {
    const CATALOG_JSON: &str = include_str!("../../assets/catalog.json");
    serde_json::from_str(CATALOG_JSON).expect("embedded catalog.json must be valid")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thickness_presets_resolve_to_delicate_calibrated_values() {
        assert_eq!(ThicknessPreset::Delicate.resolve_thickness(), 1.0);
        assert_eq!(ThicknessPreset::Balanced.resolve_thickness(), 2.0);
        assert_eq!(ThicknessPreset::Defined.resolve_thickness(), 3.0);
        assert_eq!(ThicknessPreset::Custom(0.1).resolve_thickness(), 0.5);
        assert_eq!(ThicknessPreset::Custom(4.5).resolve_thickness(), 4.5);

        assert_eq!(ThicknessPreset::Delicate.default_outline(), (0.75, 0.55));
        assert_eq!(ThicknessPreset::Balanced.default_outline(), (0.85, 0.65));
        assert_eq!(ThicknessPreset::Defined.default_outline(), (1.0, 0.75));
    }

    #[test]
    fn builtin_presets_parse_and_include_dot_and_cod_dual() {
        let presets = builtin_presets();
        assert!(presets.len() >= 8);
        assert!(presets.iter().any(|p| p.hipfire.shape == CrosshairShape::DotOnly));
        assert!(presets.iter().any(|p| p.id == "cod-dual"));
    }

    #[test]
    fn default_config_starts_in_standby_with_ads_fine_dot() {
        let cfg = AppConfig::default();
        assert!(cfg.start_in_standby);
        assert!(!cfg.start_with_windows);
        assert!(cfg.auto_show_on_matched_game);
        assert_eq!(cfg.active_profile().ads.action, AdsAction::FineDot);
        assert!(cfg.activation_hotkey.is_some());
    }

    #[test]
    fn builtin_catalog_loads_all_categories_and_40_styles() {
        let cat = builtin_catalog();
        assert_eq!(cat.len(), 40);
        assert!(cat.iter().any(|c| c.category == "Puntos"));
        assert!(cat.iter().any(|c| c.category == "Cruces"));
        assert!(cat.iter().any(|c| c.category == "Especiales"));
    }
}
