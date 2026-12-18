# Diseño de Arquitectura: DashX — Overlay de Miras Ultra-Ligero en Rust

## 1. Propósito y Motivación

Construir una aplicación para Windows en **Rust nativo** con las capacidades funcionales de **Crosshair X** (editor visual, formas múltiples, punto central, contorno delicado, rotación, blur, *bloom* reactivo al disparo, mira dual automática al apuntar con clic derecho, imágenes/SVG propios, perfiles por juego, multimonitor, exportar PNG/SVG y compartir configuraciones), eliminando el peso de Electron/Chromium.

Mientras Crosshair X mantiene un navegador embebido (~200–400 MB de RAM), **DashX** separa el daemon del overlay (Win32 puro + renderizado CPU bajo demanda) del editor visual (`egui` en un proceso hijo descartable), logrando un consumo jugando de **~4–8 MB de RAM, 0% de GPU y ~0% de CPU en reposo** (y prácticamente 0 en modo *Standby*).

---

## 2. Objetivos, No-Objetivos y Anti-Objetivos

### Objetivos
- **Consumo mínimo en juego y en standby:** ~4–8 MB de RAM, 0 contextos GPU persistentes (0 MB VRAM) y ~0% CPU cuando está en standby o con la mira estática.
- **Trazos delicados y nitidez al píxel:** 3 grosores base refinados (*Fino 1 px*, *Medio 2 px*, *Marcado 3 px*) más ajuste libre, renderizados con antialiasing sub-píxel (`tiny-skia`) y contornos sutiles.
- **Centrado exacto DPI-aware:** `Per-Monitor DPI Aware v2`, coordenadas en píxeles físicos reales, manejo de paridad en resoluciones pares (ej. 1920×1080) y offset X/Y fino.
- **Mira Dual Automática (Cadera + Apuntar/ADS):** Al presionar clic derecho, la mira cambia automáticamente a un **punto fino central** con su propio color, tamaño y contorno configurables independientemente de la mira de cadera.
- **Activación limpia sin estorbar:** Arranque en **Standby** (mira oculta hasta que el usuario pulse su **Botón de activar** configurable o, opcionalmente, al detectar el shooter vinculado), con opción de **Inicio automático con Windows** desde el menú del tray (`HKCU\...\Run`).
- **Cero riesgo con Anti-Cheat:** Solo APIs públicas pasivas de Windows (`UpdateLayeredWindow`, `RegisterRawInputDevices`, `SetWinEventHook` out-of-context). Sin inyección DLL, sin hooks de DirectX/Vulkan, sin lectura de memoria.

### No-Objetivos (v1)
- **Pantalla completa exclusiva (Exclusive Fullscreen):** v1 apunta a **Pantalla completa sin bordes (Fullscreen Borderless)** y **Modo Ventana** (estándar en CoD/Warzone y shooters DX12/Vulkan modernos). Una extensión UWP de Xbox Game Bar queda como fase 2 opcional.
- **Juegos elevados «Como Administrador»:** v1 opera como binario portable sin privilegios elevados ni prompts UAC (Medium-IL). *(Decisión por defecto: si un juego puntual corre como Admin, el usuario puede lanzar `dashx.exe` como Administrador manualmente).*
- **Galería online / Backend en la nube:** Sin cuentas ni servidores en v1; se sustituye por presets curados + códigos cortos `DX1:...` + exportación PNG/SVG/archivo local.

### Anti-Objetivos
- Mantener WebView2, Electron o contextos DX12/OpenGL vivos mientras se juega.
- Ejecutar un bucle constante a 60/144 FPS cuando la mira no está animándose.
- Interceptar o bloquear teclas que el juego necesita usar.

---

## 3. Restricciones Técnicas

- **Sistema Operativo:** Windows 10 (1903+) / Windows 11, x86_64.
- **Lenguaje y Empaquetado:** Rust estable, compilado en un único ejecutable (`dashx.exe`, ~3–6 MB con LTO y `strip = true`).
- **Seguridad Anti-Cheat:** Sin `WH_MOUSE_LL`, sin `WH_KEYBOARD_LL`, sin inyección ni acceso a memoria de procesos de juegos.

---

## 4. Enfoques Evaluados y Decisión

1. **Opción A (Elegida) — Overlay Win32 puro (`tiny-skia`) + Editor `egui` en proceso hijo descartable (`dashx.exe --editor`):**
   - *Ventaja:* Consumo mínimo absoluto (~4–8 MB RAM, 0% GPU jugando), liberación del 100% de la memoria gráfica al cerrar el editor, vista previa idéntica al píxel usando el mismo motor `tiny-skia`.
   - *Contrapartida:* Estética del editor más limpia/técnica que una UI web.
2. **Opción B — Motor único en GPU (`wgpu` + `DirectComposition`):** Descartada por retener ~40–90 MB de RAM/VRAM en reposo.
3. **Opción C — Overlay Win32 + Editor Tauri (WebView2):** Descartada por depender de WebView2 y duplicar stack frontend.

---

## 5. Arquitectura del Sistema

### 5.1 Modelo de Dos Modos en un Solo Binario

```text
  dashx.exe (Daemon de Overlay — arranca en Standby o según config)
  ├── Win32 Layered Window (96x96..256x256 px, click-through, HWND_TOPMOST)
  ├── Renderizador CPU (tiny-skia + resvg) — solo bajo demanda
  ├── Raw Input listener (WM_INPUT pasivo: clic izq. bloom, clic der. ADS, botón activar)
  ├── SetWinEventHook (detección de juego + re-anclaje Z-order post Alt+Tab)
  ├── Tray Icon (Shell_NotifyIconW) + Mini OSD Toast (1 seg al activar/cambiar perfil)
  └── Servidor Named Pipe (\\.\pipe\dashx-ipc-<pid>)
          ▲
          │ Streaming IPC en tiempo real (<1 ms)
          │
  dashx.exe --editor --pipe <nombre> (Proceso hijo descartable)
  ├── Ventana nativa con eframe / egui
  ├── Capturador interactivo «Botón de activar» + Editores separados Cadera / ADS
  └── Al cerrar ventana → proceso muere (0 bytes/VRAM retenidos)
```

---

### 5.2 Modelo de Datos (`config/model.rs` y `config/share.rs`)

```rust
pub enum ThicknessPreset {
    Delicate, // 1.0 px + contorno sutil 0.75 px (55% alfa)
    Balanced, // 2.0 px (simétrico exacto en pantallas pares) + contorno 0.85 px (65% alfa)
    Defined,  // 3.0 px + contorno 1.0 px (75% alfa)
    Custom(f32),
}

pub enum CrosshairShape {
    Cross,     // Cruz clásica (soporta T-shape)
    DotOnly,   // Solo punto central fino
    Ring,      // Círculo / anillo fino (ideal escopeta/SMG)
    Chevron,   // Flecha ^ (caída de bala / larga distancia)
    DiagonalX, // Cruz diagonal X
    Brackets,  // Corchetes [ ]
    CustomAsset,
}

pub enum TShapeMode { Never, Always, OnlyWhileFiring }
pub enum CenterAlignment { CrispPixelSnap, TrueGeometricCenter }
pub enum AdsAction {
    FineDot,                // Por defecto: cambia a un punto fino configurable en el centro
    Hide,                   // Oculta la mira al apuntar
    SwitchProfile(String),  // Cambia a otro perfil completo
    Disabled,               // Mantiene la mira de cadera
}
```

**Configuración por Perfil (`Profile`):**
- **Mira de Cadera (`hipfire`):** `shape`, `thickness_preset`, `lines` (largo, grosor, gap, color RGBA, opacidad, blur, rotación, T-shape), `dot` (activado, tamaño, color RGBA, forma círculo/cuadrado), `outline` (activado, grosor, opacidad, color, blur), `bloom` (activado, impulso por disparo, tope máximo `max_spread_px`, velocidad de recuperación), `asset` (PNG/SVG, escala, tinte, rotación).
- **Mira al Apuntar / ADS (`ads`):**
  - `trigger`: `HoldRightClick` (por defecto) | `ToggleRightClick`
  - `action`: `AdsAction::FineDot` por defecto
  - `fine_dot`: `{ size_px, color_rgba, opacity, outline_enabled, outline_alpha, shape_circle }` — menú propio para personalizar color y grosor del punto al apuntar.
- **Ubicación y Vinculación:** `monitor_id`, `offset_x`, `offset_y`, `alignment`, `exe_filters: Vec<String>`.

**Configuración Global (`AppConfig`):**
- `start_in_standby: bool` *(por defecto `true`: arranca oculta sin consumir dibujado hasta activar)*
- `auto_show_on_matched_game: bool` *(opcional: muestra la mira automáticamente al abrir un shooter vinculado y la oculta al salir)*
- `activation_hotkey: Option<Binding>` *(tecla o botón capturado por «Botón de activar», p. ej. `F6`, `Insert`, `Mouse4`, `Ctrl+Shift+X`)*
- `cycle_profile_hotkey: Option<Binding>`
- `show_osd_toast: bool` *(mini aviso visual de 1 segundo en esquina/arriba al activar o cambiar perfil)*
- `start_with_windows: bool` *(registro limpio en `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` apuntando a `dashx.exe` para arrancar silencioso en Standby al encender el PC)*

**Alcance de códigos compartibles `DX1:...` *(Decisión tomada por defecto)*:**
- Serializan únicamente configuraciones procedurales (`hipfire` + `ads` + `offset_x/y` + `alignment`), excluyendo `monitor_id` y `exe_filters` locales para evitar códigos rotos o muros enormes de texto.
- Si el perfil usa imagen propia (`CustomAsset`), el botón *Copiar código DX1* se deshabilita con aviso y se comparte exportando el paquete `.dashx` / `.png` / `.svg`.

---

### 5.3 Motor de Renderizado y Centrado Exacto (`renderer/`)

1. **Superficie mínima:** Bounding box dinámico ajustado a la mira (`96×96` a `256×256` px, ~64–256 KB), siempre de dimensiones **pares**.
2. **Centrado exacto:**
   - En `1920×1080`, el centro real es `(960.0, 540.0)`.
   - Grosores pares (`2 px`) cubren `959..961` con simetría matemática al 100%.
   - Grosores impares (`1 px`, `3 px`) en modo `CrispPixelSnap` alinean el trazo a coordenada entera (`+0.5 px`) para evitar desenfoque grisáceo; reversible a `TrueGeometricCenter` o ajustable con `offset_x/y`.
3. **Estética delicada:** Contornos sub-píxel (`0.75–1.0 px`) semitransparentes (`55%–75%` alfa) y `tiny-skia` premultiplicado con conversión RGBA → BGRA *in-place* antes de `UpdateLayeredWindow`.
4. **Assets:** `resvg` para SVG vectoriales nítidos y crate `image` para PNG/WebP. Exportación directa a `.png` y `.svg` vectorial.

---

### 5.4 Bucle del Overlay, Standby, CoD Borderless y Captura de Tecla (`overlay/`)

1. **Máquina de estados del Overlay:**
   - `Standby` (ventana oculta `SW_HIDE`, timer apagado, solo escucha el atajo de activación / cambios de ventana si `auto_show_on_matched_game` está activo).
   - `ActiveIdle` (ventana visible mostrando mira de cadera o punto ADS; timer apagado, **~0% CPU**).
   - `ActiveBloom` (timer de alta precisión ~120 Hz decayendo `bloom_current` con tope `max_spread_px` hasta volver a `ActiveIdle`).
   - *(Mientras `--editor` está abierto y enfocado:)* El `RawInput` global se ignora temporalmente para que los clics en sliders no disparen el *bloom* ni el ADS; las ediciones llegan por Named Pipe y se previsualizan en pantalla y dentro del editor.
2. **Estabilidad sobre Call of Duty / Borderless (`game_watch.rs`):**
   - `SetWinEventHook(EVENT_SYSTEM_FOREGROUND, ..., WINEVENT_OUTOFCONTEXT)` detecta cambios de ventana sin polling.
   - Al enfocarse una ventana (ej. `cod.exe`), se ejecuta `SetWindowPos(hwnd, HWND_TOPMOST, ..., SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE)` inmediatamente **y un re-anclaje único a los 250 ms** para garantizar que quede por encima incluso si CoD reordena ventanas tras un `Alt+Tab`.
   - Si el usuario activa manualmente la mira con el *Botón de activar* o desde el tray, el bloqueo manual evita que un cambio rápido de foco la apague por sorpresa salvo si está en modo estricto.
3. **Captura no-invasiva del «Botón de activar» (`raw_input.rs` / `hotkeys.rs`):**
   - En la UI, hacer clic en **[ Botón de activar: F6 ]** entra en modo escucha: *"Presiona una tecla o botón lateral del ratón... (Esc para cancelar)"*.
   - Al usar `WM_INPUT` pasivo (`RIDEV_INPUTSINK`) para teclas simples o botones laterales del ratón (`Mouse4`/`Mouse5`), **no se bloquea ni secuestra la tecla al juego** y no se usan hooks globales (`WH_KEYBOARD_LL`). Si el usuario elige una combinación con modificador (`Ctrl+Alt+...`), puede usarse `RegisterHotKey` opcionalmente.

---

## 6. Estructura del Editor Descartable (`editor/`)

- **Barra superior:** Selector de perfil, selector rápido de los **3 grosores delicados** (`Fino 1px`, `Medio 2px`, `Marcado 3px`, `Libre`), botón **«Botón de activar»** (captura de tecla), Copiar/Pegar `DX1:...`, Exportar PNG/SVG.
- **Pestañas del Editor (izquierda):**
  1. **Mira de Cadera:** Selector de forma (`Cruz`, `Solo Punto`, `Anillo`, `Chevron ^`, `Cruz X`, `Corchetes [ ]`, `Imagen/SVG`), color de cadera, tamaño/grosor, gap, contorno sutil, rotación, blur, T-shape y *Bloom* (impulso, tope máx., recuperación).
  2. **Mira al Apuntar (ADS):** Interruptor clic derecho (*Mantener* / *Alternar*), modo (*Punto fino* / *Ocultar* / *Desactivado*), **selector de color propio para apuntar**, tamaño del punto fino, opacidad y contorno.
  3. **Activación & Pantalla:** Modo *Standby al iniciar*, *Auto-activar al abrir juego*, *Inicio automático con Windows*, botón **«Botón de activar»**, monitor, centrado (`CrispPixelSnap` / `Geometric`), offset X/Y, lista de `.exe` vinculados y mini aviso OSD.
  4. **Presets:** 10–12 diseños iniciales delicados listos con 1 clic.
- **Vista Previa en vivo (derecha):** Canvas renderizado por `tiny-skia` con fondos intercambiables, lupa de píxel real y prueba interactiva de clic izquierdo (*bloom*) y clic derecho (*punto fino ADS*).

---

## 7. Estructura Propuesta de Archivos

```text
dashx/
├── Cargo.toml
├── build.rs                 # Manifiesto DPI-aware v2 + icono
├── assets/
│   └── presets.json         # Presets curados (incluye Solo Punto, Cruz delicada, CoD Dual)
└── src/
    ├── main.rs              # Dispatch daemon vs --editor, Mutex instancia única, DPI awareness
    ├── config/
    │   ├── model.rs         # HipfireSpec, AdsSpec, CrosshairShape, ThicknessPreset, Binding
    │   ├── persistence.rs   # Guardado atómico en %APPDATA%\DashX
    │   └── share.rs         # Encoder/Decoder DX1:... y exportación PNG/SVG
    ├── renderer/
    │   ├── skia.rs          # Motor tiny-skia (todas las formas), paridad, bloom, BGRA in-place
    │   └── assets.rs        # Carga y rasterización PNG/SVG (resvg)
    ├── ipc/
    │   └── pipe.rs          # Named Pipe daemon <-> --editor
    ├── overlay/
    │   ├── win32_window.rs  # Layered window click-through, Z-order guard, mini OSD toast
    │   ├── raw_input.rs     # WM_INPUT pasivo (LMB bloom, RMB punto ADS, tecla/botón activar)
    │   ├── game_watch.rs    # SetWinEventHook + re-anclaje 250ms para CoD/Borderless
    │   └── tray.rs          # Icono y menú en bandeja del sistema
    └── editor/
        ├── app.rs           # UI eframe/egui (pestañas Cadera, ADS, Activación, Presets)
        └── preview.rs       # Vista previa tiny-skia + simulador clic izq/der
```

---

## 8. Decisiones Dejadas al Implementador

- Versiones exactas de crates (`windows`, `tiny-skia`, `resvg`, `eframe`, `serde`, `flate2`, `base64`) manteniendo binario compacto.
- Implementación del blur separable rápido sobre `Pixmap`.
- Diseño de los 10–12 presets curados iniciales e iconos embebidos del tray.
- Lógica del debounce del re-anclaje Z-order (250 ms) usando el mismo timer Win32 sin crear hilos extra.
