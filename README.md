<p align="center">
  <img src="assets/cishot-logo.svg" width="84" height="84" alt="Cishot logo">
</p>

<h1 align="center">Cishot</h1>

<p align="center">
  Lightweight Windows screenshot and annotation utility written in Rust with zero external crates.
</p>

<p align="center">
  <a href="https://github.com/Rodiala/cishoot/releases/latest">
    <img src="https://img.shields.io/github/v/release/Rodiala/cishoot?color=D9462B&label=release" alt="Latest release">
  </a>
  <img src="https://img.shields.io/badge/platform-Windows-1E1E26" alt="Windows">
  <img src="https://img.shields.io/badge/dependencies-0_crates-31313E" alt="Zero crates">
  <a href="LICENSE">
    <img src="https://img.shields.io/badge/license-GPL--3.0-34D399" alt="GPL-3.0 license">
  </a>
</p>

---

## Preview

<p align="center">
  <img src="docs/images/capture-toolbar.png" width="760" alt="Cishot capture selection overlay showing Blur, Instruction, Arrow, Text, and toolbar controls">
</p>

| Multi-shot strip (`A`–`Z`) | Combined sheet layout |
| :---: | :---: |
| <img src="docs/images/shot-set.png" alt="Floating Shot set strip with One image and Files copy modes"> | <img src="docs/images/combined-sheet.png" alt="DPI-normalized combined screenshot sheet"> |

| Instruction tip handles (overlay only) | Movable outlined text |
| :---: | :---: |
| <img src="docs/images/instruction-handles.png" alt="Instruction arrow-tip grab handles shown in overlay and omitted on export"> | <img src="docs/images/annotations-text.png" alt="Outlined Geist text annotations, edit caret, arrow, and rectangle"> |

| Keycap hover tooltips | Preferences & built-in updates |
| :---: | :---: |
| <img src="docs/images/tooltips.png" alt="Toolbar hover tooltips with keyboard shortcut keycaps"> | <img src="docs/images/preferences.png" width="440" alt="Cishot Preferences with Auto-close shot set and What's new update panel"> |

## Features

- **Multi-monitor capture:** Native physical pixels (`Per-Monitor DPI Aware v2`) across all displays, with optional mouse cursor capture and remembered selection area.
- **Smart file numbering:** Detects the active `<prefix>_<number>` pattern in your save folder (e.g., `Screenshot_1155.png` → `Screenshot_1156.png`; `ss_1.png` → `ss_2.png`), preserving zero-padding and falling back to `Screenshot.png`.
- **Annotation toolbar:**
  - **Pen, Line, Arrow, Rectangle, Marker** with color palette, **Undo**, and per-tool size control (`- N +`, mouse wheel, or `Ctrl +/-`).
  - **Blur:** Irreversible outer-ring mosaic or solid fill to redact sensitive details before copy or save.
  - **Instruction:** Drag out an arrow to place a numbered callout (`1`–`99`) with a high-contrast comment bubble. Defaults to a larger `40px` size and scales with `- N +`, mouse wheel, or `Ctrl +/-` (`24–72px`, including live resize while editing). An overlay-only circular handle appears immediately at the arrow tip and is never exported. Clicking once without dragging skips creating an instruction.
  - **Text:** Background-free Geist text with contrast outline. Press `Enter` to commit, drag to move, or double-click existing text to edit in place.
- **Multi-screenshot sets (Shot set):** Click **Add to set** (`+`) to collect shots `A`–`Z` in a floating Obsidian Dark strip. Copy or save as **Files** (`CF_HDROP` album for Telegram, Discord, or WhatsApp) or join into **One image** (`Auto`, `Vertical`, or `Horizontal`, DPI-normalized). Optionally auto-close the set after copy or save.
- **In-app GitHub updates:** Check for updates directly in **Preferences**, view concise **What's new** notes without leaving the dialog, monitor download progress, and install silently with automatic relaunch that reopens **Preferences** with a 5-second update confirmation toast over the **Update** button.
- **Reliable clipboard & direct save:** Encodes `CF_DIB` and `PNG` before opening the clipboard, retries on contention, and verifies `GetClipboardSequenceNumber()`. `Ctrl+S` writes immediately in lossless `PNG`, `BMP`, or max-quality `JPEG`.
- **Global hotkey & optional admin mode:** Configurable shortcut via low-level keyboard hook + `RegisterHotKey`. Keep **Prioritize screenshot** off for standard privileges, or enable it to capture Task Manager and elevated windows.
- **Zero external dependencies:** Pure Win32 and GDI+ bindings compiled with `opt-level = "z"`, LTO, and stripped symbols.

## Shortcuts

Configure global and toolbar shortcuts under **Preferences → Shortcuts** (opens automatically on first install).

| Input | Default | Action |
| --- | --- | --- |
| Capture screenshot | `F1` | Start single-shot capture |
| Multi-screenshot | *off / empty* | Start multi-shot capture (`Enter` adds to Shot set) |
| Copy | `Ctrl+C` (or `Enter`) | Copy selection to clipboard |
| Save | `Ctrl+S` | Save selection to folder |
| All other toolbar buttons | *empty (configurable)* | Add to set, Close, Pen, Blur, Instruction, Line, Arrow, Rectangle, Marker, Text, Color, Undo, Size −/+, Mosaic blur, Solid fill |
| Select all | `Ctrl+A` | Select entire virtual screen |
| Active tool size | `Mouse wheel` | Adjust active tool size |
| Edit text/comment | `Double-click` | Edit existing text or instruction comment |
| Emergency cancel | `Esc` / `Right-click` | Cancel capture or close picker |

## Install

Download `Cishot-Setup-0.2.8.exe` from [Releases](https://github.com/Rodiala/cishoot/releases/latest) and run the installer.

## Build from Source

Requires Rust on Windows:

```powershell
cargo build --release
.\target\release\cishot.exe
```

Verify with clippy, unit tests, and the built-in self-test:

```powershell
cargo clippy --all-targets -- -D warnings
cargo test
.\target\release\cishot.exe --selftest
```

Build the installer (requires [Inno Setup 6](https://jrsoftware.org/isinfo.php)):

```powershell
ISCC.exe installer\cishot.iss
```

## Notes

- Release highlights live in [CHANGELOG.md](CHANGELOG.md) and populate both GitHub Releases and the Preferences **What's new** card.
- Bundled `Geist` font files in `assets/fonts/` are licensed under the SIL Open Font License ([OFL.txt](assets/fonts/OFL.txt)).

## License

Copyright (C) 2026 Rodiala. Licensed under the [GNU GPL v3.0](LICENSE).
