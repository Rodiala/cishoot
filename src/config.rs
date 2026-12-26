use std::cmp::Reverse;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use crate::win32::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SaveFormat {
    Png,
    Jpeg,
    Bmp,
}

impl SaveFormat {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Bmp => "bmp",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => Self::Jpeg,
            "bmp" => Self::Bmp,
            _ => Self::Png,
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Bmp => "bmp",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SheetLayout {
    Auto,
    Vertical,
    Horizontal,
}

impl SheetLayout {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Vertical => "vertical",
            Self::Horizontal => "horizontal",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "vertical" | "stack" => Self::Vertical,
            "horizontal" | "row" => Self::Horizontal,
            _ => Self::Auto,
        }
    }
}

pub const DEFAULT_TEXT_SIZE: u32 = 28;
pub const MIN_TEXT_SIZE: u32 = 12;
pub const MAX_TEXT_SIZE: u32 = 96;

pub const DEFAULT_STROKE_SIZE: u32 = 6;
pub const MIN_STROKE_SIZE: u32 = 2;
pub const MAX_STROKE_SIZE: u32 = 24;

pub const DEFAULT_MARKER_SIZE: u32 = 28;
pub const MIN_MARKER_SIZE: u32 = 12;
pub const MAX_MARKER_SIZE: u32 = 64;

pub const DEFAULT_INSTRUCTION_SIZE: u32 = 40;
pub const MIN_INSTRUCTION_SIZE: u32 = 24;
pub const MAX_INSTRUCTION_SIZE: u32 = 72;

const MOD_MASK: u32 = MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Hotkey {
    pub mods: u32, // Win32 MOD_* without MOD_NOREPEAT
    pub vk: u32,
}

impl Hotkey {
    pub const fn new(mods: u32, vk: u32) -> Self {
        Self { mods: mods & MOD_MASK, vk }
    }

    pub const fn is_valid(self) -> bool {
        self.vk > 0 && self.vk < 256
    }

    pub const fn matches(self, mods: u32, vk: u32) -> bool {
        self.is_valid() && self.vk == vk && (self.mods & MOD_MASK) == (mods & MOD_MASK)
    }

    pub fn to_ini(self) -> String {
        format!("{}:{}", self.mods & MOD_MASK, self.vk)
    }

    pub fn from_ini(s: &str) -> Option<Self> {
        let s = s.trim();
        if s.is_empty() {
            return None;
        }
        let (m, v) = s.split_once(':')?;
        let mods = m.trim().parse::<u32>().ok()? & MOD_MASK;
        let vk = v.trim().parse::<u32>().ok()?;
        let hk = Self::new(mods, vk);
        hk.is_valid().then_some(hk)
    }
}

pub const TOOLBAR_ACTION_COUNT: usize = 18;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToolbarAction {
    Copy,
    Save,
    AddToSet,
    Close,
    Pen,
    Blur,
    Instruction,
    Line,
    Arrow,
    Rect,
    Marker,
    Text,
    Color,
    Undo,
    TextDec,
    TextInc,
    BlurMosaic,
    BlurSolid,
}

impl ToolbarAction {
    pub const ALL: [Self; TOOLBAR_ACTION_COUNT] = [
        Self::Copy,
        Self::Save,
        Self::AddToSet,
        Self::Close,
        Self::Pen,
        Self::Blur,
        Self::Instruction,
        Self::Line,
        Self::Arrow,
        Self::Rect,
        Self::Marker,
        Self::Text,
        Self::Color,
        Self::Undo,
        Self::TextDec,
        Self::TextInc,
        Self::BlurMosaic,
        Self::BlurSolid,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::Copy => 0,
            Self::Save => 1,
            Self::AddToSet => 2,
            Self::Close => 3,
            Self::Pen => 4,
            Self::Blur => 5,
            Self::Instruction => 6,
            Self::Line => 7,
            Self::Arrow => 8,
            Self::Rect => 9,
            Self::Marker => 10,
            Self::Text => 11,
            Self::Color => 12,
            Self::Undo => 13,
            Self::TextDec => 14,
            Self::TextInc => 15,
            Self::BlurMosaic => 16,
            Self::BlurSolid => 17,
        }
    }

    pub const fn config_key(self) -> &'static str {
        match self {
            Self::Copy => "tb_copy",
            Self::Save => "tb_save",
            Self::AddToSet => "tb_add_to_set",
            Self::Close => "tb_close",
            Self::Pen => "tb_pen",
            Self::Blur => "tb_blur",
            Self::Instruction => "tb_instruction",
            Self::Line => "tb_line",
            Self::Arrow => "tb_arrow",
            Self::Rect => "tb_rect",
            Self::Marker => "tb_marker",
            Self::Text => "tb_text",
            Self::Color => "tb_color",
            Self::Undo => "tb_undo",
            Self::TextDec => "tb_size_dec",
            Self::TextInc => "tb_size_inc",
            Self::BlurMosaic => "tb_blur_mosaic",
            Self::BlurSolid => "tb_blur_solid",
        }
    }

    pub fn from_config_key(k: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.config_key() == k)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Copy => "Copy",
            Self::Save => "Save",
            Self::AddToSet => "Add to set",
            Self::Close => "Close",
            Self::Pen => "Pen",
            Self::Blur => "Blur",
            Self::Instruction => "Instruction",
            Self::Line => "Line",
            Self::Arrow => "Arrow",
            Self::Rect => "Rectangle",
            Self::Marker => "Marker",
            Self::Text => "Text",
            Self::Color => "Color",
            Self::Undo => "Undo",
            Self::TextDec => "Size −",
            Self::TextInc => "Size +",
            Self::BlurMosaic => "Mosaic blur",
            Self::BlurSolid => "Solid fill",
        }
    }

    pub const fn default_hotkey(self) -> Option<Hotkey> {
        match self {
            Self::Copy => Some(Hotkey::new(MOD_CONTROL, VK_C as u32)),
            Self::Save => Some(Hotkey::new(MOD_CONTROL, VK_S)),
            _ => None,
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ToolbarShortcuts(pub [Option<Hotkey>; TOOLBAR_ACTION_COUNT]);

impl Default for ToolbarShortcuts {
    fn default() -> Self {
        let mut slots = [None; TOOLBAR_ACTION_COUNT];
        for action in ToolbarAction::ALL {
            slots[action.index()] = action.default_hotkey();
        }
        Self(slots)
    }
}

impl ToolbarShortcuts {
    pub fn get(&self, action: ToolbarAction) -> Option<Hotkey> {
        self.0[action.index()]
    }

    pub fn set(&mut self, action: ToolbarAction, hk: Option<Hotkey>) {
        self.0[action.index()] = hk.filter(|h| h.is_valid());
    }

    pub fn clear_conflicts(&mut self, target: ToolbarAction, hk: Hotkey) -> Option<ToolbarAction> {
        if !hk.is_valid() {
            return None;
        }
        for action in ToolbarAction::ALL {
            if action != target && self.0[action.index()].is_some_and(|cur| cur.matches(hk.mods, hk.vk)) {
                self.0[action.index()] = None;
                return Some(action);
            }
        }
        None
    }

    pub fn find_match(&self, mods: u32, vk: u32) -> Option<ToolbarAction> {
        let m = mods & MOD_MASK;
        ToolbarAction::ALL
            .into_iter()
            .find(|&a| self.0[a.index()].is_some_and(|hk| hk.matches(m, vk)))
    }

    pub fn reset_defaults(&mut self) {
        *self = Self::default();
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub hotkey_enabled: bool,
    pub hotkey_mods: u32, // Win32 MOD_* without MOD_NOREPEAT
    pub hotkey_vk: u32,
    pub multi_hotkey_enabled: bool,
    pub multi_hotkey_mods: u32,
    pub multi_hotkey_vk: u32,
    pub scroll_hotkey_enabled: bool,
    pub scroll_hotkey_mods: u32,
    pub scroll_hotkey_vk: u32,
    pub toolbar_shortcuts: ToolbarShortcuts,
    pub show_notifications: bool,
    pub keep_selection: bool,
    pub capture_cursor: bool,
    pub prioritize_screenshot: bool,
    pub last_sel: Option<RECT>,
    pub auto_close_shot_set: bool,
    pub sheet_layout: SheetLayout,
    pub save_format: SaveFormat,
    pub jpeg_quality: u8, // 1..=100
    pub save_dir: String,
    pub draw_color: u32,
    pub text_size: u32,
    pub stroke_size: u32,
    pub marker_size: u32,
    pub instruction_size: u32,
    pub pending_update_from: Option<String>,
}

pub fn default_save_dir() -> String {
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        let p = PathBuf::from(profile).join("Pictures").join("Cishot");
        return p.to_string_lossy().to_string();
    }
    String::new()
}

const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "bmp", "webp"];

struct PrefixStats {
    count: usize,
    max_idx: u64,
    display_prefix: String,
    pad_width: usize,
}

fn parse_numbered_stem(stem: &str) -> Option<(&str, &str, u64)> {
    let (prefix, digits) = stem.rsplit_once('_')?;
    if prefix.is_empty()
        || prefix.bytes().all(|b| b.is_ascii_digit())
        || digits.is_empty()
        || digits.len() > 9
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let idx = digits.parse::<u64>().ok()?;
    Some((prefix, digits, idx))
}

fn next_name_from_stems(stems: &[String], ext: &str) -> String {
    let mut found_screenshot_base = false;
    let mut groups: HashMap<String, PrefixStats> = HashMap::new();

    for stem in stems {
        if stem.eq_ignore_ascii_case("screenshot") {
            found_screenshot_base = true;
            continue;
        }
        let Some((prefix, digits, idx)) = parse_numbered_stem(stem) else { continue };
        let key = prefix.to_ascii_lowercase();
        let pad_width = if digits.len() > 1 && digits.starts_with('0') { digits.len() } else { 0 };
        groups
            .entry(key)
            .and_modify(|s| {
                s.count += 1;
                if idx > s.max_idx {
                    s.max_idx = idx;
                    s.display_prefix = prefix.to_string();
                    s.pad_width = pad_width;
                }
            })
            .or_insert_with(|| PrefixStats {
                count: 1,
                max_idx: idx,
                display_prefix: prefix.to_string(),
                pad_width,
            });
    }

    if let Some((_, best)) = groups.into_iter().max_by_key(|(key, s)| {
        (s.count, key == "screenshot", s.max_idx, Reverse(key.clone()))
    }) {
        let next = best.max_idx.saturating_add(1);
        return if best.pad_width > 0 {
            format!("{}_{:0width$}.{}", best.display_prefix, next, ext, width = best.pad_width)
        } else {
            format!("{}_{}.{}", best.display_prefix, next, ext)
        };
    }

    if found_screenshot_base {
        format!("Screenshot_1.{}", ext)
    } else {
        format!("Screenshot.{}", ext)
    }
}

/// Picks the next sequential image filename by matching the dominant `<prefix>_<number>`
/// pattern in `dir` (for example `ss_1.png` -> `ss_2.png`), falling back to `Screenshot.<ext>`.
pub fn next_screenshot_name(dir: &str, ext: &str) -> String {
    let mut stems = Vec::new();
    if !dir.is_empty() {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let is_img = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| IMAGE_EXTS.iter().any(|ok| e.eq_ignore_ascii_case(ok)))
                    .unwrap_or(false);
                if !is_img {
                    continue;
                }
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    stems.push(stem.to_string());
                }
            }
        }
    }
    next_name_from_stems(&stems, ext)
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey_enabled: true,
            hotkey_mods: 0,
            hotkey_vk: VK_F1,
            multi_hotkey_enabled: false,
            multi_hotkey_mods: 0,
            multi_hotkey_vk: 0,
            scroll_hotkey_enabled: false,
            scroll_hotkey_mods: 0,
            scroll_hotkey_vk: 0,
            toolbar_shortcuts: ToolbarShortcuts::default(),
            show_notifications: true,
            keep_selection: false,
            capture_cursor: false,
            prioritize_screenshot: false,
            auto_close_shot_set: false,
            sheet_layout: SheetLayout::Auto,
            last_sel: None,
            save_format: SaveFormat::Png,
            jpeg_quality: 100,
            save_dir: default_save_dir(),
            draw_color: 0xFFFF_3B30,
            text_size: DEFAULT_TEXT_SIZE,
            stroke_size: DEFAULT_STROKE_SIZE,
            marker_size: DEFAULT_MARKER_SIZE,
            instruction_size: DEFAULT_INSTRUCTION_SIZE,
            pending_update_from: None,
        }
    }
}

pub fn config_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("cishot").join("config.ini"))
}

fn legacy_config_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("cishoot").join("config.ini"))
}

pub fn has_existing_config() -> bool {
    config_path().is_some_and(|p| p.exists()) || legacy_config_path().is_some_and(|p| p.exists())
}

fn parse_bool(s: &str, default: bool) -> bool {
    match s.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => true,
        "0" | "false" | "no" | "off" => false,
        _ => default,
    }
}

fn parse_rect(s: &str) -> Option<RECT> {
    let parts: Vec<&str> = s.split(',').collect();
    if parts.len() != 4 {
        return None;
    }
    let l = parts[0].trim().parse::<i32>().ok()?;
    let t = parts[1].trim().parse::<i32>().ok()?;
    let r = parts[2].trim().parse::<i32>().ok()?;
    let b = parts[3].trim().parse::<i32>().ok()?;
    if r <= l || b <= t {
        return None;
    }
    Some(RECT::new(l, t, r, b))
}

fn parse_config_str(text: &str) -> Config {
    let mut cfg = Config::default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let k = k.trim();
        let v = v.trim();
        match k {
            // Legacy preset key compatibility
            "hotkey" => match v {
                "PrintScreen" => {
                    cfg.hotkey_mods = 0;
                    cfg.hotkey_vk = VK_SNAPSHOT;
                }
                "Ctrl+Shift+S" => {
                    cfg.hotkey_mods = MOD_CONTROL | MOD_SHIFT;
                    cfg.hotkey_vk = VK_S;
                }
                _ => {
                    cfg.hotkey_mods = 0;
                    cfg.hotkey_vk = VK_F1;
                }
            },
            "hotkey_enabled" => cfg.hotkey_enabled = parse_bool(v, true),
            "hotkey_mods" => {
                if let Ok(m) = v.parse::<u32>() {
                    cfg.hotkey_mods = m & MOD_MASK;
                }
            }
            "hotkey_vk" => {
                if let Ok(vk) = v.parse::<u32>() {
                    if vk > 0 && vk < 256 {
                        cfg.hotkey_vk = vk;
                    }
                }
            }
            "multi_hotkey_enabled" => cfg.multi_hotkey_enabled = parse_bool(v, false),
            "multi_hotkey_mods" => {
                if let Ok(m) = v.parse::<u32>() {
                    cfg.multi_hotkey_mods = m & MOD_MASK;
                }
            }
            "multi_hotkey_vk" => {
                if let Ok(vk) = v.parse::<u32>() {
                    if vk < 256 {
                        cfg.multi_hotkey_vk = vk;
                    }
                }
            }
            "scroll_hotkey_enabled" => cfg.scroll_hotkey_enabled = parse_bool(v, false),
            "scroll_hotkey_mods" => {
                if let Ok(m) = v.parse::<u32>() {
                    cfg.scroll_hotkey_mods = m & MOD_MASK;
                }
            }
            "scroll_hotkey_vk" => {
                if let Ok(vk) = v.parse::<u32>() {
                    if vk < 256 {
                        cfg.scroll_hotkey_vk = vk;
                    }
                }
            }
            "show_notifications" => cfg.show_notifications = parse_bool(v, true),
            "keep_selection" => cfg.keep_selection = parse_bool(v, false),
            "capture_cursor" => cfg.capture_cursor = parse_bool(v, false),
            "prioritize_screenshot" => cfg.prioritize_screenshot = parse_bool(v, false),
            "auto_close_shot_set" => cfg.auto_close_shot_set = parse_bool(v, false),
            "sheet_layout" => cfg.sheet_layout = SheetLayout::from_str(v),
            "last_sel" => cfg.last_sel = parse_rect(v),
            "save_format" => cfg.save_format = SaveFormat::from_str(v),
            "jpeg_quality" => {
                if let Ok(q) = v.parse::<u8>() {
                    cfg.jpeg_quality = q.clamp(1, 100);
                }
            }
            "save_dir" => {
                if !v.is_empty() {
                    cfg.save_dir = v.to_string();
                }
            }
            "draw_color" => {
                let parsed = if let Some(hex) = v.strip_prefix("0x").or_else(|| v.strip_prefix("0X")) {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    v.parse::<u32>().ok()
                };
                if let Some(c) = parsed {
                    cfg.draw_color = c | 0xFF00_0000;
                }
            }
            "text_size" => {
                if let Ok(sz) = v.parse::<u32>() {
                    cfg.text_size = sz.clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE);
                }
            }
            "stroke_size" => {
                if let Ok(sz) = v.parse::<u32>() {
                    cfg.stroke_size = sz.clamp(MIN_STROKE_SIZE, MAX_STROKE_SIZE);
                }
            }
            "marker_size" => {
                if let Ok(sz) = v.parse::<u32>() {
                    cfg.marker_size = sz.clamp(MIN_MARKER_SIZE, MAX_MARKER_SIZE);
                }
            }
            "instruction_size" => {
                if let Ok(sz) = v.parse::<u32>() {
                    cfg.instruction_size = sz.clamp(MIN_INSTRUCTION_SIZE, MAX_INSTRUCTION_SIZE);
                }
            }
            "pending_update_from" if !v.is_empty() => {
                cfg.pending_update_from = Some(v.to_string());
            }
            other => {
                if let Some(action) = ToolbarAction::from_config_key(other) {
                    cfg.toolbar_shortcuts.set(action, Hotkey::from_ini(v));
                }
            }
        }
    }
    cfg
}

fn serialize_config(cfg: &Config) -> String {
    let last_sel_line = match cfg.last_sel {
        Some(r) => format!("last_sel={},{},{},{}\n", r.left, r.top, r.right, r.bottom),
        None => String::new(),
    };
    let pending_update_line = match cfg.pending_update_from.as_deref().filter(|s| !s.is_empty()) {
        Some(v) => format!("pending_update_from={}\n", v),
        None => String::new(),
    };
    let mut tb_lines = String::new();
    for action in ToolbarAction::ALL {
        let val = cfg
            .toolbar_shortcuts
            .get(action)
            .map(Hotkey::to_ini)
            .unwrap_or_default();
        tb_lines.push_str(&format!("{}={}\n", action.config_key(), val));
    }
    format!(
        "hotkey_enabled={}\nhotkey_mods={}\nhotkey_vk={}\nmulti_hotkey_enabled={}\nmulti_hotkey_mods={}\nmulti_hotkey_vk={}\nscroll_hotkey_enabled={}\nscroll_hotkey_mods={}\nscroll_hotkey_vk={}\nshow_notifications={}\nkeep_selection={}\ncapture_cursor={}\nprioritize_screenshot={}\nauto_close_shot_set={}\nsheet_layout={}\n{}save_format={}\njpeg_quality={}\nsave_dir={}\ndraw_color=0x{:08X}\ntext_size={}\nstroke_size={}\nmarker_size={}\ninstruction_size={}\n{}{}",
        cfg.hotkey_enabled,
        cfg.hotkey_mods & MOD_MASK,
        cfg.hotkey_vk,
        cfg.multi_hotkey_enabled,
        cfg.multi_hotkey_mods & MOD_MASK,
        cfg.multi_hotkey_vk,
        cfg.scroll_hotkey_enabled,
        cfg.scroll_hotkey_mods & MOD_MASK,
        cfg.scroll_hotkey_vk,
        cfg.show_notifications,
        cfg.keep_selection,
        cfg.capture_cursor,
        cfg.prioritize_screenshot,
        cfg.auto_close_shot_set,
        cfg.sheet_layout.as_str(),
        last_sel_line,
        cfg.save_format.as_str(),
        cfg.jpeg_quality.clamp(1, 100),
        cfg.save_dir,
        cfg.draw_color,
        cfg.text_size.clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE),
        cfg.stroke_size.clamp(MIN_STROKE_SIZE, MAX_STROKE_SIZE),
        cfg.marker_size.clamp(MIN_MARKER_SIZE, MAX_MARKER_SIZE),
        cfg.instruction_size.clamp(MIN_INSTRUCTION_SIZE, MAX_INSTRUCTION_SIZE),
        pending_update_line,
        tb_lines,
    )
}

pub fn load_config() -> Config {
    let source = config_path()
        .filter(|p| p.exists())
        .or_else(legacy_config_path);
    if let Some(p) = source {
        if let Ok(text) = fs::read_to_string(p) {
            return parse_config_str(&text);
        }
    }
    Config::default()
}

pub fn save_config(cfg: &Config) -> Result<(), String> {
    let Some(p) = config_path() else {
        return Err("APPDATA path unavailable".into());
    };
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create config dir failed: {}", e))?;
    }
    let body = serialize_config(cfg);
    fs::write(p, body).map_err(|e| format!("write config failed: {}", e))
}

pub fn vk_to_name(vk: u32) -> String {
    match vk {
        VK_SNAPSHOT => return "Prnt Scrn".into(),
        0x70..=0x87 => return format!("F{}", vk - 0x6F), // F1..F24
        0x30..=0x39 => return ((vk as u8) as char).to_string(),
        0x41..=0x5A => return ((vk as u8) as char).to_string(),
        0x20 => return "Space".into(),
        0x09 => return "Tab".into(),
        0x0D => return "Enter".into(),
        0x13 => return "Pause".into(),
        0x2D => return "Insert".into(),
        0x2E => return "Delete".into(),
        0x24 => return "Home".into(),
        0x23 => return "End".into(),
        0x21 => return "PgUp".into(),
        0x22 => return "PgDn".into(),
        0xBB => return "+".into(),
        0xBD => return "−".into(),
        0x6B => return "Num+".into(),
        0x6D => return "Num−".into(),
        _ => {}
    }
    unsafe {
        let scan = MapVirtualKeyW(vk, 0);
        if scan != 0 {
            let mut lp = (scan as i32) << 16;
            if matches!(vk, 0x21..=0x2E | 0x6F) {
                lp |= 1 << 24;
            }
            let mut buf = [0u16; 64];
            let n = GetKeyNameTextW(lp, buf.as_mut_ptr(), buf.len() as i32);
            if n > 0 {
                return String::from_utf16_lossy(&buf[..n as usize]);
            }
        }
    }
    format!("VK_0x{:02X}", vk)
}

pub fn hotkey_parts(mods: u32, vk: u32) -> Vec<String> {
    if vk == 0 || vk >= 256 {
        return Vec::new();
    }
    let mut parts = Vec::new();
    if (mods & MOD_CONTROL) != 0 {
        parts.push("Ctrl".to_string());
    }
    if (mods & MOD_ALT) != 0 {
        parts.push("Alt".to_string());
    }
    if (mods & MOD_SHIFT) != 0 {
        parts.push("Shift".to_string());
    }
    if (mods & MOD_WIN) != 0 {
        parts.push("Win".to_string());
    }
    parts.push(vk_to_name(vk));
    parts
}

pub fn format_hotkey(mods: u32, vk: u32) -> String {
    hotkey_parts(mods, vk).join(" + ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|v| (*v).to_string()).collect()
    }

    #[test]
    fn next_name_auto_detects_folder_pattern_and_padding() {
        assert_eq!(next_name_from_stems(&[], "png"), "Screenshot.png");
        assert_eq!(next_name_from_stems(&s(&["Screenshot"]), "png"), "Screenshot_1.png");
        assert_eq!(next_name_from_stems(&s(&["Screenshot_1155"]), "png"), "Screenshot_1156.png");
        assert_eq!(next_name_from_stems(&s(&["ss_1"]), "png"), "ss_2.png");
        assert_eq!(next_name_from_stems(&s(&["ss_1", "ss_2", "old_9"]), "jpg"), "ss_3.jpg");
        assert_eq!(next_name_from_stems(&s(&["ss_009"]), "png"), "ss_010.png");
        assert_eq!(next_name_from_stems(&s(&["ss_1", "SS_4"]), "png"), "SS_5.png");
        assert_eq!(next_name_from_stems(&s(&["ss_1", "Screenshot_12"]), "png"), "Screenshot_13.png");
        assert_eq!(next_name_from_stems(&s(&["logo"]), "png"), "Screenshot.png");
        assert_eq!(next_name_from_stems(&s(&["Screenshot", "ss_1", "ss_2"]), "png"), "ss_3.png");
        assert_eq!(next_name_from_stems(&s(&["123_4"]), "png"), "Screenshot.png");
        assert_eq!(next_name_from_stems(&s(&["shot_202612270102"]), "png"), "Screenshot.png");
    }

    #[test]
    fn next_screenshot_name_ignores_non_image_files_and_dirs() {
        let dir = std::env::temp_dir().join(format!("cishot_name_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("archive_99")).unwrap();
        fs::write(dir.join("report_2025.pdf"), b"").unwrap();
        fs::write(dir.join("ss_1.png"), b"").unwrap();
        fs::write(dir.join("ss_2.jpg"), b"").unwrap();
        let next = next_screenshot_name(&dir.to_string_lossy(), "png");
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(next, "ss_3.png");
    }

    #[test]
    fn sheet_layout_parses_variants_and_defaults_auto() {
        assert_eq!(SheetLayout::from_str("auto"), SheetLayout::Auto);
        assert_eq!(SheetLayout::from_str("vertical"), SheetLayout::Vertical);
        assert_eq!(SheetLayout::from_str("STACK"), SheetLayout::Vertical);
        assert_eq!(SheetLayout::from_str("horizontal"), SheetLayout::Horizontal);
        assert_eq!(SheetLayout::from_str("row"), SheetLayout::Horizontal);
        assert_eq!(SheetLayout::from_str("unknown"), SheetLayout::Auto);
        assert!(!Config::default().auto_close_shot_set);
        assert_eq!(Config::default().sheet_layout, SheetLayout::Auto);
    }

    #[test]
    fn toolbar_shortcuts_default_only_copy_and_save_and_roundtrip() {
        let cfg = Config::default();
        assert!(!cfg.multi_hotkey_enabled);
        assert_eq!(cfg.multi_hotkey_vk, 0);
        assert!(!cfg.scroll_hotkey_enabled);
        assert_eq!(cfg.scroll_hotkey_vk, 0);
        for action in ToolbarAction::ALL {
            match action {
                ToolbarAction::Copy => {
                    assert_eq!(cfg.toolbar_shortcuts.get(action), Some(Hotkey::new(MOD_CONTROL, VK_C as u32)));
                }
                ToolbarAction::Save => {
                    assert_eq!(cfg.toolbar_shortcuts.get(action), Some(Hotkey::new(MOD_CONTROL, VK_S)));
                }
                _ => {
                    assert_eq!(cfg.toolbar_shortcuts.get(action), None, "{:?} must default empty", action);
                }
            }
        }

        let mut custom = cfg.clone();
        custom.multi_hotkey_enabled = true;
        custom.multi_hotkey_mods = MOD_CONTROL | MOD_SHIFT;
        custom.multi_hotkey_vk = 'M' as u32;
        custom.scroll_hotkey_enabled = true;
        custom.scroll_hotkey_mods = MOD_CONTROL | MOD_ALT;
        custom.scroll_hotkey_vk = 'S' as u32;
        custom.toolbar_shortcuts.set(ToolbarAction::Copy, None);
        custom.toolbar_shortcuts.set(ToolbarAction::AddToSet, Some(Hotkey::new(MOD_CONTROL, 'D' as u32)));
        let displaced = custom.toolbar_shortcuts.clear_conflicts(ToolbarAction::Pen, Hotkey::new(MOD_CONTROL, 'D' as u32));
        assert_eq!(displaced, Some(ToolbarAction::AddToSet));
        custom.toolbar_shortcuts.set(ToolbarAction::Pen, Some(Hotkey::new(MOD_CONTROL, 'D' as u32)));

        let saved = serialize_config(&custom);
        let parsed = parse_config_str(&saved);
        assert!(parsed.multi_hotkey_enabled);
        assert_eq!(parsed.multi_hotkey_mods, MOD_CONTROL | MOD_SHIFT);
        assert_eq!(parsed.multi_hotkey_vk, 'M' as u32);
        assert!(parsed.scroll_hotkey_enabled);
        assert_eq!(parsed.scroll_hotkey_mods, MOD_CONTROL | MOD_ALT);
        assert_eq!(parsed.scroll_hotkey_vk, 'S' as u32);
        assert_eq!(parsed.toolbar_shortcuts.get(ToolbarAction::Copy), None);
        assert_eq!(parsed.toolbar_shortcuts.get(ToolbarAction::Save), Some(Hotkey::new(MOD_CONTROL, VK_S)));
        assert_eq!(parsed.toolbar_shortcuts.get(ToolbarAction::AddToSet), None);
        assert_eq!(parsed.toolbar_shortcuts.get(ToolbarAction::Pen), Some(Hotkey::new(MOD_CONTROL, 'D' as u32)));
        assert_eq!(parsed.toolbar_shortcuts.find_match(MOD_CONTROL, 'D' as u32), Some(ToolbarAction::Pen));
        assert_eq!(hotkey_parts(0, 0), Vec::<String>::new());
        assert_eq!(format_hotkey(MOD_CONTROL, 0), "");
    }
}
