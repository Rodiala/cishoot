# Cishoot Design System

Shared visual language for Cishoot's native Win32 GDI+ surfaces (capture overlay tooltips, toolbar controls, and Preferences window).

## 1. Visual Theme and Atmosphere
- **Product:** Lightweight Windows screenshot and quick-annotation utility for fast daily capture, markup, and paste.
- **Character:** Quiet, exact, hardware-like.
- **World:** Camera viewfinder and darkroom precision instrument — obsidian graphite surfaces, crisp white reticles, tactile mechanical keycaps.
- **Density:** Compact desktop utility. No marketing copy, status pills, or dead chrome.
- **Dials:** `ENERGY: Low (2/10)` · `RHYTHM: Tight 4px grid` · `MOTION: Crisp, no bounce`.

## 2. Color Palette and Roles
Single neutral obsidian-graphite ramp derived from the Cishoot viewfinder mark and overlay hover tooltips.

| Token | Hex | Role |
| --- | --- | --- |
| `canvas` | `#0B0B0F` | Window background and deepest inset canvas |
| `surface-1` | `#1E1E26` | Grouped section panels and hover tooltip pills |
| `surface-2` | `#272731` | Inset controls (path well, hotkey well, segmented track) |
| `surface-keycap` | `#31313E` | Keycap badges and active segmented item fill |
| `surface-hover` | `#353544` | Row hover wash and secondary button hover |
| `hairline` | `#383847` | Outer panel borders and structural dividers |
| `hairline-row` | `#2B2B38` | Subtle horizontal divider between rows inside a group |
| `hairline-strong` | `#4A4A5B` | Control borders and tooltip frame |
| `hairline-keycap` | `#5B5B6E` | Tactile keycap border |
| `ink-primary` | `#F5F5F7` | Headings, active labels, keycap text |
| `ink-secondary` | `#B6B6C2` | Unselected controls, secondary metadata, subtitles |
| `ink-muted` | `#9494A3` | Hints, version label, disabled text |
| `accent` | `#3B82F6` | Active toggle track, hotkey recording ring, logo focal dot |
| `primary-btn-bg` | `#F4F4F6` | Primary `Save` button background (high-contrast off-white) |
| `primary-btn-ink` | `#111114` | Primary `Save` button text |
| `toggle-off` | `#454554` | Inactive toggle track |

- Contrast: `ink-primary` on `surface-1` (`15.2:1`), `primary-btn-ink` on `primary-btn-bg` (`>16:1`), `ink-secondary` on `surface-1` (`8.2:1`), `ink-muted` on `surface-1`/`surface-2` (`5.5:1` / `4.9:1`).
- No hue gradients, glows, colored shadows, or bright link-blue prose.

## 3. Typography Rules
- **Font family:** Embedded `Geist` (`Geist-Regular.ttf`, `Geist-Bold.ttf`). Cached once per window — never re-created per draw call.
- **Rendering:** Physical-pixel coordinates (no `GdipScaleWorldTransform` distortion) with `TextRenderingHintAntiAliasGridFit` (`3`) so glyphs stay sharp across 100%–200% DPI and rotated portrait monitors without ClearType color fringes.
- **Case:** Sentence case everywhere. No ALL-CAPS tracked section labels.

| Role | Size (96 DPI logical) | Weight | Usage |
| --- | --- | --- | --- |
| `window-title` | `18 px` | Bold | `Cishoot` header title |
| `label` | `13 px` | Regular | Row labels, button text, path text |
| `control-bold` | `12.5 px` | Bold | Active format tab, primary action, keycap labels |
| `section` | `12 px` | Bold | Sentence-case group headers (`Behavior`, `Capture shortcut`, `Output`) |
| `meta` | `11.5 px` | Regular | Subtitle, next-file preview, footer keyboard hint, version tag |

## 4. Component Stylings
- **Grouped Panel (`surface-1`):** `10 px` radius, `1 px` `hairline` border, faint top rim sheen (`#FFFFFF` at 7% alpha), internal `hairline-row` dividers inset `16 px` left/right.
- **Toggle Switch:** `38×20 px` pill, `16×16 px` white knob (`2 px` inset), smooth linear slide animation (`toggle-off` → `accent`).
- **Tactile Keycaps:** `24–26 px` height, `5–6 px` radius, `surface-keycap` fill, `hairline-keycap` border, `1 px` dark bottom lip (`#0A0A0D`), subtle top sheen. Used consistently in both overlay hover tooltips and the shortcut recorder (`F1`, `Ctrl`, `Shift`, `S`).
- **Buttons:** Consistent `32–34 px` height and `7 px` radius. Secondary buttons (`Reset`, `Browse`, `Cancel`) use `surface-2` + `hairline-strong`. Primary button (`Save`) uses off-white `primary-btn-bg` + dark `primary-btn-ink`.
- **Segmented Control:** Inset `surface-2` well (`7 px` radius, `3 px` padding) holding `PNG` / `JPEG` / `BMP` (`5 px` radius). Active segment uses `surface-keycap` + `hairline-keycap` + `ink-primary` (no loud solid blue block).

## 5. Layout Principles
- Single compact window (`540×580` logical at 96 DPI, scaled to integer physical pixels). No dead sidebar navigation.
- Strict `4 px` spacing grid: `24 px` outer page margin, `16 px` panel horizontal inset, `8 px` control gaps, `16–20 px` gaps between sections.
- Single vertical alignment rails: left content edge `x = 40`, right control edge `x = 500` across every panel, toggle, button, segmented control, and footer CTA.

## 6. Depth and Elevation
- Dark surfaces rely on tonal steps (`#0B0B0F` → `#1E1E26` → `#272731` → `#31313E`) and crisp `1 px` hairline borders rather than heavy shadows.
- Floating overlay tooltips over arbitrary screenshots add a soft layered neutral shadow (`#000000` at 6% / 12% / 16%).

## 7. Do's and Don'ts
- **Do** match keycaps and obsidian surfaces between the overlay tooltips and Preferences.
- **Do** keep labels factual and short (`Browse`, `Next file: Screenshot_1155.png`).
- **Do** align every right-edge control to the same vertical rail.
- **Don't** add dead/decorative sidebar links or mismatched page titles (`Home`).
- **Don't** add marketing pills (`MAX QUALITY`, `PRO`, `New`).
- **Don't** render `Segoe UI` or scaled world transforms when embedded `Geist` is available.
- **Don't** use ALL-CAPS tracked headers or link-blue body captions.

## 8. Responsive Behavior
- Fixed desktop dialog (`540×580` logical), centered on the active/primary monitor via `AdjustWindowRectExForDpi` and clamped inside screen bounds.
- Scales cleanly via `GetDpiForWindow` / `GetDpiForSystem` in integer physical pixels (verified at `125%` / `120 DPI` and compatible with portrait monitors).

## 9. Agent Prompt Guide
When extending Cishoot UI:
1. Read `tools/cishoot-rs/DESIGN.md` first.
2. Reuse `crate::capture::create_geist_font` and `crate::capture::create_typographic_format` — cache handles in window state and delete in `WM_DESTROY`.
3. Render text with `TextRenderingHintAntiAliasGridFit` (`3`) at integer physical pixel coordinates.
4. Keep chrome neutral obsidian; reserve `#3B82F6` for active toggles and recording focus rings. The app icon uses the standalone Monolith mark (`#D9462B` vermilion tile, `#F5F2EA` cream L-step, `#141418` obsidian square).
5. Verify changes visually by rendering a `--selftest` preview PNG at `1.25×` DPI and inspecting it before installing.
