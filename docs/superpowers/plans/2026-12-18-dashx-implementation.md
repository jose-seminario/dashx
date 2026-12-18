# DashX Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build DashX (`dashx.exe`), a pure-Rust, ultra-lightweight Windows crosshair overlay and disposable visual editor with pixel-exact DPI-aware centering, 3 delicate thickness presets, dual Hipfire/ADS fine-dot mode, standby activation hotkey capture, and Borderless game Z-order stability.

**Architecture:** Single-binary dual-mode architecture. Launching `dashx.exe` starts a pure-Win32 daemon (~4–8 MB RAM, 0% GPU) using `UpdateLayeredWindow` driven only on demand via `tiny-skia` CPU rendering, passive `WM_INPUT` Raw Input (left-click bloom, right-click ADS fine dot, non-blocking activation binding), `SetWinEventHook` foreground game detection with 250 ms staggered `HWND_TOPMOST` re-anchoring, and a system tray icon. Opening the editor spawns `dashx.exe --editor --pipe <name>` using `eframe`/`egui` and streams live edits over a Win32 Named Pipe; closing the editor terminates the child process so 100% of GUI/GPU memory is reclaimed by Windows.

**Tech Stack:** Rust (stable, x86_64-pc-windows-msvc), `windows` (Win32 APIs), `tiny-skia`, `resvg`, `image`, `eframe`/`egui`, `serde`/`serde_json`, `flate2`, `base64`, `rfd` (native file dialogs).

**Spec:** `docs/superpowers/specs/2026-12-18-dashx-design.md`

## Global Constraints

- Target OS: Windows 10 (1903+) / Windows 11, x86_64, single portable binary `dashx.exe`.
- Anti-cheat safety: zero DLL injection, zero DirectX/Vulkan hooking, zero game process memory reads, zero `WH_MOUSE_LL`/`WH_KEYBOARD_LL`.
- Zero idle polling: daemon sleeps in kernel message wait (`MsgWaitForMultipleObjectsEx` / `GetMessageW`) at ~0% CPU when static or in Standby; timer runs only during active bloom decay or 250 ms Z-order re-anchor / 1 s OSD toast.
- DPI awareness: `DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2` via both manifest and startup API; all overlay coordinates in raw physical pixels.
- Dual crosshair: Right-click (ADS) defaults to `AdsAction::FineDot` with independent color, size, outline, and Hold/Toggle mode.
- Standby & Autostart: `start_in_standby = true` by default; `start_with_windows` manages `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`; interactive "Botón de activar" captures keyboard keys or Mouse4/Mouse5 passively without swallowing game keys.
- `DX1:...` share codes serialize procedural settings (`hipfire` + `ads` + `offset_x/y` + `alignment`) only; `CustomAsset` is excluded from `DX1:` and exported via `.dashx`/`.png`/`.svg`.

## Review Focus

- Malformed, truncated, or oversized `DX1:...` share codes pasted into the editor must return a clean `Err` without panicking or allocating huge decompression buffers.
- Odd vs. even thickness parity (`1px`/`3px` vs `2px`) with `CrispPixelSnap` vs `TrueGeometricCenter` and non-zero rotation must stay centered inside the even-sized `tiny-skia` canvas without clipping outlines/blur.
- Corrupted or missing `%APPDATA%\DashX\config.json` or invalid custom PNG/SVG asset paths must fall back gracefully to defaults without crashing the daemon at Windows startup.
- Rapid left-click bursts + right-click ADS transitions must clamp `bloom_current` at `hold_max_spread`, turn off the animation timer completely after decay, and never leave stale ADS state when switching away from a game.
- Named Pipe disconnections or `--editor` crashes/closes must cleanly restore daemon Raw Input listening and never deadlock the daemon message loop.

---

### Task 1: Project Scaffolding, Manifest, and Core Config Model

**Files:**
- Create: `Cargo.toml`
- Create: `build.rs`
- Create: `assets/app.manifest`
- Create: `assets/presets.json`
- Create: `src/lib.rs`
- Create: `src/config/mod.rs`
- Create: `src/config/model.rs`

**Interfaces:**
- Produces: `ThicknessPreset`, `CrosshairShape`, `TShapeMode`, `LineCapStyle`, `CenterAlignment`, `AdsAction`, `AdsTrigger`, `FineDotSpec`, `AdsSpec`, `HipfireSpec`, `KeyBinding`, `Profile`, `AppConfig`, `builtin_presets() -> Vec<Profile>`, `ThicknessPreset::resolve_thickness(&self) -> f32`.

- [ ] **Step 1: Write failing unit tests for `ThicknessPreset`, `AppConfig::default()`, and `builtin_presets()`** in `src/config/model.rs` testing that:
  - `ThicknessPreset::Delicate`, `Balanced`, `Defined` resolve to `1.0`, `2.0`, `3.0` and distinct subtle outline defaults (`0.55`, `0.65`, `0.75`).
  - `AppConfig::default()` starts with `start_in_standby == true`, `start_with_windows == false`, at least one active profile whose `ads.action == AdsAction::FineDot`, and `builtin_presets()` contains `Solo Punto` (`CrosshairShape::DotOnly`) plus delicate cross presets.
- [ ] **Step 2: Run `cargo test config::model` to verify failure** (crate not created yet / fails to compile).
- [ ] **Step 3: Create `Cargo.toml`, `assets/app.manifest` (`PerMonitorV2` DPI awareness), `build.rs`, `assets/presets.json`, `src/lib.rs`, `src/config/mod.rs`, and implement `src/config/model.rs`.**
- [ ] **Step 4: Run `cargo test config::model` and verify PASS.**
- [ ] **Step 5: Commit Task 1.**

---

### Task 2: Persistence, Windows Autostart Helper, `DX1:` Share Codes, and SVG/PNG Export

**Files:**
- Create: `src/config/persistence.rs`
- Create: `src/config/share.rs`
- Modify: `src/config/mod.rs`

**Interfaces:**
- Consumes: `AppConfig`, `Profile`, `HipfireSpec`, `AdsSpec` from `config::model`.
- Produces: `config_dir() -> PathBuf`, `load_config_from(path: &Path) -> AppConfig`, `save_config_atomic(path: &Path, cfg: &AppConfig) -> io::Result<()>`, `encode_dx1(profile: &Profile) -> Result<String, ShareError>`, `decode_dx1(code: &str) -> Result<PortableCrosshair, ShareError>`, `export_profile_svg(spec: &HipfireSpec) -> String`, `set_autostart_enabled(enabled: bool, exe_path: &Path) -> Result<(), String>`, `is_autostart_enabled() -> bool`.

- [ ] **Step 1: Write failing tests in `persistence.rs` and `share.rs`:**
  - `encode_dx1` + `decode_dx1` roundtrip preserves hipfire + ADS fine-dot color/size + `offset_x/y` + `alignment`, strips `exe_filters` and `monitor_id`, and rejects `CustomAsset` with `ShareError::CustomAssetUnsupported`.
  - Malformed/corrupted/huge `DX1:` payloads return `Err` safely (bounded decompression cap `64 KiB`).
  - `load_config_from` on missing or corrupted JSON returns `AppConfig::default()` instead of panicking; `save_config_atomic` writes cleanly via temp file + rename.
  - `export_profile_svg` produces valid `<svg>` markup for Cross, DotOnly, Ring, Chevron, DiagonalX, Brackets.
- [ ] **Step 2: Run `cargo test config::` and verify RED.**
- [ ] **Step 3: Implement `persistence.rs` (including Win32 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` registry read/write/delete) and `share.rs`.**
- [ ] **Step 4: Run `cargo test config::` and verify PASS.**
- [ ] **Step 5: Commit Task 2.**

---

### Task 3: `tiny-skia` CPU Renderer, Pixel-Exact Parity, Separable Blur, and `resvg` Assets

**Files:**
- Create: `src/renderer/mod.rs`
- Create: `src/renderer/skia.rs`
- Create: `src/renderer/assets.rs`

**Interfaces:**
- Consumes: `HipfireSpec`, `AdsSpec`, `CrosshairShape`, `CenterAlignment`, `TShapeMode`.
- Produces: `RenderState { bloom_px: f32, is_firing: bool, is_ads: bool }`, `RenderedFrame { width: u32, height: u32, bgra_premul: Vec<u8> }`, `compute_canvas_size(spec: &HipfireSpec) -> u32`, `render_crosshair_rgba(profile: &Profile, state: RenderState, asset: Option<&LoadedAsset>) -> tiny_skia::Pixmap`, `render_crosshair_bgra(...) -> RenderedFrame`, `save_pixmap_png(pixmap: &Pixmap, path: &Path) -> Result<(), String>`, `LoadedAsset::from_path(path: &Path) -> Result<LoadedAsset, String>`.

- [ ] **Step 1: Write failing tests in `renderer/skia.rs`:**
  - `compute_canvas_size` always returns an even dimension (`% 2 == 0`) within `[96, 512]` covering max bloom + outline + blur padding.
  - 2px `Cross` (`Balanced`) produces symmetric alpha across `(cx-1, cx)` and `(cy-1, cy)` on an even canvas.
  - 1px `Cross` (`Delicate`) with `CrispPixelSnap` produces full opacity on one crisp pixel row/column instead of two half-alpha rows.
  - `AdsAction::FineDot` renders the ADS color dot when `state.is_ads == true` regardless of hipfire shape.
  - `TShapeMode::OnlyWhileFiring` hides the top arm only when `is_firing || bloom_px > 0.6`.
  - RGBA to BGRA in-place swizzle preserves premultiplied alpha and swaps R/B channels correctly.
- [ ] **Step 2: Run `cargo test renderer::` and verify RED.**
- [ ] **Step 3: Implement `renderer/skia.rs` and `renderer/assets.rs` (`resvg` + `image`, fast 3-pass box blur approximation for `blur > 0`, PNG export).**
- [ ] **Step 4: Run `cargo test renderer::` and verify PASS.**
- [ ] **Step 5: Commit Task 3.**

---

### Task 4: Win32 Named Pipe IPC (`ipc/pipe.rs`)

**Files:**
- Create: `src/ipc/mod.rs`
- Create: `src/ipc/pipe.rs`

**Interfaces:**
- Consumes: `Profile`, `AppConfig`, `KeyBinding`.
- Produces: `IpcMessage` enum (`PreviewProfile(Profile)`, `CommitConfig(AppConfig)`, `SetForceVisible(bool)`, `EditorFocused(bool)`, `SetMonitorPreview(Option<String>)`, `CloseEditor`), length-prefixed JSON framing helpers `write_frame` / `read_frame`, `pipe_name_for_pid(pid: u32) -> String`, `PipeServer` (non-blocking or dedicated thread waking daemon `HWND` via `PostMessageW`) & `PipeClient`.

- [ ] **Step 1: Write failing framing roundtrip tests (`write_frame` / `read_frame`) including oversized frame rejection (`> 2 MiB`) and EOF handling.**
- [ ] **Step 2: Run `cargo test ipc::` and verify RED.**
- [ ] **Step 3: Implement framing + Win32 Named Pipe server/client (`CreateNamedPipeW` / `CreateFileW`) in `src/ipc/pipe.rs`.**
- [ ] **Step 4: Run `cargo test ipc::` and verify PASS.**
- [ ] **Step 5: Commit Task 4.**

---

### Task 5: Win32 Overlay Daemon (`overlay/`) — Window, Raw Input, CoD Z-Order, Tray, and State Machine

**Files:**
- Create: `src/overlay/mod.rs`
- Create: `src/overlay/state.rs` (pure-Rust testable daemon state machine: Standby, Active, Bloom decay, ADS hold/toggle, manual lock, editor-focus suppression)
- Create: `src/overlay/win32_window.rs`
- Create: `src/overlay/raw_input.rs`
- Create: `src/overlay/game_watch.rs`
- Create: `src/overlay/tray.rs`

**Interfaces:**
- Consumes: `AppConfig`, `Profile`, `RenderedFrame`, `IpcMessage`.
- Produces: `DaemonState` (tested thoroughly in unit tests!), `run_daemon() -> Result<(), String>`.

- [ ] **Step 1: Write failing unit tests in `overlay/state.rs`:**
  - Starts in `Standby` (`is_visible() == false`) when `start_in_standby == true`.
  - Activation binding toggles visibility; when `auto_show_on_matched_game == true`, matching a game `.exe` activates and leaving hides unless manually locked.
  - Left-click increments bloom clamped to `hold_max_spread`, `tick_bloom(dt)` decays exponentially and reports `needs_animation() == false` once `< 0.05`.
  - Right-click switches to ADS (`is_ads == true`) in Hold and Toggle modes; losing game focus clears stuck `is_ads` / `is_firing`.
  - When `editor_focused == true`, global mouse/activation raw input is ignored so editor UI clicks don't trigger in-game bloom.
- [ ] **Step 2: Run `cargo test overlay::state` and verify RED.**
- [ ] **Step 3: Implement `overlay/state.rs`, `win32_window.rs` (`UpdateLayeredWindow`, monitor enumeration, mini 1 s OSD toast window), `raw_input.rs` (passive `WM_INPUT` mouse + keyboard + Mouse4/5), `game_watch.rs` (`SetWinEventHook` + 250 ms post-focus `HWND_TOPMOST` re-anchor), `tray.rs` (`Shell_NotifyIconW` with Toggle, Open Editor, Autostart toggle, Exit), and `overlay/mod.rs` integrating `MsgWaitForMultipleObjectsEx` / waitable timer.**
- [ ] **Step 4: Run `cargo test overlay::` and `cargo check` and verify PASS.**
- [ ] **Step 5: Commit Task 5.**

---

### Task 6: Disposable `egui` Editor (`editor/`) and Binary Entrypoint (`main.rs`)

**Files:**
- Create: `src/editor/mod.rs`
- Create: `src/editor/app.rs`
- Create: `src/editor/preview.rs`
- Create: `src/main.rs`

**Interfaces:**
- Consumes: `AppConfig`, `Profile`, `renderer`, `ipc::pipe::PipeClient`, `config::persistence`, `config::share`.
- Produces: `run_editor(pipe_name: Option<String>) -> Result<(), String>`, complete `dashx.exe` CLI/GUI dispatch (`--editor`, `--pipe`, single-instance `CreateMutexW`, `SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)`).

- [ ] **Step 1: Write unit/integration tests for CLI argument parsing (`parse_launch_mode`) and editor live-preview `DX1:` import/export roundtrip.**
- [ ] **Step 2: Run `cargo test` and verify RED on new tests.**
- [ ] **Step 3: Implement `src/editor/preview.rs` (live `tiny-skia` texture + 8× center loupe + click-to-bloom / RMB-ADS interactive pad), `src/editor/app.rs` (top bar with 3 delicate presets, interactive "Botón de activar" key/Mouse4/5 capture, Hipfire tab, ADS Fine Dot tab with separate color, Activation/Screen/Autostart/Exe tab, Presets tab, DX1 copy/paste, PNG/SVG export/import), and `src/main.rs`.**
- [ ] **Step 4: Run `cargo test` and `cargo build --release` and verify zero errors/warnings and binary size.**
- [ ] **Step 5: Commit Task 6.**

---

### Task 7: Audit, Code Review, Bug Fixes, Release Build & GitHub Publish

**Files:**
- Create: `.gitignore`
- Create: `README.md`
- Create: `.github/workflows/release.yml`

- [ ] **Step 1: Run `cargo clippy --all-targets` and full `cargo test` suite.**
- [ ] **Step 2: Dispatch fresh `requesting-code-review` subagent against full git diff (`main` from initial commit to HEAD) + Review Focus items.**
- [ ] **Step 3: Fix all Critical/Important issues via TDD (RED -> GREEN) and re-run full `cargo test` + `cargo clippy` + `cargo build --release`.**
- [ ] **Step 4: Smoke-test `dashx.exe` (launch daemon + `--editor`, verify process runs cleanly and terminates cleanly without panics).**
- [ ] **Step 5: Create GitHub repository `jose-seminario/dashx`, push code + tag `v0.1.0`, upload/attach release binary `dashx.exe` (via GitHub Actions release or direct release asset), and provide the direct download link.**
