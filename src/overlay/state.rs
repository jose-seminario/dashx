use crate::config::model::{AdsAction, AdsTrigger, AppConfig, Profile};
use crate::renderer::skia::RenderState;

#[derive(Debug, Clone)]
pub struct DaemonState {
    pub config: AppConfig,
    pub preview_override: Option<Profile>,
    pub manual_visible: Option<bool>,
    pub matched_game_profile_id: Option<String>,
    pub editor_focused: bool,
    pub force_visible_for_editor: bool,
    pub is_firing: bool,
    pub is_ads: bool,
    pub bloom_px: f32,
}

impl DaemonState {
    pub fn new(config: AppConfig) -> Self {
        Self {
            config,
            preview_override: None,
            manual_visible: None,
            matched_game_profile_id: None,
            editor_focused: false,
            force_visible_for_editor: false,
            is_firing: false,
            is_ads: false,
            bloom_px: 0.0,
        }
    }

    pub fn is_visible(&self) -> bool {
        if self.force_visible_for_editor {
            return true;
        }
        if let Some(v) = self.manual_visible {
            return v;
        }
        if self.config.auto_show_on_matched_game && self.matched_game_profile_id.is_some() {
            return true;
        }
        !self.config.start_in_standby
    }

    pub fn active_profile(&self) -> &Profile {
        if let Some(ref p) = self.preview_override {
            return p;
        }
        if let Some(ref id) = self.matched_game_profile_id
            && let Some(p) = self.config.profiles.iter().find(|p| &p.id == id)
        {
            return p;
        }
        self.config.active_profile()
    }

    pub fn render_state(&self) -> RenderState {
        RenderState {
            bloom_px: self.bloom_px,
            is_firing: self.is_firing,
            is_ads: self.is_ads,
        }
    }

    pub fn toggle_activation(&mut self) -> bool {
        let next = !self.is_visible();
        self.manual_visible = Some(next);
        if !next {
            self.is_firing = false;
            self.is_ads = false;
            self.bloom_px = 0.0;
        }
        next
    }

    pub fn on_foreground_exe(&mut self, exe_name: Option<&str>) -> bool {
        let normalized = exe_name.map(|s| s.trim().to_ascii_lowercase());
        let matched = normalized.as_deref().and_then(|exe| {
            self.config.profiles.iter().find(|p| {
                p.exe_filters
                    .iter()
                    .any(|f| f.trim().eq_ignore_ascii_case(exe))
            })
        });

        let new_id = matched.map(|p| p.id.clone());
        let profile_changed = self.matched_game_profile_id != new_id;
        self.matched_game_profile_id = new_id;

        let had_transient = self.is_firing || self.is_ads || self.bloom_px > 0.0;
        // Clear any held/toggled firing/ADS state on window switch so nothing sticks across Alt+Tab
        self.is_firing = false;
        self.is_ads = false;
        self.bloom_px = 0.0;

        if self.matched_game_profile_id.is_some()
            && profile_changed
            && self.config.auto_show_on_matched_game
        {
            self.manual_visible = None;
        }
        profile_changed || had_transient
    }

    pub fn on_left_mouse(&mut self, down: bool) {
        if !down {
            self.is_firing = false;
            return;
        }
        if self.editor_focused || !self.is_visible() {
            return;
        }
        self.is_firing = true;
        let bloom = &self.active_profile().hipfire.bloom;
        if bloom.enabled {
            self.bloom_px = (self.bloom_px + bloom.fire_impulse).min(bloom.hold_max_spread);
        }
    }

    pub fn on_right_mouse(&mut self, down: bool) {
        let ads = &self.active_profile().ads;
        if ads.action == AdsAction::Disabled {
            self.is_ads = false;
            return;
        }
        if !down && ads.trigger == AdsTrigger::HoldRightClick {
            self.is_ads = false;
            return;
        }
        if self.editor_focused || !self.is_visible() {
            return;
        }
        match ads.trigger {
            AdsTrigger::HoldRightClick => {
                self.is_ads = down;
            }
            AdsTrigger::ToggleRightClick => {
                if down {
                    self.is_ads = !self.is_ads;
                }
            }
        }
    }

    pub fn tick_bloom(&mut self, dt_secs: f32) -> bool {
        let bloom = self.active_profile().hipfire.bloom.clone();
        if self.is_firing && bloom.enabled {
            let next =
                (self.bloom_px + bloom.fire_impulse * 2.5 * dt_secs).min(bloom.hold_max_spread);
            let changed = (next - self.bloom_px).abs() > 0.01;
            self.bloom_px = next;
            return changed;
        }
        if self.bloom_px > 0.0 {
            let speed = bloom.recovery_speed.max(1.0);
            self.bloom_px *= (-speed * dt_secs).exp();
            if self.bloom_px < 0.05 {
                self.bloom_px = 0.0;
            }
            return true;
        }
        false
    }

    pub fn needs_animation(&self) -> bool {
        if !self.is_visible() {
            return false;
        }
        if self.is_ads
            && matches!(
                self.active_profile().ads.action,
                AdsAction::FineDot | AdsAction::Hide
            )
        {
            return false;
        }
        let bloom = &self.active_profile().hipfire.bloom;
        (self.is_firing && bloom.enabled && self.bloom_px < bloom.hold_max_spread)
            || self.bloom_px > 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_in_standby_and_toggles_via_activation_button() {
        let mut st = DaemonState::new(AppConfig::default());
        assert!(!st.is_visible());

        assert!(st.toggle_activation());
        assert!(st.is_visible());

        assert!(!st.toggle_activation());
        assert!(!st.is_visible());
    }

    #[test]
    fn matched_game_exe_auto_activates_and_switches_profile_then_clears_on_exit() {
        let mut st = DaemonState::new(AppConfig::default());
        assert!(!st.is_visible());

        let changed = st.on_foreground_exe(Some("cod.exe"));
        assert!(changed);
        assert!(st.is_visible());
        assert_eq!(st.active_profile().id, "cod-dual");

        st.on_left_mouse(true);
        st.on_right_mouse(true);
        assert!(st.is_ads);

        st.on_foreground_exe(Some("explorer.exe"));
        assert!(!st.is_visible());
        assert!(!st.is_ads);
        assert!(!st.is_firing);
    }

    #[test]
    fn bloom_clamps_to_hold_max_and_decays_to_zero_stopping_timer() {
        let mut st = DaemonState::new(AppConfig::default());
        st.toggle_activation();

        for _ in 0..10 {
            st.on_left_mouse(true);
            st.on_left_mouse(false);
        }
        let max_spread = st.active_profile().hipfire.bloom.hold_max_spread;
        assert!(st.bloom_px <= max_spread + 0.001);
        assert!(st.needs_animation());

        for _ in 0..120 {
            st.tick_bloom(0.016);
        }
        assert_eq!(st.bloom_px, 0.0);
        assert!(!st.needs_animation());
    }

    #[test]
    fn editor_focus_suppresses_global_mouse_clicks() {
        let mut st = DaemonState::new(AppConfig::default());
        st.force_visible_for_editor = true;
        st.editor_focused = true;

        st.on_left_mouse(true);
        st.on_right_mouse(true);
        assert_eq!(st.bloom_px, 0.0);
        assert!(!st.is_ads);
    }

    #[test]
    fn right_click_toggle_mode_alternates_ads_state() {
        let mut cfg = AppConfig::default();
        cfg.active_profile_mut().ads.trigger = AdsTrigger::ToggleRightClick;
        let mut st = DaemonState::new(cfg);
        st.toggle_activation();

        st.on_right_mouse(true);
        assert!(st.is_ads);
        st.on_right_mouse(false);
        assert!(st.is_ads);

        st.on_right_mouse(true);
        assert!(!st.is_ads);
    }

    #[test]
    fn switching_non_matched_windows_or_between_games_clears_ads_and_signals_redraw() {
        let mut st = DaemonState::new(AppConfig::default());
        st.toggle_activation();

        st.on_right_mouse(true);
        assert!(st.is_ads);
        assert!(st.on_foreground_exe(Some("notepad.exe")));
        assert!(!st.is_ads);

        st.on_foreground_exe(Some("cod.exe"));
        st.on_right_mouse(true);
        assert!(st.is_ads);
        assert!(st.on_foreground_exe(Some("cs2.exe")));
        assert!(!st.is_ads);
    }

    #[test]
    fn bloom_animation_pauses_while_ads_fine_dot_or_hide_is_active() {
        let mut st = DaemonState::new(AppConfig::default());
        st.toggle_activation();
        st.on_left_mouse(true);
        st.on_left_mouse(false);
        assert!(st.needs_animation());

        st.on_right_mouse(true);
        assert!(st.is_ads);
        assert!(!st.needs_animation());
    }
}
