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
</p>

---

## Preview

<p align="center">
  <img src="docs/images/capture-toolbar.png" width="760" alt="Cishot capture selection overlay showing the edit toolbar, action bar, and annotations">
</p>

| Outlined & movable text | Keycap hover tooltips |
| :---: | :---: |
| <img src="docs/images/annotations-text.png" alt="Outlined Geist text annotations, edit caret, arrow, and rectangle"> | <img src="docs/images/tooltips.png" alt="Toolbar hover tooltips with keyboard shortcut keycaps"> |

<p align="center">
  <img src="docs/images/preferences.png" width="540" alt="Cishot Preferences window">
</p>

## Features

- **Continue where your screenshot folder left off:** Detects the active `<prefix>_<number>` pattern among image files in your save folder (for example, `Screenshot_1155.png` continues to `Screenshot_1156.png`; `ss_1.png` continues to `ss_2.png`, `ss_3.png`), preserving zero-padding when used and falling back to `Screenshot.png` in an empty folder.
- **Multi-monitor capture:** Native physical pixels (`Per-Monitor DPI Aware v2`) across all displays.
- **Annotation toolbar:** Pen, Blur (irreversible outer-ring mosaic or solid fill), Instruction (numbered badges with optional pointer arrows and comment bubbles), Line, Arrow, Rectangle, Marker, Text, color palette, Undo, and per-tool size control (`- N +`).
- **Multi-screenshot sets (Strip):** Click **Add to set** (`+`) to collect shots `A`–`Z` in a floating Obsidian Dark strip, then **Copy all** or **Save** as an **Album** (`CF_HDROP` file list for Telegram/Discord/WhatsApp) or joined into **One image** with DPI-normalized `Screenshot A`, `B`, ... layout.
- **Movable outlined text:** Background-free Geist text with contrast outline; press `Enter` to commit, then drag to reposition.
- **Reliable clipboard:** Encodes `CF_DIB` and `PNG` before opening the clipboard, retries on contention, and checks `GetClipboardSequenceNumber()`.
- **Direct save:** `Ctrl+S` writes immediately to `Pictures\Cishot` (or a custom folder) in lossless `PNG`, `BMP`, or quality-100 `JPEG`.
- **Global hotkey:** Configurable via a low-level keyboard hook + `RegisterHotKey`.
- **Optional admin mode:** Leave **Prioritize screenshot** off for standard privileges; turn it on to elevate Cishot for Task Manager, admin windows, and open Preferences.
- **Zero external dependencies:** Pure Win32 and GDI+ bindings compiled with `opt-level = "z"`, LTO, and stripped symbols.

## Shortcuts

| Key | Action |
| --- | --- |
| `F1` (configurable) | Start capture |
| `Ctrl+A` | Select entire virtual screen |
| `Ctrl+C` / `Enter` | Copy selection to clipboard |
| `Ctrl+S` | Save selection to folder |
| `Ctrl+Z` | Undo last annotation |
| `Esc` | Cancel capture or close picker |

## Install

Download `Cishot-Setup-0.2.3.exe` from [Releases](https://github.com/Rodiala/cishoot/releases/latest) and run the installer.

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

- Bundled `Geist` font files in `assets/fonts/` are licensed under the SIL Open Font License ([OFL.txt](assets/fonts/OFL.txt)).
