# DashX

Overlay de miras ultra-ligero para Windows escrito en Rust nativo (`~4-8 MB` de RAM jugando, `0%` GPU en reposo), diseñado como alternativa rápida y minimalista a Crosshair X.

## Características principales

- **Arquitectura de dos procesos en un solo `.exe`:**
  - `dashx.exe` ejecuta el daemon nativo Win32 (`UpdateLayeredWindow` + `tiny-skia` bajo demanda).
  - El editor (`--editor`) corre en `egui` como subproceso temporal que libera el 100% de su memoria al cerrarse.
- **3 grosores delicados + ajuste libre:** Fino (`1 px`), Medio (`2 px` simétrico exacto), Marcado (`3 px`) y modo personalizado.
- **Centrado exacto DPI-aware (`PerMonitorV2`):** `CrispPixelSnap` para evitar borrosidad en trazos impares y ajuste fino X/Y por perfil.
- **Mira Dual Automática (Cadera / Apuntar):** Al mantener o alternar clic derecho cambia automáticamente a un punto fino central con su propio color, tamaño y contorno configurables.
- **Formas:** Cruz clásica (con T-Shape nunca/siempre/al disparar), Solo Punto, Anillo, Chevron (`^`), Cruz diagonal (`X`), Corchetes (`[ ]`) e imágenes/SVG propios (`resvg`).
- **Standby, Botón de activar e Inicio automático:** Arranca en Standby sin estorbar, captura cualquier tecla o `Mouse4`/`Mouse5` vía `WM_INPUT` pasivo (sin bloquear teclas del juego ni usar hooks), detecta juegos en primer plano y soporta inicio automático con Windows (`--standby`).
- **Compatible con Call of Duty y juegos Borderless:** Re-anclaje `HWND_TOPMOST` escalonado tras `Alt+Tab`, cero inyección DLL y cero hooks intrusivos.
- **Compartir y exportar:** Códigos portables `DX1:...` y exportación a `.png` y `.svg` vectorial.

## Uso

1. Descarga `dashx.exe` desde [Releases](../../releases/latest).
2. Ejecútalo para abrir el editor y configurar tu mira de cadera, tu punto fino al apuntar (ADS) y tu **Botón de activar** (por defecto `F6`).
3. Haz clic en **Guardar y Minimizar** para dejarlo en la bandeja del sistema listo para jugar.

## Compilar desde código fuente

```powershell
cargo build --release
```
