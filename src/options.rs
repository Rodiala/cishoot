use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use crate::capture::{
    create_geist_font, create_typographic_format, fill_round, lerp_color, stroke_round,
};
use crate::config::{
    default_save_dir, hotkey_parts, next_screenshot_name, Config, Hotkey, SaveFormat, ToolbarAction,
};
use crate::updater::{
    download_installer, fetch_latest_release, is_newer_version, ReleaseInfo, CURRENT_VERSION,
};
use crate::win32::*;

const OPTIONS_CLASS: &str = "Cishot.Options";
const TIMER_ANIM: usize = 2;

const CLIENT_W: i32 = 660;
const BASE_CLIENT_H: i32 = 736;
const SUPERSAMPLE: f32 = 2.0;
const MAX_NOTE_LINES: usize = 5;
const NOTE_LINE_H: f32 = 16.0;

// Cishot Obsidian Dark palette
const COL_BG: u32 = 0xFF_0B0B0F;
const COL_SURFACE_1: u32 = 0xFF_1E1E26;
const COL_SURFACE_2: u32 = 0xFF_272731;
const COL_SURFACE_KEYCAP: u32 = 0xFF_31313E;
const COL_SURFACE_HOVER: u32 = 0xFF_353544;
const COL_HAIRLINE: u32 = 0xFF_383847;
const COL_HAIRLINE_ROW: u32 = 0xFF_2B2B38;
const COL_HAIRLINE_STRONG: u32 = 0xFF_4A4A5B;
const COL_HAIRLINE_KEYCAP: u32 = 0xFF_5B5B6E;
const COL_INK_PRIMARY: u32 = 0xFF_F5F5F7;
const COL_INK_SECONDARY: u32 = 0xFF_B6B6C2;
const COL_INK_MUTED: u32 = 0xFF_9494A3;
const COL_ACCENT: u32 = 0xFF_3B82F6;
const COL_ACCENT_HOVER: u32 = 0xFF_2563EB;
const COL_RECORD_BG: u32 = 0xFF_142038;
const COL_RECORD_TEXT: u32 = 0xFF_93C5FD;
const COL_PRIMARY_BTN: u32 = 0xFF_F4F4F6;
const COL_PRIMARY_BTN_HOVER: u32 = 0xFF_FFFFFF;
const COL_PRIMARY_BTN_INK: u32 = 0xFF_111114;
const COL_TOGGLE_OFF: u32 = 0xFF_454554;
const COL_TOGGLE_OFF_HOVER: u32 = 0xFF_555568;
const COL_KNOB: u32 = 0xFF_FFFFFF;
const COL_KEYCAP_LIP: u32 = 0xFF_0A0A0D;
const COL_WELL_DEEP: u32 = 0xFF_14141A;
const COL_DANGER_BG: u32 = 0xFF_3A181B;
const COL_DANGER_BORDER: u32 = 0xFF_7F2930;
const COL_DANGER_TEXT: u32 = 0xFF_FCA5A5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PrefsTab {
    General,
    Shortcuts,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RecordTarget {
    GlobalCapture,
    GlobalMulti,
    GlobalScroll,
    Toolbar(ToolbarAction),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HitId {
    TabGeneral,
    TabShortcuts,
    ToggleNotify,
    ToggleKeepSel,
    ToggleCursor,
    ToggleAutostart,
    TogglePrioritize,
    ToggleAutoCloseShotSet,
    InfoPrioritize,
    ToggleHotkey,
    CaptureHotkeyBox,
    ClearCaptureHotkey,
    ToggleMultiHotkey,
    MultiHotkeyBox,
    ClearMultiHotkey,
    ToggleScrollHotkey,
    ScrollHotkeyBox,
    ClearScrollHotkey,
    BtnResetShortcuts,
    ToolbarHotkeyBox(ToolbarAction),
    ClearToolbarHotkey(ToolbarAction),
    BrowseDir,
    ResetDir,
    FmtPng,
    FmtJpg,
    FmtBmp,
    BtnUpdate,
    BtnCancel,
    BtnSave,
}

#[derive(Clone)]
enum UpdateStatus {
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseInfo),
    Downloading {
        release: ReleaseInfo,
        received: u64,
        total: u64,
    },
    Installing,
    Error(String),
}

enum UpdateEvent {
    CheckOk { gen: u64, release: Option<ReleaseInfo> },
    CheckErr { gen: u64, msg: String },
    Progress { gen: u64, received: u64, total: u64 },
    Downloaded { gen: u64, path: PathBuf },
    DownloadErr { gen: u64, msg: String },
}

pub type InstallUpdateFn = fn(&Path) -> Result<(), String>;

pub struct OptionsCallbacks {
    pub on_apply: fn(Config, bool),
    pub on_recording_changed: fn(bool),
    pub on_install_update: InstallUpdateFn,
    pub on_fade_in_done: Option<fn(HWND)>,
    pub on_close: fn(),
}

const ENTER_FADE_MS: u64 = 220;
const EXIT_FADE_MS: u64 = 200;

enum FadeKind {
    In { started: Option<std::time::Instant> },
    OutForInstall { path: PathBuf, started: Option<std::time::Instant> },
}

fn fade_alpha(elapsed_ms: u64, duration_ms: u64, is_in: bool) -> (u8, bool) {
    if duration_ms == 0 || elapsed_ms >= duration_ms {
        return (if is_in { 255 } else { 0 }, true);
    }
    let raw = (elapsed_ms as f32 / duration_ms as f32).clamp(0.0, 1.0);
    if is_in {
        let u = 1.0 - raw;
        let eased = 1.0 - u * u * u;
        ((eased * 255.0).round().clamp(0.0, 255.0) as u8, false)
    } else {
        let eased = raw * raw * raw;
        (((1.0 - eased) * 255.0).round().clamp(0.0, 255.0) as u8, false)
    }
}


static UPDATE_GEN: AtomicU64 = AtomicU64::new(0);
static UPDATE_QUEUE: Mutex<Vec<UpdateEvent>> = Mutex::new(Vec::new());

#[derive(Clone, Copy)]
struct RectFBox {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl RectFBox {
    const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

// Strict 4px logical grid (shared x=40..620 inner rail, x=24..636 outer rail)
const MARGIN_X: f32 = 24.0;
const CARD_X: f32 = MARGIN_X;
const CARD_W: f32 = (CLIENT_W as f32) - MARGIN_X * 2.0; // 612
const INNER_L: f32 = CARD_X + 16.0; // 40
const INNER_R: f32 = CARD_X + CARD_W - 16.0; // 620
const INNER_W: f32 = INNER_R - INNER_L; // 580

const HEADER_DIV_Y: f32 = 64.0;

const TAB_TRACK: RectFBox = RectFBox::new(CARD_X, 74.0, CARD_W, 34.0);
const TAB_GENERAL_BOX: RectFBox = RectFBox::new(CARD_X + 3.0, 77.0, 301.0, 28.0);
const TAB_SHORTCUTS_BOX: RectFBox = RectFBox::new(CARD_X + 308.0, 77.0, 301.0, 28.0);

// General tab
const BEHAVIOR_LABEL_Y: f32 = 122.0;
const GENERAL_Y: f32 = 142.0;
const ROW_H: f32 = 40.0;
const GENERAL_ROWS: usize = 6;
const GENERAL_H: f32 = ROW_H * (GENERAL_ROWS as f32); // 240
const TOGGLE_W: f32 = 38.0;
const TOGGLE_H: f32 = 20.0;
const TOGGLE_X: f32 = INNER_R - TOGGLE_W; // 582
const INFO_ICON_D: f32 = 16.0;
const INFO_ICON_FALLBACK: RectFBox = RectFBox::new(178.0, 310.0, 24.0, 24.0);

const OUTPUT_LABEL_Y: f32 = 400.0;
const OUTPUT_Y: f32 = 420.0;
const OUTPUT_ROW1_H: f32 = 84.0;
const OUTPUT_ROW2_H: f32 = 52.0;
const OUTPUT_H: f32 = OUTPUT_ROW1_H + OUTPUT_ROW2_H; // 136
const PATH_BOX: RectFBox = RectFBox::new(INNER_L, 434.0, 428.0, 32.0);
const BTN_RESET_DIR: RectFBox = RectFBox::new(476.0, 434.0, 60.0, 32.0);
const BTN_BROWSE: RectFBox = RectFBox::new(544.0, 434.0, 76.0, 32.0);

const FMT_TRACK: RectFBox = RectFBox::new(436.0, 514.0, 184.0, 32.0);
const FMT_PNG_BOX: RectFBox = RectFBox::new(439.0, 517.0, 58.0, 26.0);
const FMT_JPG_BOX: RectFBox = RectFBox::new(499.0, 517.0, 58.0, 26.0);
const FMT_BMP_BOX: RectFBox = RectFBox::new(559.0, 517.0, 58.0, 26.0);

const UPDATES_LABEL_Y: f32 = 574.0;
const UPDATES_Y: f32 = 594.0;
const UPDATES_ROW_H: f32 = 54.0;
const BTN_UPDATE: RectFBox = RectFBox::new(494.0, 606.0, 126.0, 30.0);

// Shortcuts tab
const DEL_BTN_S: f32 = 24.0;
const DEL_GAP: f32 = 6.0;

const SC_GLOBAL_LABEL_Y: f32 = 122.0;
const SC_GLOBAL_Y: f32 = 142.0;
const SC_GLOBAL_ROW_H: f32 = 42.0;
const SC_GLOBAL_H: f32 = SC_GLOBAL_ROW_H * 3.0; // 126
const SC_GLOBAL_BOX_W: f32 = 196.0;
const SC_GLOBAL_BOX_X: f32 = INNER_R - DEL_BTN_S - DEL_GAP - SC_GLOBAL_BOX_W; // 394
const SC_GLOBAL_DEL_X: f32 = INNER_R - DEL_BTN_S; // 596
const SC_CAP_BOX: RectFBox = RectFBox::new(SC_GLOBAL_BOX_X, 148.0, SC_GLOBAL_BOX_W, 30.0);
const SC_CAP_DEL: RectFBox = RectFBox::new(SC_GLOBAL_DEL_X, 151.0, DEL_BTN_S, DEL_BTN_S);
const SC_MULTI_BOX: RectFBox = RectFBox::new(SC_GLOBAL_BOX_X, 190.0, SC_GLOBAL_BOX_W, 30.0);
const SC_MULTI_DEL: RectFBox = RectFBox::new(SC_GLOBAL_DEL_X, 193.0, DEL_BTN_S, DEL_BTN_S);
const SC_SCROLL_BOX: RectFBox = RectFBox::new(SC_GLOBAL_BOX_X, 232.0, SC_GLOBAL_BOX_W, 30.0);
const SC_SCROLL_DEL: RectFBox = RectFBox::new(SC_GLOBAL_DEL_X, 235.0, DEL_BTN_S, DEL_BTN_S);

const SC_TB_LABEL_Y: f32 = 286.0;
const BTN_RESET_SHORTCUTS: RectFBox = RectFBox::new(520.0, 280.0, 116.0, 24.0);
const SC_TB_Y: f32 = 308.0;
const SC_TB_ROWS: usize = 9;
const SC_TB_ROW_H: f32 = 36.0;
const SC_TB_PAD_Y: f32 = 5.0;
const SC_TB_H: f32 = SC_TB_PAD_Y * 2.0 + (SC_TB_ROWS as f32) * SC_TB_ROW_H; // 334
const SC_TB_BOX_W: f32 = 132.0;
const SC_TB_BOX_H: f32 = 26.0;
const SC_HINT_Y: f32 = 648.0;

// Shared footer
const FOOTER_DIV_BASE_Y: f32 = 674.0;
const BTN_CANCEL_BASE: RectFBox = RectFBox::new(444.0, 686.0, 82.0, 34.0);
const BTN_SAVE_BASE: RectFBox = RectFBox::new(536.0, 686.0, 100.0, 34.0);

pub const TOAST_ANCHOR_RIGHT: f32 = CARD_X + CARD_W;
pub const TOAST_ANCHOR_BOTTOM: f32 = FOOTER_DIV_BASE_Y - 4.0;

fn whats_new_extra_h(line_count: usize) -> f32 {
    if line_count == 0 {
        0.0
    } else {
        // 1px divider gap + 22px heading + lines + 10px bottom padding
        32.0 + (line_count as f32) * NOTE_LINE_H
    }
}

fn btn_cancel_rect(extra_h: f32) -> RectFBox {
    RectFBox::new(BTN_CANCEL_BASE.x, BTN_CANCEL_BASE.y + extra_h, BTN_CANCEL_BASE.w, BTN_CANCEL_BASE.h)
}

fn btn_save_rect(extra_h: f32) -> RectFBox {
    RectFBox::new(BTN_SAVE_BASE.x, BTN_SAVE_BASE.y + extra_h, BTN_SAVE_BASE.w, BTN_SAVE_BASE.h)
}

fn format_bytes_mb(bytes: u64) -> String {
    if bytes == 0 {
        return String::new();
    }
    let mb = (bytes as f64) / (1024.0 * 1024.0);
    if mb >= 1.0 {
        format!("{:.1} MB", mb)
    } else {
        let kb = (bytes as f64) / 1024.0;
        format!("{:.0} KB", kb.max(1.0))
    }
}

struct OptFonts {
    reg_fam: *mut GpFontFamily,
    bold_fam: *mut GpFontFamily,
    title: *mut GpFont,
    section: *mut GpFont,
    body: *mut GpFont,
    body_bold: *mut GpFont,
    meta: *mut GpFont,
    key: *mut GpFont,
    key_sm: *mut GpFont,
    fmt_near: *mut GpStringFormat,
    fmt_center: *mut GpStringFormat,
}

impl OptFonts {
    unsafe fn create(render_scale: f32) -> Self {
        let px = |sz: f32| (sz * render_scale).round().max(10.0);
        let (bold_fam, title) = create_geist_font(px(18.5), true);
        let (reg_fam, body) = create_geist_font(px(13.5), false);
        let mk = |fam: *mut GpFontFamily, sz: f32, bold: bool| -> *mut GpFont {
            let mut f: *mut GpFont = ptr::null_mut();
            if !fam.is_null() {
                let style = if bold { FontStyleBold } else { FontStyleRegular };
                if GdipCreateFont(fam, px(sz), style, UnitPixel, &mut f) != 0 {
                    f = ptr::null_mut();
                }
            }
            f
        };
        let section = mk(bold_fam, 12.5, true);
        let body_bold = mk(bold_fam, 13.0, true);
        let meta = mk(reg_fam, 12.0, false);
        let key = mk(bold_fam, 13.0, true);
        let key_sm = mk(bold_fam, 11.0, true);

        let fmt_near = create_typographic_format();
        if !fmt_near.is_null() {
            GdipSetStringFormatAlign(fmt_near, StringAlignmentNear);
            GdipSetStringFormatLineAlign(fmt_near, StringAlignmentCenter);
        }
        let fmt_center = create_typographic_format();
        if !fmt_center.is_null() {
            GdipSetStringFormatAlign(fmt_center, StringAlignmentCenter);
            GdipSetStringFormatLineAlign(fmt_center, StringAlignmentCenter);
        }

        Self {
            reg_fam,
            bold_fam,
            title,
            section,
            body,
            body_bold,
            meta,
            key,
            key_sm,
            fmt_near,
            fmt_center,
        }
    }

    unsafe fn destroy(&mut self) {
        for f in [
            self.title,
            self.section,
            self.body,
            self.body_bold,
            self.meta,
            self.key,
            self.key_sm,
        ] {
            if !f.is_null() {
                GdipDeleteFont(f);
            }
        }
        if !self.fmt_near.is_null() {
            GdipDeleteStringFormat(self.fmt_near);
        }
        if !self.fmt_center.is_null() {
            GdipDeleteStringFormat(self.fmt_center);
        }
        if !self.reg_fam.is_null() {
            GdipDeleteFontFamily(self.reg_fam);
        }
        if !self.bold_fam.is_null() {
            GdipDeleteFontFamily(self.bold_fam);
        }
    }
}

struct OptionsState {
    hwnd: HWND,
    bb_dc: HDC,
    bb_bmp: HBITMAP,
    bb_old: HGDIOBJ,
    w: i32,
    h: i32,
    scale: f32,
    ss_w: i32,
    ss_h: i32,
    ss_buf: Vec<u8>,
    fonts: OptFonts,

    cfg: Config,
    autostart: bool,
    tab: PrefsTab,

    toggle_anim: [f32; 9],
    animating: bool,

    hover: Option<HitId>,
    tracking_leave: bool,
    info_rect: RectFBox,
    info_pinned: bool,
    recording: Option<RecordTarget>,
    shortcut_note: Option<String>,
    update: UpdateStatus,
    update_note_lines: Vec<String>,
    update_extra_h: f32,
    extra_h: f32,

    fade: Option<FadeKind>,
    fade_ticker: Option<VsyncTicker>,

    on_apply: fn(Config, bool),
    on_recording_changed: fn(bool),
    on_install_update: fn(&Path) -> Result<(), String>,
    on_fade_in_done: Option<fn(HWND)>,
    on_close: fn(),
}

thread_local! {
    static OPT_STATE: RefCell<Option<OptionsState>> = const { RefCell::new(None) };
    static OPT_HWND: RefCell<HWND> = const { RefCell::new(0) };
    static RECORDING_HOTKEY: Cell<bool> = const { Cell::new(false) };
}

pub fn is_recording_hotkey() -> bool {
    RECORDING_HOTKEY.with(|f| f.get())
}

fn set_recording(st: &mut OptionsState, target: Option<RecordTarget>) -> Option<fn(bool)> {
    let prev_on = st.recording.is_some();
    let next_on = target.is_some();
    st.recording = target;
    RECORDING_HOTKEY.with(|f| f.set(next_on));
    if prev_on != next_on {
        Some(st.on_recording_changed)
    } else {
        None
    }
}

fn toggle_targets(st: &OptionsState) -> [f32; 9] {
    [
        if st.cfg.show_notifications { 1.0 } else { 0.0 },
        if st.cfg.keep_selection { 1.0 } else { 0.0 },
        if st.cfg.capture_cursor { 1.0 } else { 0.0 },
        if st.autostart { 1.0 } else { 0.0 },
        if st.cfg.prioritize_screenshot { 1.0 } else { 0.0 },
        if st.cfg.auto_close_shot_set { 1.0 } else { 0.0 },
        if st.cfg.hotkey_enabled { 1.0 } else { 0.0 },
        if st.cfg.multi_hotkey_enabled { 1.0 } else { 0.0 },
        if st.cfg.scroll_hotkey_enabled { 1.0 } else { 0.0 },
    ]
}

fn row_toggle_rect(row: usize) -> RectFBox {
    let cy = GENERAL_Y + (row as f32) * ROW_H + ROW_H * 0.5;
    RectFBox::new(TOGGLE_X, cy - TOGGLE_H * 0.5, TOGGLE_W, TOGGLE_H)
}

fn row_hit_rect(row: usize) -> RectFBox {
    let ry = GENERAL_Y + (row as f32) * ROW_H + 3.0;
    RectFBox::new(CARD_X + 6.0, ry, CARD_W - 12.0, ROW_H - 6.0)
}

fn sc_global_toggle_rect(row: usize) -> RectFBox {
    let ry = SC_GLOBAL_Y + (row as f32) * SC_GLOBAL_ROW_H;
    RectFBox::new(INNER_L, ry + (SC_GLOBAL_ROW_H - TOGGLE_H) * 0.5, TOGGLE_W, TOGGLE_H)
}

fn sc_global_toggle_hit(row: usize) -> RectFBox {
    let ry = SC_GLOBAL_Y + (row as f32) * SC_GLOBAL_ROW_H;
    RectFBox::new(CARD_X + 6.0, ry + 6.0, 232.0, SC_GLOBAL_ROW_H - 12.0)
}

fn sc_toolbar_cell(action: ToolbarAction) -> (f32, f32, f32, f32) {
    let idx = action.index();
    let col = idx / SC_TB_ROWS;
    let row = idx % SC_TB_ROWS;
    let cell_l = if col == 0 { 36.0 } else { 342.0 };
    let cell_r = if col == 0 { 318.0 } else { 624.0 };
    let ry = SC_TB_Y + SC_TB_PAD_Y + (row as f32) * SC_TB_ROW_H;
    (cell_l, ry, cell_r - cell_l, SC_TB_ROW_H)
}

fn sc_toolbar_del(action: ToolbarAction) -> RectFBox {
    let (cl, ry, cw, rh) = sc_toolbar_cell(action);
    RectFBox::new(cl + cw - DEL_BTN_S, ry + (rh - DEL_BTN_S) * 0.5, DEL_BTN_S, DEL_BTN_S)
}

fn sc_toolbar_box(action: ToolbarAction) -> RectFBox {
    let (cl, ry, cw, rh) = sc_toolbar_cell(action);
    RectFBox::new(
        cl + cw - DEL_BTN_S - DEL_GAP - SC_TB_BOX_W,
        ry + (rh - SC_TB_BOX_H) * 0.5,
        SC_TB_BOX_W,
        SC_TB_BOX_H,
    )
}

fn hit_test(
    tab: PrefsTab,
    cfg: &Config,
    info_rect: RectFBox,
    extra_h: f32,
    px: f32,
    py: f32,
) -> Option<HitId> {
    if btn_save_rect(extra_h).contains(px, py) {
        return Some(HitId::BtnSave);
    }
    if btn_cancel_rect(extra_h).contains(px, py) {
        return Some(HitId::BtnCancel);
    }
    if TAB_GENERAL_BOX.contains(px, py) {
        return Some(HitId::TabGeneral);
    }
    if TAB_SHORTCUTS_BOX.contains(px, py) {
        return Some(HitId::TabShortcuts);
    }
    match tab {
        PrefsTab::General => {
            if BTN_UPDATE.contains(px, py) {
                return Some(HitId::BtnUpdate);
            }
            if BTN_BROWSE.contains(px, py) {
                return Some(HitId::BrowseDir);
            }
            if BTN_RESET_DIR.contains(px, py) {
                return Some(HitId::ResetDir);
            }
            if info_rect.contains(px, py) {
                return Some(HitId::InfoPrioritize);
            }
            if row_hit_rect(0).contains(px, py) {
                return Some(HitId::ToggleNotify);
            }
            if row_hit_rect(1).contains(px, py) {
                return Some(HitId::ToggleKeepSel);
            }
            if row_hit_rect(2).contains(px, py) {
                return Some(HitId::ToggleCursor);
            }
            if row_hit_rect(3).contains(px, py) {
                return Some(HitId::ToggleAutostart);
            }
            if row_hit_rect(4).contains(px, py) {
                return Some(HitId::TogglePrioritize);
            }
            if row_hit_rect(5).contains(px, py) {
                return Some(HitId::ToggleAutoCloseShotSet);
            }
            if FMT_PNG_BOX.contains(px, py) {
                return Some(HitId::FmtPng);
            }
            if FMT_JPG_BOX.contains(px, py) {
                return Some(HitId::FmtJpg);
            }
            if FMT_BMP_BOX.contains(px, py) {
                return Some(HitId::FmtBmp);
            }
        }
        PrefsTab::Shortcuts => {
            if sc_global_toggle_hit(0).contains(px, py) {
                return Some(HitId::ToggleHotkey);
            }
            if cfg.hotkey_enabled && SC_CAP_BOX.contains(px, py) {
                return Some(HitId::CaptureHotkeyBox);
            }
            if cfg.hotkey_vk > 0 && SC_CAP_DEL.contains(px, py) {
                return Some(HitId::ClearCaptureHotkey);
            }
            if sc_global_toggle_hit(1).contains(px, py) {
                return Some(HitId::ToggleMultiHotkey);
            }
            if SC_MULTI_BOX.contains(px, py) {
                return Some(HitId::MultiHotkeyBox);
            }
            if cfg.multi_hotkey_vk > 0 && SC_MULTI_DEL.contains(px, py) {
                return Some(HitId::ClearMultiHotkey);
            }
            if sc_global_toggle_hit(2).contains(px, py) {
                return Some(HitId::ToggleScrollHotkey);
            }
            if SC_SCROLL_BOX.contains(px, py) {
                return Some(HitId::ScrollHotkeyBox);
            }
            if cfg.scroll_hotkey_vk > 0 && SC_SCROLL_DEL.contains(px, py) {
                return Some(HitId::ClearScrollHotkey);
            }
            if BTN_RESET_SHORTCUTS.contains(px, py) {
                return Some(HitId::BtnResetShortcuts);
            }
            for action in ToolbarAction::ALL {
                if sc_toolbar_box(action).contains(px, py) {
                    return Some(HitId::ToolbarHotkeyBox(action));
                }
                if cfg.toolbar_shortcuts.get(action).is_some() && sc_toolbar_del(action).contains(px, py) {
                    return Some(HitId::ClearToolbarHotkey(action));
                }
            }
        }
    }
    None
}

fn hotkey_keys(mods: u32, vk: u32) -> Vec<String> {
    hotkey_parts(mods, vk)
}

fn ellipsize_path(path: &str, max_chars: usize) -> String {
    if path.is_empty() {
        return "Pictures (default)".into();
    }
    let chars: Vec<char> = path.chars().collect();
    if chars.len() <= max_chars {
        return path.to_string();
    }
    let head = 12.min(max_chars / 3);
    let tail = max_chars.saturating_sub(head + 3);
    let start: String = chars[..head].iter().collect();
    let end: String = chars[chars.len() - tail..].iter().collect();
    format!("{}...{}", start, end)
}

pub fn register_options_class(hinst: HINSTANCE) {
    unsafe {
        let cname = wide(OPTIONS_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: options_proc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: 0,
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: 0,
            lpszMenuName: ptr::null(),
            lpszClassName: cname.as_ptr(),
            hIconSm: 0,
        };
        RegisterClassExW(&wc);
    }
}

pub fn show_options_dialog(
    hinst: HINSTANCE,
    owner_hwnd: HWND,
    current_cfg: Config,
    autostart: bool,
    fade_in: bool,
    callbacks: OptionsCallbacks,
) -> HWND {
    unsafe {
        let existing = OPT_HWND.with(|h| *h.borrow());
        if existing != 0 && IsWindow(existing) != 0 {
            SetForegroundWindow(existing);
            SetFocus(existing);
            return existing;
        }

        UPDATE_GEN.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut q) = UPDATE_QUEUE.lock() {
            q.clear();
        }

        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
        // Always create layered (alpha 255 normally, 0 for fade-in) to avoid
        // a mid-life WS_EX_LAYERED transition hitch when fading out for updates.
        let ex_style = WS_EX_DLGMODALFRAME | WS_EX_LAYERED;
        let sys_dpi = GetDpiForSystem().max(96);
        let init_scale = (sys_dpi as f32) / 96.0;
        let mut phys_w = ((CLIENT_W as f32) * init_scale).round() as i32;
        let mut phys_h = ((BASE_CLIENT_H as f32) * init_scale).round() as i32;
        let mut wr = RECT::new(0, 0, phys_w, phys_h);
        if AdjustWindowRectExForDpi(&mut wr, style, 0, ex_style, sys_dpi) == 0 {
            AdjustWindowRectEx(&mut wr, style, 0, ex_style);
        }
        let win_w = wr.width();
        let win_h = wr.height();

        let mut work = RECT::new(0, 0, GetSystemMetrics(0), GetSystemMetrics(1));
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut work as *mut RECT) as *mut c_void, 0);
        let x = work.left + ((work.width() - win_w) / 2).max(0);
        let y = work.top + ((work.height() - win_h) / 2).max(0);

        let cname = wide(OPTIONS_CLASS);
        let title = wide("Cishot Preferences");
        let hwnd = CreateWindowExW(
            ex_style,
            cname.as_ptr(),
            title.as_ptr(),
            style,
            x,
            y,
            win_w,
            win_h,
            owner_hwnd,
            0,
            hinst,
            ptr::null_mut(),
        );
        if hwnd == 0 {
            (callbacks.on_close)();
            return 0;
        }

        let init_alpha = if fade_in { 0 } else { 255 };
        let layered_ok = SetLayeredWindowAttributes(hwnd, 0, init_alpha, LWA_ALPHA) != 0;
        let start_fade_in = fade_in && layered_ok;

        let ico_sm = create_app_icon(16);
        let ico_lg = create_app_icon(32);
        if ico_sm != 0 {
            SendMessageW(hwnd, 0x0080, 0, ico_sm); // WM_SETICON ICON_SMALL
        }
        if ico_lg != 0 {
            SendMessageW(hwnd, 0x0080, 1, ico_lg); // WM_SETICON ICON_BIG
        }

        // Dark native Win11 titlebar to match Obsidian Dark surface
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32) as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );

        let win_dpi = GetDpiForWindow(hwnd).max(96);
        let scale = (win_dpi as f32) / 96.0;
        if win_dpi != sys_dpi {
            phys_w = ((CLIENT_W as f32) * scale).round() as i32;
            phys_h = ((BASE_CLIENT_H as f32) * scale).round() as i32;
            let mut wr2 = RECT::new(0, 0, phys_w, phys_h);
            if AdjustWindowRectExForDpi(&mut wr2, style, 0, ex_style, win_dpi) == 0 {
                AdjustWindowRectEx(&mut wr2, style, 0, ex_style);
            }
            let x2 = work.left + ((work.width() - wr2.width()) / 2).max(0);
            let y2 = work.top + ((work.height() - wr2.height()) / 2).max(0);
            SetWindowPos(hwnd, 0, x2, y2, wr2.width(), wr2.height(), SWP_NOZORDER | SWP_NOACTIVATE);
        }

        let wdc = GetDC(hwnd);
        let bb_dc = CreateCompatibleDC(wdc);
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = phys_w;
        bmi.bmiHeader.biHeight = -phys_h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut c_void = ptr::null_mut();
        let bb_bmp = CreateDIBSection(bb_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
        let bb_old = SelectObject(bb_dc, bb_bmp);
        ReleaseDC(hwnd, wdc);

        let ss_w = (phys_w as f32 * SUPERSAMPLE).round() as i32;
        let ss_h = (phys_h as f32 * SUPERSAMPLE).round() as i32;
        let ss_buf = vec![0u8; (ss_w * ss_h * 4) as usize];
        let fonts = OptFonts::create(scale * SUPERSAMPLE);
        let mut cfg_init = current_cfg;
        cfg_init.jpeg_quality = 100;

        let init_toggles = [
            if cfg_init.show_notifications { 1.0 } else { 0.0 },
            if cfg_init.keep_selection { 1.0 } else { 0.0 },
            if cfg_init.capture_cursor { 1.0 } else { 0.0 },
            if autostart { 1.0 } else { 0.0 },
            if cfg_init.prioritize_screenshot { 1.0 } else { 0.0 },
            if cfg_init.auto_close_shot_set { 1.0 } else { 0.0 },
            if cfg_init.hotkey_enabled { 1.0 } else { 0.0 },
            if cfg_init.multi_hotkey_enabled { 1.0 } else { 0.0 },
            if cfg_init.scroll_hotkey_enabled { 1.0 } else { 0.0 },
        ];

        OPT_HWND.with(|h| *h.borrow_mut() = hwnd);
        OPT_STATE.with(|s| {
            *s.borrow_mut() = Some(OptionsState {
                hwnd,
                bb_dc,
                bb_bmp,
                bb_old,
                w: phys_w,
                h: phys_h,
                scale,
                ss_w,
                ss_h,
                ss_buf,
                fonts,
                cfg: cfg_init,
                autostart,
                tab: PrefsTab::General,
                toggle_anim: init_toggles,
                animating: false,
                hover: None,
                tracking_leave: false,
                info_rect: INFO_ICON_FALLBACK,
                info_pinned: false,
                recording: None,
                shortcut_note: None,
                update: UpdateStatus::Idle,
                update_note_lines: Vec::new(),
                update_extra_h: 0.0,
                extra_h: 0.0,
                fade: start_fade_in.then_some(FadeKind::In { started: None }),
                fade_ticker: None,
                on_apply: callbacks.on_apply,
                on_recording_changed: callbacks.on_recording_changed,
                on_install_update: callbacks.on_install_update,
                on_fade_in_done: callbacks.on_fade_in_done,
                on_close: callbacks.on_close,
            });
        });
        RECORDING_HOTKEY.with(|f| f.set(false));

        let _ = timeBeginPeriod(1);
        SetTimer(hwnd, TIMER_ANIM, 16, ptr::null());

        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);

        if start_fade_in {
            OPT_STATE.with(|s| {
                if let Ok(mut b) = s.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        st.fade_ticker = Some(VsyncTicker::start(hwnd, WM_APP_FADE));
                    }
                }
            });
        } else if fade_in {
            if let Some(cb) = callbacks.on_fade_in_done {
                cb(hwnd);
            }
        }
        hwnd
    }
}


unsafe fn fill_rect(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, color: u32) {
    let mut brush: *mut GpBrush = ptr::null_mut();
    if GdipCreateSolidFill(color, &mut brush) == 0 && !brush.is_null() {
        GdipFillRectangle(g, brush, x, y, w, h);
        GdipDeleteBrush(brush);
    }
}

unsafe fn fill_circle(g: *mut GpGraphics, x: f32, y: f32, d: f32, color: u32) {
    let mut brush: *mut GpBrush = ptr::null_mut();
    if GdipCreateSolidFill(color, &mut brush) == 0 && !brush.is_null() {
        GdipFillEllipse(g, brush, x, y, d, d);
        GdipDeleteBrush(brush);
    }
}

unsafe fn draw_panel(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, r: f32, stroke_w: f32) {
    fill_round(g, x, y, w, h, r, COL_SURFACE_1);
    stroke_round(g, RectF::new(x, y, w, h), r, COL_HAIRLINE, stroke_w);
    let mut pen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(0x12_FFFFFF, stroke_w, UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipDrawLine(g, pen, x + r, y + stroke_w, x + w - r, y + stroke_w);
        GdipDeletePen(pen);
    }
}

unsafe fn draw_text_cached(
    g: *mut GpGraphics,
    font: *mut GpFont,
    fmt: *mut GpStringFormat,
    text: &str,
    rc: RectF,
    color: u32,
) {
    if font.is_null() || fmt.is_null() || text.is_empty() {
        return;
    }
    let mut brush: *mut GpBrush = ptr::null_mut();
    if GdipCreateSolidFill(color, &mut brush) == 0 && !brush.is_null() {
        let wtxt: Vec<u16> = text.encode_utf16().collect();
        GdipDrawString(g, wtxt.as_ptr(), wtxt.len() as i32, font, &rc, fmt, brush);
        GdipDeleteBrush(brush);
    }
}

unsafe fn measure_w(
    g: *mut GpGraphics,
    font: *mut GpFont,
    fmt: *mut GpStringFormat,
    text: &str,
) -> f32 {
    if font.is_null() || fmt.is_null() || text.is_empty() {
        return 0.0;
    }
    let wl: Vec<u16> = text.encode_utf16().collect();
    let layout = RectF { x: 0.0, y: 0.0, width: 1200.0, height: 100.0 };
    let mut bbox = RectF { x: 0.0, y: 0.0, width: 0.0, height: 0.0 };
    let mut fitted = 0i32;
    let mut lines = 0i32;
    if GdipMeasureString(g, wl.as_ptr(), wl.len() as i32, font, &layout, fmt, &mut bbox, &mut fitted, &mut lines) == 0 {
        bbox.width.ceil()
    } else {
        (text.chars().count() as f32) * 8.0
    }
}

unsafe fn fit_path_text(
    g: *mut GpGraphics,
    font: *mut GpFont,
    fmt: *mut GpStringFormat,
    path: &str,
    max_w: f32,
) -> String {
    if path.is_empty() {
        return "Pictures (default)".into();
    }
    if measure_w(g, font, fmt, path) <= max_w {
        return path.to_string();
    }
    let mut max_chars = path.chars().count().min(60);
    while max_chars > 12 {
        let candidate = ellipsize_path(path, max_chars);
        if measure_w(g, font, fmt, &candidate) <= max_w {
            return candidate;
        }
        max_chars -= 2;
    }
    ellipsize_path(path, 12)
}


unsafe fn draw_toggle(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, pos: f32, hovered: bool) {
    let off_col = if hovered { COL_TOGGLE_OFF_HOVER } else { COL_TOGGLE_OFF };
    let on_col = if hovered { COL_ACCENT_HOVER } else { COL_ACCENT };
    let track_col = lerp_color(off_col, on_col, pos.clamp(0.0, 1.0));
    fill_round(g, x, y, w, h, h * 0.5, track_col);
    let pad = (h * 0.10).round().max(2.0);
    let kd = h - pad * 2.0;
    let kx = (x + pad + (w - kd - pad * 2.0) * pos.clamp(0.0, 1.0)).round();
    fill_circle(g, kx, y + pad, kd, COL_KNOB);
}

unsafe fn draw_folder_icon(g: *mut GpGraphics, x: f32, y: f32, s: f32, color: u32) {
    let mut pen: *mut GpPen = ptr::null_mut();
    let sw = (s * 0.09).max(1.2);
    if GdipCreatePen1(color, sw, UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipSetPenStartCap(pen, LineCapRound);
        GdipSetPenEndCap(pen, LineCapRound);
        GdipSetPenLineJoin(pen, LineJoinRound);
        let l = x + s * 0.08;
        let r = x + s * 0.92;
        let t = y + s * 0.22;
        let tab_r = x + s * 0.44;
        let body_t = y + s * 0.36;
        let b = y + s * 0.84;
        GdipDrawLine(g, pen, l, t, tab_r, t);
        GdipDrawLine(g, pen, tab_r, t, x + s * 0.54, body_t);
        GdipDrawLine(g, pen, x + s * 0.54, body_t, r, body_t);
        GdipDrawLine(g, pen, r, body_t, r, b);
        GdipDrawLine(g, pen, r, b, l, b);
        GdipDrawLine(g, pen, l, b, l, t);
        GdipDeletePen(pen);
    }
}

#[derive(Clone, Copy)]
struct KeycapStyle {
    font: *mut GpFont,
    fmt: *mut GpStringFormat,
    radius: f32,
    stroke_w: f32,
    enabled: bool,
}

unsafe fn draw_keycap(g: *mut GpGraphics, rc: RectF, label: &str, style: KeycapStyle) {
    let bg = if style.enabled { COL_SURFACE_KEYCAP } else { 0xFF_22222C };
    let border = if style.enabled { COL_HAIRLINE_KEYCAP } else { COL_HAIRLINE };
    let fg = if style.enabled { COL_INK_PRIMARY } else { COL_INK_MUTED };
    if style.enabled {
        fill_round(g, rc.x, rc.y + style.stroke_w, rc.width, rc.height, style.radius, COL_KEYCAP_LIP);
    }
    fill_round(g, rc.x, rc.y, rc.width, rc.height, style.radius, bg);
    stroke_round(g, rc, style.radius, border, style.stroke_w);
    if style.enabled {
        let mut pen: *mut GpPen = ptr::null_mut();
        if GdipCreatePen1(0x16_FFFFFF, style.stroke_w, UnitPixel, &mut pen) == 0 && !pen.is_null() {
            GdipDrawLine(g, pen, rc.x + style.radius, rc.y + style.stroke_w, rc.x + rc.width - style.radius, rc.y + style.stroke_w);
            GdipDeletePen(pen);
        }
    }
    draw_text_cached(g, style.font, style.fmt, label, rc, fg);
}

/// Draws the Cishot vector logo (Monolith — Vermilion / Cream / Obsidian) scaled to square `(x, y, s)`.
pub unsafe fn draw_app_logo(g: *mut GpGraphics, x: f32, y: f32, s: f32) {
    let rad = (s * (52.0 / 224.0)).max(2.0);
    fill_round(g, x, y, s, s, rad, 0xFF_D9462B);

    let off = s * (40.0 / 224.0);
    let mid = s * (124.0 / 224.0);
    let arm = s * (60.0 / 224.0);
    let span = s * (144.0 / 224.0);
    let l_rad = (s * (8.0 / 224.0)).max(0.8);
    // Cream L-step built from two overlapping rounded bars for a crisp 90-degree inner corner
    fill_round(g, x + mid, y + off, arm, span, l_rad, 0xFF_F5F2EA);
    fill_round(g, x + off, y + mid, span, arm, l_rad, 0xFF_F5F2EA);

    let sq_rad = (s * (10.0 / 224.0)).max(1.0);
    fill_round(g, x + off, y + off, arm, arm, sq_rad, 0xFF_141418);
}

/// Renders the anti-aliased Cishot vector logo into an HICON of `size x size`.
pub unsafe fn create_app_icon(size: i32) -> HICON {
    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = size;
    bmi.bmiHeader.biHeight = -size;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let mut bits_ptr: *mut c_void = ptr::null_mut();
    let wdc = GetDC(0);
    let dc = CreateCompatibleDC(wdc);
    let hbm_color = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, 0, 0);
    ReleaseDC(0, wdc);
    if hbm_color == 0 || bits_ptr.is_null() {
        DeleteDC(dc);
        return 0;
    }

    let old = SelectObject(dc, hbm_color);
    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() {
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        let pad = (size as f32 * 0.04).max(0.5);
        draw_app_logo(g, pad, pad, (size as f32) - pad * 2.0);
        GdipDeleteGraphics(g);
    }
    SelectObject(dc, old);
    DeleteDC(dc);

    let mask_stride = (((size + 31) / 32) * 4) as usize;
    let mask_bytes = vec![0u8; mask_stride * (size as usize)];
    let hbm_mask = CreateBitmap(size, size, 1, 1, mask_bytes.as_ptr() as *const c_void);

    let info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: hbm_mask,
        hbmColor: hbm_color,
    };
    let icon = CreateIconIndirect(&info);
    DeleteObject(hbm_color);
    DeleteObject(hbm_mask);
    icon
}

unsafe fn draw_info_badge(
    g: *mut GpGraphics,
    font: *mut GpFont,
    fmt: *mut GpStringFormat,
    circle: (f32, f32, f32),
    stroke_w: f32,
    active: bool,
) {
    let (x, y, d) = circle;
    let bg = if active { COL_RECORD_BG } else { COL_SURFACE_KEYCAP };
    let border = if active { COL_ACCENT } else { COL_HAIRLINE_KEYCAP };
    let fg = if active { COL_RECORD_TEXT } else { COL_INK_SECONDARY };
    fill_circle(g, x, y, d, bg);
    let mut pen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(border, stroke_w, UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipDrawEllipse(g, pen, x, y, d, d);
        GdipDeletePen(pen);
    }
    draw_text_cached(g, font, fmt, "!", RectF::new(x, y, d, d), fg);
}

unsafe fn draw_info_tooltip(
    g: *mut GpGraphics,
    fonts: &OptFonts,
    icon_top_y: f32,
    rs: f32,
    line_w: f32,
) {
    let title = "Prioritize screenshot";
    let lines = [
        "ON: Runs Cishot as administrator so the shortcut works",
        "over Task Manager, admin apps, and open Preferences.",
        "OFF: Removes administrator access (elevated startup is",
        "removed now; restart Cishot to drop the current session).",
    ];
    let pad_x = (13.0 * rs).round();
    let pad_y = (10.0 * rs).round();
    let title_h = (19.0 * rs).round();
    let line_h = (17.0 * rs).round();
    let max_lw = lines
        .iter()
        .map(|l| measure_w(g, fonts.meta, fonts.fmt_near, l))
        .fold(measure_w(g, fonts.body_bold, fonts.fmt_near, title), f32::max);
    let tw = (max_lw + pad_x * 2.0).ceil();
    let th = pad_y * 2.0 + title_h + (4.0 * rs).round() + (lines.len() as f32) * line_h;
    let margin = (MARGIN_X * rs).round();
    let full_w = (CLIENT_W as f32 * rs).round();
    let tx = ((CARD_X + 8.0) * rs).clamp(margin, (full_w - margin - tw).max(margin)).round();
    let ty = (icon_top_y - th - (8.0 * rs).round()).max((8.0 * rs).round()).round();
    let rad = (8.0 * rs).max(2.0);

    fill_round(g, tx - line_w * 1.5, ty + line_w * 3.5, tw + line_w * 3.0, th, rad + line_w, 0x3A_000000);
    fill_round(g, tx - line_w * 0.5, ty + line_w * 1.5, tw + line_w, th, rad, 0x55_000000);
    fill_round(g, tx, ty, tw, th, rad, COL_SURFACE_2);
    stroke_round(g, RectF::new(tx, ty, tw, th), rad, COL_HAIRLINE_KEYCAP, line_w);
    let mut sheen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(0x16_FFFFFF, line_w, UnitPixel, &mut sheen) == 0 && !sheen.is_null() {
        GdipDrawLine(g, sheen, tx + rad, ty + line_w, tx + tw - rad, ty + line_w);
        GdipDeletePen(sheen);
    }

    draw_text_cached(
        g,
        fonts.body_bold,
        fonts.fmt_near,
        title,
        RectF::new(tx + pad_x, ty + pad_y, tw - pad_x * 2.0, title_h),
        COL_INK_PRIMARY,
    );
    let mut ly = ty + pad_y + title_h + (4.0 * rs).round();
    for line in lines {
        draw_text_cached(
            g,
            fonts.meta,
            fonts.fmt_near,
            line,
            RectF::new(tx + pad_x, ly, tw - pad_x * 2.0, line_h),
            COL_INK_SECONDARY,
        );
        ly += line_h;
    }
}

unsafe fn fit_single_line(
    g: *mut GpGraphics,
    font: *mut GpFont,
    fmt: *mut GpStringFormat,
    text: &str,
    max_w: f32,
) -> String {
    if measure_w(g, font, fmt, text) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut len = chars.len();
    while len > 4 {
        len -= 1;
        let cand: String = chars[..len].iter().collect::<String>() + "...";
        if measure_w(g, font, fmt, &cand) <= max_w {
            return cand;
        }
    }
    "...".to_string()
}

unsafe fn wrap_note_lines(
    g: *mut GpGraphics,
    font: *mut GpFont,
    fmt: *mut GpStringFormat,
    notes: &[String],
    max_w: f32,
    max_lines: usize,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut truncated = false;
    'outer: for item in notes {
        let mut current = String::new();
        for word in item.split_whitespace() {
            let cand = if current.is_empty() {
                word.to_string()
            } else {
                format!("{} {}", current, word)
            };
            if measure_w(g, font, fmt, &cand) <= max_w || current.is_empty() {
                current = cand;
            } else {
                out.push(current);
                if out.len() >= max_lines {
                    truncated = true;
                    break 'outer;
                }
                current = format!("  {}", word);
            }
        }
        if !current.is_empty() {
            out.push(current);
            if out.len() >= max_lines {
                break;
            }
        }
    }
    if truncated && !out.is_empty() {
        let last = out.pop().unwrap_or_default();
        out.push(fit_single_line(g, font, fmt, &format!("{}...", last.trim_end()), max_w));
    }
    out
}

unsafe fn measure_note_lines(fonts: &OptFonts, notes: &[String], scale: f32) -> Vec<String> {
    let mut tmp_px = [0u8; 4];
    let mut bmp: *mut GpBitmap = ptr::null_mut();
    if GdipCreateBitmapFromScan0(1, 1, 4, PixelFormat32bppARGB, tmp_px.as_mut_ptr(), &mut bmp) != 0
        || bmp.is_null()
    {
        return notes.iter().take(MAX_NOTE_LINES).cloned().collect();
    }
    let mut g: *mut GpGraphics = ptr::null_mut();
    let lines = if GdipGetImageGraphicsContext(bmp, &mut g) == 0 && !g.is_null() {
        let max_w = (INNER_W * scale).round() * SUPERSAMPLE;
        let res = wrap_note_lines(g, fonts.meta, fonts.fmt_near, notes, max_w, MAX_NOTE_LINES);
        GdipDeleteGraphics(g);
        res
    } else {
        notes.iter().take(MAX_NOTE_LINES).cloned().collect()
    };
    GdipDisposeImage(bmp);
    lines
}

unsafe fn resize_options_window(st: &mut OptionsState, new_extra_h: f32) {
    if (st.extra_h - new_extra_h).abs() < 0.5 {
        return;
    }
    st.extra_h = new_extra_h;
    let phys_w = ((CLIENT_W as f32) * st.scale).round() as i32;
    let phys_h = (((BASE_CLIENT_H as f32) + st.extra_h) * st.scale).round() as i32;
    st.w = phys_w;
    st.h = phys_h;
    st.ss_w = (phys_w as f32 * SUPERSAMPLE).round() as i32;
    st.ss_h = (phys_h as f32 * SUPERSAMPLE).round() as i32;
    st.ss_buf = vec![0u8; (st.ss_w * st.ss_h * 4) as usize];

    if st.bb_dc != 0 {
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = phys_w;
        bmi.bmiHeader.biHeight = -phys_h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut c_void = ptr::null_mut();
        let new_bmp = CreateDIBSection(st.bb_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
        if new_bmp != 0 {
            let prev = SelectObject(st.bb_dc, new_bmp);
            if prev != 0 && prev != st.bb_old {
                DeleteObject(prev);
            }
            st.bb_bmp = new_bmp;
        }
    }

    let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
    let ex_style = WS_EX_DLGMODALFRAME | WS_EX_LAYERED;
    let dpi = GetDpiForWindow(st.hwnd).max(96);
    let mut wr = RECT::new(0, 0, phys_w, phys_h);
    if AdjustWindowRectExForDpi(&mut wr, style, 0, ex_style, dpi) == 0 {
        AdjustWindowRectEx(&mut wr, style, 0, ex_style);
    }
    let mut cur = RECT::default();
    GetWindowRect(st.hwnd, &mut cur);
    let sh = GetSystemMetrics(1);
    let new_win_h = wr.height();
    let new_y = cur.top.min((sh - new_win_h - 48).max(0));
    SetWindowPos(
        st.hwnd,
        0,
        cur.left,
        new_y,
        wr.width(),
        new_win_h,
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
}

struct OptionsView<'a> {
    cfg: &'a Config,
    tab: PrefsTab,
    toggle_anim: &'a [f32; 9],
    hover: Option<HitId>,
    info_pinned: bool,
    recording: Option<RecordTarget>,
    shortcut_note: Option<&'a str>,
    update: &'a UpdateStatus,
    note_lines: &'a [String],
    extra_h: f32,
    scale: f32,
}

struct HotkeyWellSpec<'a> {
    keys: &'a [String],
    enabled: bool,
    hovered: bool,
    recording: bool,
    compact: bool,
    rs: f32,
    line_w: f32,
}

unsafe fn draw_hotkey_well(
    g: *mut GpGraphics,
    fonts: &OptFonts,
    rc: RectF,
    spec: HotkeyWellSpec<'_>,
) {
    let HotkeyWellSpec {
        keys,
        enabled,
        hovered,
        recording,
        compact,
        rs,
        line_w,
    } = spec;
    let bg = if !enabled {
        COL_WELL_DEEP
    } else if recording {
        COL_RECORD_BG
    } else if hovered {
        COL_SURFACE_HOVER
    } else {
        COL_SURFACE_2
    };
    let border = if !enabled {
        COL_HAIRLINE
    } else if recording {
        COL_ACCENT
    } else if hovered {
        COL_HAIRLINE_KEYCAP
    } else {
        COL_HAIRLINE_STRONG
    };
    let radius = (if compact { 6.0 } else { 7.0 } * rs).max(2.0);
    fill_round(g, rc.x, rc.y, rc.width, rc.height, radius, bg);
    stroke_round(g, rc, radius, border, if recording { 1.5 * line_w } else { line_w });

    if recording {
        let lbl = if compact { "Press key..." } else { "Press any key..." };
        draw_text_cached(
            g,
            if compact { fonts.key_sm } else { fonts.body_bold },
            fonts.fmt_center,
            lbl,
            rc,
            COL_RECORD_TEXT,
        );
        return;
    }
    if keys.is_empty() {
        draw_text_cached(
            g,
            if compact { fonts.meta } else { fonts.body },
            fonts.fmt_center,
            if compact { "—" } else { "Not set" },
            rc,
            COL_INK_MUTED,
        );
        return;
    }
    let kh = (if compact { 18.0 } else { 22.0 } * rs).round();
    let kpad_x = (if compact { 5.0 } else { 8.0 } * rs).round();
    let kmin_w = (if compact { 20.0 } else { 30.0 } * rs).round();
    let plus_w = (if compact { 11.0 } else { 14.0 } * rs).round();
    let kfont = if compact { fonts.key_sm } else { fonts.key };
    let plus_font = if compact { fonts.key_sm } else { fonts.meta };
    let widths: Vec<f32> = keys
        .iter()
        .map(|k| (measure_w(g, kfont, fonts.fmt_center, k) + kpad_x * 2.0).max(kmin_w))
        .collect();
    let total_w: f32 = widths.iter().sum::<f32>() + plus_w * (keys.len().saturating_sub(1) as f32);
    if total_w > rc.width - (8.0 * rs).round() {
        let joined = keys.join(" + ");
        let fitted = fit_single_line(g, fonts.key_sm, fonts.fmt_center, &joined, rc.width - (8.0 * rs).round());
        draw_text_cached(
            g,
            fonts.key_sm,
            fonts.fmt_center,
            &fitted,
            rc,
            if enabled { COL_INK_PRIMARY } else { COL_INK_MUTED },
        );
        return;
    }
    let mut kx = (rc.x + (rc.width - total_w) * 0.5).round();
    let ky = (rc.y + (rc.height - kh) * 0.5).round();
    let kstyle = KeycapStyle {
        font: kfont,
        fmt: fonts.fmt_center,
        radius: (if compact { 4.0 } else { 5.0 } * rs).max(2.0),
        stroke_w: line_w,
        enabled,
    };
    for (i, (k, kw)) in keys.iter().zip(widths.iter()).enumerate() {
        if i > 0 {
            draw_text_cached(
                g,
                plus_font,
                fonts.fmt_center,
                "+",
                RectF::new(kx, ky, plus_w, kh),
                if enabled { COL_INK_SECONDARY } else { COL_INK_MUTED },
            );
            kx += plus_w;
        }
        draw_keycap(g, RectF::new(kx, ky, *kw, kh), k, kstyle);
        kx += *kw;
    }
}

unsafe fn draw_delete_btn(
    g: *mut GpGraphics,
    rc: RectF,
    hovered: bool,
    rs: f32,
    line_w: f32,
) {
    let bg = if hovered { COL_DANGER_BG } else { COL_SURFACE_2 };
    let border = if hovered { COL_DANGER_BORDER } else { COL_HAIRLINE };
    let fg = if hovered { COL_DANGER_TEXT } else { COL_INK_MUTED };
    let r = (5.0 * rs).max(2.0);
    fill_round(g, rc.x, rc.y, rc.width, rc.height, r, bg);
    stroke_round(g, rc, r, border, line_w);
    let cx = rc.x + rc.width * 0.5;
    let cy = rc.y + rc.height * 0.5;
    let d = (4.0 * rs).max(3.0);
    let mut pen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(fg, (1.4 * rs).max(1.2), UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipDrawLine(g, pen, cx - d, cy - d, cx + d, cy + d);
        GdipDrawLine(g, pen, cx + d, cy - d, cx - d, cy + d);
        GdipDeletePen(pen);
    }
}

unsafe fn paint_options_surface(g: *mut GpGraphics, fonts: &OptFonts, view: OptionsView<'_>) -> RectFBox {
    let line_w = SUPERSAMPLE;
    let rs = view.scale * SUPERSAMPLE;
    let sx = |v: f32| (v * view.scale).round() * SUPERSAMPLE;
    let sr = |v: f32| (v * rs).max(2.0);
    let box_rc = |b: RectFBox| RectF::new(sx(b.x), sx(b.y), sx(b.w), sx(b.h));
    let full_w = sx(CLIENT_W as f32);
    let full_h = sx((BASE_CLIENT_H as f32) + view.extra_h);

    GdipSetSmoothingMode(g, SmoothingModeHighQuality);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);
    GdipSetTextRenderingHint(g, TextRenderingHintAntiAlias);

    fill_rect(g, 0.0, 0.0, full_w, full_h, COL_BG);

    draw_app_logo(g, sx(MARGIN_X), sx(22.0), sx(32.0));
    draw_text_cached(
        g,
        fonts.title,
        fonts.fmt_near,
        "Cishot",
        RectF::new(sx(68.0), sx(19.0), sx(240.0), sx(23.0)),
        COL_INK_PRIMARY,
    );
    draw_text_cached(
        g,
        fonts.meta,
        fonts.fmt_near,
        "Preferences",
        RectF::new(sx(68.0), sx(40.0), sx(240.0), sx(16.0)),
        COL_INK_MUTED,
    );
    let ver = format!("v{}", CURRENT_VERSION);
    let ver_w = measure_w(g, fonts.meta, fonts.fmt_near, &ver) + 2.0;
    draw_text_cached(
        g,
        fonts.meta,
        fonts.fmt_near,
        &ver,
        RectF::new(sx(CARD_X + CARD_W) - ver_w, sx(28.0), ver_w, sx(20.0)),
        COL_INK_MUTED,
    );

    fill_rect(g, sx(CARD_X), sx(HEADER_DIV_Y), sx(CARD_W), line_w, COL_HAIRLINE);

    // Segmented tab bar (General | Shortcuts)
    let tab_track = box_rc(TAB_TRACK);
    fill_round(g, tab_track.x, tab_track.y, tab_track.width, tab_track.height, sr(8.0), COL_WELL_DEEP);
    stroke_round(g, tab_track, sr(8.0), COL_HAIRLINE, line_w);
    for (box_r, label, tab_kind, hid) in [
        (TAB_GENERAL_BOX, "General", PrefsTab::General, HitId::TabGeneral),
        (TAB_SHORTCUTS_BOX, "Shortcuts", PrefsTab::Shortcuts, HitId::TabShortcuts),
    ] {
        let active = view.tab == tab_kind;
        let hov = view.hover == Some(hid);
        let rc = box_rc(box_r);
        if active {
            fill_round(g, rc.x, rc.y, rc.width, rc.height, sr(6.0), COL_SURFACE_KEYCAP);
            stroke_round(g, rc, sr(6.0), COL_HAIRLINE_KEYCAP, line_w);
        } else if hov {
            fill_round(g, rc.x, rc.y, rc.width, rc.height, sr(6.0), 0xFF_22222C);
        }
        draw_text_cached(
            g,
            if active { fonts.body_bold } else { fonts.body },
            fonts.fmt_center,
            label,
            rc,
            if active { COL_INK_PRIMARY } else { COL_INK_SECONDARY },
        );
    }

    let mut info_rect_log = INFO_ICON_FALLBACK;
    let mut info_top_px = 0.0f32;
    let info_active = view.tab == PrefsTab::General
        && (view.info_pinned || view.hover == Some(HitId::InfoPrioritize));

    if view.tab == PrefsTab::General {
        draw_text_cached(
            g,
            fonts.section,
            fonts.fmt_near,
            "Behavior",
            RectF::new(sx(CARD_X + 2.0), sx(BEHAVIOR_LABEL_Y), sx(200.0), sx(16.0)),
            COL_INK_SECONDARY,
        );
        draw_panel(g, sx(CARD_X), sx(GENERAL_Y), sx(CARD_W), sx(GENERAL_H), sr(10.0), line_w);

        let general_rows: [(&str, HitId); GENERAL_ROWS] = [
            ("Show notifications after copy or save", HitId::ToggleNotify),
            ("Remember last capture area", HitId::ToggleKeepSel),
            ("Include mouse cursor", HitId::ToggleCursor),
            ("Launch on Windows startup", HitId::ToggleAutostart),
            ("Prioritize screenshot", HitId::TogglePrioritize),
            ("Auto-close shot set after copy or save", HitId::ToggleAutoCloseShotSet),
        ];
        for (i, (label, id)) in general_rows.iter().enumerate() {
            let hovered = view.hover == Some(*id);
            let ry = GENERAL_Y + (i as f32) * ROW_H;
            if hovered {
                let hr = row_hit_rect(i);
                fill_round(g, sx(hr.x), sx(hr.y), sx(hr.w), sx(hr.h), sr(6.0), COL_SURFACE_HOVER);
            }
            draw_text_cached(
                g,
                fonts.body,
                fonts.fmt_near,
                label,
                RectF::new(sx(INNER_L), sx(ry), sx(460.0), sx(ROW_H)),
                COL_INK_PRIMARY,
            );
            if *id == HitId::TogglePrioritize {
                let lw_px = measure_w(g, fonts.body, fonts.fmt_near, label);
                let ix_px = sx(INNER_L) + lw_px + (8.0 * rs).round();
                let id_px = (INFO_ICON_D * rs).round();
                let iy_px = sx(ry) + ((sx(ROW_H) - id_px) * 0.5).round();
                draw_info_badge(g, fonts.key_sm, fonts.fmt_center, (ix_px, iy_px, id_px), line_w, info_active);
                let ix_log = ix_px / rs;
                let iy_log = iy_px / rs;
                info_rect_log = RectFBox::new(ix_log - 4.0, iy_log - 4.0, INFO_ICON_D + 8.0, INFO_ICON_D + 8.0);
                info_top_px = iy_px;
            }
            let tr = row_toggle_rect(i);
            draw_toggle(g, sx(tr.x), sx(tr.y), sx(tr.w), sx(tr.h), view.toggle_anim[i], hovered);
            if i + 1 < GENERAL_ROWS {
                fill_rect(g, sx(INNER_L), sx(ry + ROW_H), sx(INNER_W), line_w, COL_HAIRLINE_ROW);
            }
        }

        draw_text_cached(
            g,
            fonts.section,
            fonts.fmt_near,
            "Output",
            RectF::new(sx(CARD_X + 2.0), sx(OUTPUT_LABEL_Y), sx(200.0), sx(16.0)),
            COL_INK_SECONDARY,
        );
        draw_panel(g, sx(CARD_X), sx(OUTPUT_Y), sx(CARD_W), sx(OUTPUT_H), sr(10.0), line_w);

        let path_rc = box_rc(PATH_BOX);
        fill_round(g, path_rc.x, path_rc.y, path_rc.width, path_rc.height, sr(7.0), COL_SURFACE_2);
        stroke_round(g, path_rc, sr(7.0), COL_HAIRLINE_STRONG, line_w);
        draw_folder_icon(g, sx(PATH_BOX.x + 10.0), sx(PATH_BOX.y + 9.0), sx(14.0), COL_INK_SECONDARY);
        let path_text_x = sx(PATH_BOX.x + 30.0);
        let path_text_w = sx(PATH_BOX.w - 40.0);
        let shown_dir = fit_path_text(g, fonts.body, fonts.fmt_near, &view.cfg.save_dir, path_text_w);
        draw_text_cached(
            g,
            fonts.body,
            fonts.fmt_near,
            &shown_dir,
            RectF::new(path_text_x, path_rc.y, path_text_w, path_rc.height),
            COL_INK_PRIMARY,
        );

        let rs_hover = view.hover == Some(HitId::ResetDir);
        let rs_rc = box_rc(BTN_RESET_DIR);
        fill_round(g, rs_rc.x, rs_rc.y, rs_rc.width, rs_rc.height, sr(7.0), if rs_hover { COL_SURFACE_HOVER } else { COL_SURFACE_2 });
        stroke_round(g, rs_rc, sr(7.0), if rs_hover { COL_HAIRLINE_KEYCAP } else { COL_HAIRLINE_STRONG }, line_w);
        draw_text_cached(g, fonts.body, fonts.fmt_center, "Reset", rs_rc, COL_INK_SECONDARY);

        let br_hover = view.hover == Some(HitId::BrowseDir);
        let br_rc = box_rc(BTN_BROWSE);
        fill_round(g, br_rc.x, br_rc.y, br_rc.width, br_rc.height, sr(7.0), if br_hover { COL_SURFACE_HOVER } else { COL_SURFACE_2 });
        stroke_round(g, br_rc, sr(7.0), if br_hover { COL_HAIRLINE_KEYCAP } else { COL_HAIRLINE_STRONG }, line_w);
        draw_text_cached(g, fonts.body_bold, fonts.fmt_center, "Browse", br_rc, COL_INK_PRIMARY);

        let next_name = next_screenshot_name(&view.cfg.save_dir, view.cfg.save_format.ext());
        let prefix = "Next file: ";
        let prefix_w = measure_w(g, fonts.meta, fonts.fmt_near, prefix);
        draw_text_cached(
            g,
            fonts.meta,
            fonts.fmt_near,
            prefix,
            RectF::new(sx(INNER_L + 2.0), sx(470.0), prefix_w + 4.0, sx(15.0)),
            COL_INK_MUTED,
        );
        draw_text_cached(
            g,
            fonts.meta,
            fonts.fmt_near,
            &next_name,
            RectF::new(sx(INNER_L + 2.0) + prefix_w, sx(470.0), sx(INNER_W) - prefix_w, sx(15.0)),
            COL_INK_SECONDARY,
        );
        draw_text_cached(
            g,
            fonts.meta,
            fonts.fmt_near,
            "Continues where your screenshot folder left off.",
            RectF::new(sx(INNER_L + 2.0), sx(485.0), sx(INNER_W), sx(15.0)),
            COL_INK_MUTED,
        );

        fill_rect(g, sx(INNER_L), sx(OUTPUT_Y + OUTPUT_ROW1_H), sx(INNER_W), line_w, COL_HAIRLINE_ROW);

        let fmt_label = "Save format";
        let fmt_lw = measure_w(g, fonts.body, fonts.fmt_near, fmt_label);
        draw_text_cached(
            g,
            fonts.body,
            fonts.fmt_near,
            fmt_label,
            RectF::new(sx(INNER_L), sx(OUTPUT_Y + OUTPUT_ROW1_H), fmt_lw + 4.0, sx(OUTPUT_ROW2_H)),
            COL_INK_PRIMARY,
        );
        draw_text_cached(
            g,
            fonts.meta,
            fonts.fmt_near,
            "· max quality",
            RectF::new(sx(INNER_L) + fmt_lw + sx(6.0), sx(OUTPUT_Y + OUTPUT_ROW1_H), sx(120.0), sx(OUTPUT_ROW2_H)),
            COL_INK_MUTED,
        );

        let track_rc = box_rc(FMT_TRACK);
        fill_round(g, track_rc.x, track_rc.y, track_rc.width, track_rc.height, sr(7.0), COL_WELL_DEEP);
        stroke_round(g, track_rc, sr(7.0), COL_HAIRLINE, line_w);

        let segs: [(RectFBox, &str, SaveFormat, HitId); 3] = [
            (FMT_PNG_BOX, "PNG", SaveFormat::Png, HitId::FmtPng),
            (FMT_JPG_BOX, "JPEG", SaveFormat::Jpeg, HitId::FmtJpg),
            (FMT_BMP_BOX, "BMP", SaveFormat::Bmp, HitId::FmtBmp),
        ];
        for (box_r, label, fmt_kind, hid) in segs {
            let active = view.cfg.save_format == fmt_kind;
            let hov = view.hover == Some(hid);
            let seg_rc = box_rc(box_r);
            if active {
                fill_round(g, seg_rc.x, seg_rc.y, seg_rc.width, seg_rc.height, sr(5.0), COL_SURFACE_KEYCAP);
                stroke_round(g, seg_rc, sr(5.0), COL_HAIRLINE_KEYCAP, line_w);
            } else if hov {
                fill_round(g, seg_rc.x, seg_rc.y, seg_rc.width, seg_rc.height, sr(5.0), 0xFF_22222C);
            }
            draw_text_cached(
                g,
                if active { fonts.body_bold } else { fonts.body },
                fonts.fmt_center,
                label,
                seg_rc,
                if active { COL_INK_PRIMARY } else { COL_INK_SECONDARY },
            );
        }

        draw_text_cached(
            g,
            fonts.section,
            fonts.fmt_near,
            "Updates",
            RectF::new(sx(CARD_X + 2.0), sx(UPDATES_LABEL_Y), sx(200.0), sx(16.0)),
            COL_INK_SECONDARY,
        );
        let updates_h = UPDATES_ROW_H + view.extra_h;
        draw_panel(g, sx(CARD_X), sx(UPDATES_Y), sx(CARD_W), sx(updates_h), sr(10.0), line_w);

        let status_max_w = sx(BTN_UPDATE.x - INNER_L - 12.0);
        let (title_text, sub_text, title_color, btn_label, btn_primary, btn_enabled, progress_frac) =
            match view.update {
                UpdateStatus::Idle => (
                    format!("Current version v{}", CURRENT_VERSION),
                    None,
                    COL_INK_PRIMARY,
                    "Check updates",
                    false,
                    true,
                    None,
                ),
                UpdateStatus::Checking => (
                    "Checking GitHub releases...".to_string(),
                    None,
                    COL_INK_SECONDARY,
                    "Checking...",
                    false,
                    false,
                    None,
                ),
                UpdateStatus::UpToDate => (
                    format!("Up to date · v{}", CURRENT_VERSION),
                    None,
                    COL_INK_PRIMARY,
                    "Check again",
                    false,
                    true,
                    None,
                ),
                UpdateStatus::Available(rel) => {
                    let sz = format_bytes_mb(rel.size);
                    let sub = if sz.is_empty() {
                        Some(format!("Ready to install from GitHub ({})", rel.tag))
                    } else {
                        Some(format!("{} · auto-installs from GitHub", sz))
                    };
                    (
                        format!("Update available · v{}", rel.version),
                        sub,
                        COL_INK_PRIMARY,
                        "Update",
                        true,
                        true,
                        None,
                    )
                }
                UpdateStatus::Downloading { release, received, total } => {
                    let denom = (*total).max(release.size);
                    let frac = if denom > 0 {
                        (*received as f32 / denom as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let pct = (frac * 100.0).round() as u32;
                    (
                        format!("Downloading v{} · {}%", release.version, pct),
                        None,
                        COL_INK_PRIMARY,
                        "Downloading",
                        false,
                        false,
                        Some(frac),
                    )
                }
                UpdateStatus::Installing => (
                    "Starting installer...".to_string(),
                    Some("Cishot will restart automatically.".to_string()),
                    COL_INK_PRIMARY,
                    "Installing...",
                    false,
                    false,
                    Some(1.0),
                ),
                UpdateStatus::Error(msg) => (
                    "Update failed".to_string(),
                    Some(msg.clone()),
                    COL_INK_PRIMARY,
                    "Retry",
                    false,
                    true,
                    None,
                ),
            };

        if let Some(frac) = progress_frac {
            draw_text_cached(
                g,
                fonts.body,
                fonts.fmt_near,
                &title_text,
                RectF::new(sx(INNER_L), sx(UPDATES_Y + 8.0), status_max_w, sx(20.0)),
                title_color,
            );
            let bar_x = sx(INNER_L);
            let bar_y = sx(UPDATES_Y + 34.0);
            let bar_w = status_max_w;
            let bar_h = sx(5.0);
            fill_round(g, bar_x, bar_y, bar_w, bar_h, bar_h * 0.5, COL_WELL_DEEP);
            let fill_w = (bar_w * frac).max(if frac > 0.0 { bar_h } else { 0.0 });
            if fill_w > 0.0 {
                fill_round(g, bar_x, bar_y, fill_w, bar_h, bar_h * 0.5, COL_ACCENT);
            }
        } else if let Some(sub) = sub_text {
            draw_text_cached(
                g,
                fonts.body_bold,
                fonts.fmt_near,
                &title_text,
                RectF::new(sx(INNER_L), sx(UPDATES_Y + 8.0), status_max_w, sx(19.0)),
                title_color,
            );
            let fitted_sub = fit_single_line(g, fonts.meta, fonts.fmt_near, &sub, status_max_w);
            draw_text_cached(
                g,
                fonts.meta,
                fonts.fmt_near,
                &fitted_sub,
                RectF::new(sx(INNER_L), sx(UPDATES_Y + 26.0), status_max_w, sx(18.0)),
                COL_INK_MUTED,
            );
        } else {
            draw_text_cached(
                g,
                fonts.body,
                fonts.fmt_near,
                &title_text,
                RectF::new(sx(INNER_L), sx(UPDATES_Y), status_max_w, sx(UPDATES_ROW_H)),
                title_color,
            );
        }

        let upd_hover = btn_enabled && view.hover == Some(HitId::BtnUpdate);
        let upd_rc = box_rc(BTN_UPDATE);
        if btn_primary && btn_enabled {
            fill_round(
                g,
                upd_rc.x,
                upd_rc.y,
                upd_rc.width,
                upd_rc.height,
                sr(7.0),
                if upd_hover { COL_PRIMARY_BTN_HOVER } else { COL_PRIMARY_BTN },
            );
            draw_text_cached(g, fonts.body_bold, fonts.fmt_center, btn_label, upd_rc, COL_PRIMARY_BTN_INK);
        } else {
            fill_round(
                g,
                upd_rc.x,
                upd_rc.y,
                upd_rc.width,
                upd_rc.height,
                sr(7.0),
                if !btn_enabled {
                    COL_WELL_DEEP
                } else if upd_hover {
                    COL_SURFACE_HOVER
                } else {
                    COL_SURFACE_2
                },
            );
            stroke_round(
                g,
                upd_rc,
                sr(7.0),
                if !btn_enabled {
                    COL_HAIRLINE
                } else if upd_hover {
                    COL_HAIRLINE_KEYCAP
                } else {
                    COL_HAIRLINE_STRONG
                },
                line_w,
            );
            draw_text_cached(
                g,
                fonts.body,
                fonts.fmt_center,
                btn_label,
                upd_rc,
                if btn_enabled { COL_INK_PRIMARY } else { COL_INK_MUTED },
            );
        }

        if !view.note_lines.is_empty() && view.extra_h > 0.0 {
            let div_y = UPDATES_Y + UPDATES_ROW_H;
            fill_rect(g, sx(INNER_L), sx(div_y), sx(INNER_W), line_w, COL_HAIRLINE_ROW);
            draw_text_cached(
                g,
                fonts.body_bold,
                fonts.fmt_near,
                "What's new",
                RectF::new(sx(INNER_L), sx(div_y + 5.0), sx(200.0), sx(17.0)),
                COL_INK_PRIMARY,
            );
            let mut ny = div_y + 23.0;
            for line in view.note_lines {
                draw_text_cached(
                    g,
                    fonts.meta,
                    fonts.fmt_near,
                    line,
                    RectF::new(sx(INNER_L), sx(ny), sx(INNER_W), sx(NOTE_LINE_H)),
                    COL_INK_SECONDARY,
                );
                ny += NOTE_LINE_H;
            }
        }
    } else {
        draw_text_cached(
            g,
            fonts.section,
            fonts.fmt_near,
            "Global shortcuts",
            RectF::new(sx(CARD_X + 2.0), sx(SC_GLOBAL_LABEL_Y), sx(220.0), sx(16.0)),
            COL_INK_SECONDARY,
        );
        draw_panel(g, sx(CARD_X), sx(SC_GLOBAL_Y), sx(CARD_W), sx(SC_GLOBAL_H), sr(10.0), line_w);

        let global_rows = [
            (
                "Capture screenshot",
                view.cfg.hotkey_enabled,
                6,
                HitId::ToggleHotkey,
                HitId::CaptureHotkeyBox,
                HitId::ClearCaptureHotkey,
                SC_CAP_BOX,
                SC_CAP_DEL,
                RecordTarget::GlobalCapture,
                hotkey_keys(view.cfg.hotkey_mods, view.cfg.hotkey_vk),
            ),
            (
                "Multi-screenshot",
                view.cfg.multi_hotkey_enabled,
                7,
                HitId::ToggleMultiHotkey,
                HitId::MultiHotkeyBox,
                HitId::ClearMultiHotkey,
                SC_MULTI_BOX,
                SC_MULTI_DEL,
                RecordTarget::GlobalMulti,
                hotkey_keys(view.cfg.multi_hotkey_mods, view.cfg.multi_hotkey_vk),
            ),
            (
                "Long screenshot",
                view.cfg.scroll_hotkey_enabled,
                8,
                HitId::ToggleScrollHotkey,
                HitId::ScrollHotkeyBox,
                HitId::ClearScrollHotkey,
                SC_SCROLL_BOX,
                SC_SCROLL_DEL,
                RecordTarget::GlobalScroll,
                hotkey_keys(view.cfg.scroll_hotkey_mods, view.cfg.scroll_hotkey_vk),
            ),
        ];
        let global_count = global_rows.len();
        for (i, (label, enabled, anim_idx, tog_hit, box_hit, del_hit, box_spec, del_spec, target, keys)) in
            global_rows.iter().enumerate()
        {
            let ry = SC_GLOBAL_Y + (i as f32) * SC_GLOBAL_ROW_H;
            let tr = sc_global_toggle_rect(i);
            draw_toggle(
                g,
                sx(tr.x),
                sx(tr.y),
                sx(tr.w),
                sx(tr.h),
                view.toggle_anim[*anim_idx],
                view.hover == Some(*tog_hit),
            );
            draw_text_cached(
                g,
                fonts.body,
                fonts.fmt_near,
                label,
                RectF::new(sx(INNER_L + TOGGLE_W + 12.0), sx(ry), sx(280.0), sx(SC_GLOBAL_ROW_H)),
                if *enabled { COL_INK_PRIMARY } else { COL_INK_MUTED },
            );
            let is_rec = view.recording == Some(*target);
            let well_active = *enabled
                || is_rec
                || (*target != RecordTarget::GlobalCapture && keys.is_empty());
            draw_hotkey_well(
                g,
                fonts,
                box_rc(*box_spec),
                HotkeyWellSpec {
                    keys,
                    enabled: well_active,
                    hovered: view.hover == Some(*box_hit),
                    recording: is_rec,
                    compact: false,
                    rs,
                    line_w,
                },
            );
            if !keys.is_empty() {
                draw_delete_btn(g, box_rc(*del_spec), view.hover == Some(*del_hit), rs, line_w);
            }
            if i + 1 < global_count {
                fill_rect(g, sx(INNER_L), sx(ry + SC_GLOBAL_ROW_H), sx(INNER_W), line_w, COL_HAIRLINE_ROW);
            }
        }

        draw_text_cached(
            g,
            fonts.section,
            fonts.fmt_near,
            "Toolbar shortcuts",
            RectF::new(sx(CARD_X + 2.0), sx(SC_TB_LABEL_Y), sx(220.0), sx(16.0)),
            COL_INK_SECONDARY,
        );
        let rst_hov = view.hover == Some(HitId::BtnResetShortcuts);
        let rst_rc = box_rc(BTN_RESET_SHORTCUTS);
        fill_round(
            g,
            rst_rc.x,
            rst_rc.y,
            rst_rc.width,
            rst_rc.height,
            sr(6.0),
            if rst_hov { COL_SURFACE_HOVER } else { COL_SURFACE_2 },
        );
        stroke_round(
            g,
            rst_rc,
            sr(6.0),
            if rst_hov { COL_HAIRLINE_KEYCAP } else { COL_HAIRLINE_STRONG },
            line_w,
        );
        draw_text_cached(g, fonts.meta, fonts.fmt_center, "Reset defaults", rst_rc, COL_INK_SECONDARY);

        draw_panel(g, sx(CARD_X), sx(SC_TB_Y), sx(CARD_W), sx(SC_TB_H), sr(10.0), line_w);
        fill_rect(
            g,
            sx(CARD_X + CARD_W * 0.5),
            sx(SC_TB_Y + 10.0),
            line_w,
            sx(SC_TB_H - 20.0),
            COL_HAIRLINE_ROW,
        );

        for action in ToolbarAction::ALL {
            let (cl, ry, cw, rh) = sc_toolbar_cell(action);
            let row = action.index() % SC_TB_ROWS;
            if row + 1 < SC_TB_ROWS {
                fill_rect(g, sx(cl), sx(ry + rh), sx(cw), line_w, COL_HAIRLINE_ROW);
            }
            let keys = view
                .cfg
                .toolbar_shortcuts
                .get(action)
                .map(|hk| hotkey_keys(hk.mods, hk.vk))
                .unwrap_or_default();
            let is_rec = view.recording == Some(RecordTarget::Toolbar(action));
            let hovered = view.hover == Some(HitId::ToolbarHotkeyBox(action));
            draw_text_cached(
                g,
                fonts.body,
                fonts.fmt_near,
                action.label(),
                RectF::new(sx(cl + 2.0), sx(ry), sx(cw - SC_TB_BOX_W - DEL_BTN_S - DEL_GAP - 8.0), sx(rh)),
                if !keys.is_empty() || is_rec { COL_INK_PRIMARY } else { COL_INK_SECONDARY },
            );
            draw_hotkey_well(
                g,
                fonts,
                box_rc(sc_toolbar_box(action)),
                HotkeyWellSpec {
                    keys: &keys,
                    enabled: true,
                    hovered,
                    recording: is_rec,
                    compact: true,
                    rs,
                    line_w,
                },
            );
            if !keys.is_empty() {
                draw_delete_btn(
                    g,
                    box_rc(sc_toolbar_del(action)),
                    view.hover == Some(HitId::ClearToolbarHotkey(action)),
                    rs,
                    line_w,
                );
            }
        }

        let (hint, hint_col) = match view.shortcut_note {
            Some(note) => (note, COL_RECORD_TEXT),
            None => (
                "Click a box to record · × or Backspace to clear · Esc cancels",
                COL_INK_MUTED,
            ),
        };
        draw_text_cached(
            g,
            fonts.meta,
            fonts.fmt_near,
            hint,
            RectF::new(sx(CARD_X + 2.0), sx(SC_HINT_Y), sx(CARD_W - 4.0), sx(18.0)),
            hint_col,
        );
    }

    let footer_div_y = FOOTER_DIV_BASE_Y + view.extra_h;
    fill_rect(g, sx(CARD_X), sx(footer_div_y), sx(CARD_W), line_w, COL_HAIRLINE);

    let hy = sx(693.0 + view.extra_h);
    let kh = sx(20.0);
    let esc_w = sx(32.0);
    let hint_style = KeycapStyle {
        font: fonts.key_sm,
        fmt: fonts.fmt_center,
        radius: sr(4.0),
        stroke_w: line_w,
        enabled: true,
    };
    draw_keycap(g, RectF::new(sx(CARD_X), hy, esc_w, kh), "Esc", hint_style);
    let cancel_hint_x = sx(CARD_X) + esc_w + sx(6.0);
    draw_text_cached(g, fonts.meta, fonts.fmt_near, "cancel", RectF::new(cancel_hint_x, hy, sx(48.0), kh), COL_INK_MUTED);
    let ent_x = sx(CARD_X) + sx(92.0);
    let ent_w = sx(42.0);
    draw_keycap(g, RectF::new(ent_x, hy, ent_w, kh), "Enter", hint_style);
    draw_text_cached(g, fonts.meta, fonts.fmt_near, "save", RectF::new(ent_x + ent_w + sx(6.0), hy, sx(44.0), kh), COL_INK_MUTED);

    let cancel_hover = view.hover == Some(HitId::BtnCancel);
    let cancel_rc = box_rc(btn_cancel_rect(view.extra_h));
    fill_round(g, cancel_rc.x, cancel_rc.y, cancel_rc.width, cancel_rc.height, sr(7.0), if cancel_hover { COL_SURFACE_HOVER } else { COL_SURFACE_2 });
    stroke_round(g, cancel_rc, sr(7.0), if cancel_hover { COL_HAIRLINE_KEYCAP } else { COL_HAIRLINE_STRONG }, line_w);
    draw_text_cached(g, fonts.body, fonts.fmt_center, "Cancel", cancel_rc, COL_INK_PRIMARY);

    let save_hover = view.hover == Some(HitId::BtnSave);
    let save_rc = box_rc(btn_save_rect(view.extra_h));
    fill_round(g, save_rc.x, save_rc.y, save_rc.width, save_rc.height, sr(7.0), if save_hover { COL_PRIMARY_BTN_HOVER } else { COL_PRIMARY_BTN });
    draw_text_cached(g, fonts.body_bold, fonts.fmt_center, "Save", save_rc, COL_PRIMARY_BTN_INK);

    if info_active {
        draw_info_tooltip(g, fonts, info_top_px, rs, line_w);
    }

    info_rect_log
}

unsafe fn paint_options_into(st: &mut OptionsState, dst_g: *mut GpGraphics) {
    let mut ss_bmp: *mut GpBitmap = ptr::null_mut();
    if GdipCreateBitmapFromScan0(
        st.ss_w,
        st.ss_h,
        st.ss_w * 4,
        PixelFormat32bppARGB,
        st.ss_buf.as_mut_ptr(),
        &mut ss_bmp,
    ) != 0
        || ss_bmp.is_null()
    {
        return;
    }
    let mut ss_g: *mut GpGraphics = ptr::null_mut();
    if GdipGetImageGraphicsContext(ss_bmp, &mut ss_g) == 0 && !ss_g.is_null() {
        st.info_rect = paint_options_surface(
            ss_g,
            &st.fonts,
            OptionsView {
                cfg: &st.cfg,
                tab: st.tab,
                toggle_anim: &st.toggle_anim,
                hover: st.hover,
                info_pinned: st.info_pinned,
                recording: st.recording,
                shortcut_note: st.shortcut_note.as_deref(),
                update: &st.update,
                note_lines: &st.update_note_lines,
                extra_h: st.extra_h,
                scale: st.scale,
            },
        );
        GdipDeleteGraphics(ss_g);
    }
    GdipSetInterpolationMode(dst_g, InterpolationModeHighQualityBicubic);
    GdipSetPixelOffsetMode(dst_g, PixelOffsetModeHighQuality);
    GdipDrawImageRectRectI(
        dst_g,
        ss_bmp,
        0,
        0,
        st.w,
        st.h,
        0,
        0,
        st.ss_w,
        st.ss_h,
        UnitPixel,
        ptr::null(),
        ptr::null(),
        ptr::null_mut(),
    );
    GdipDisposeImage(ss_bmp);
}

unsafe fn paint_options(st: &mut OptionsState, hdc: HDC) {
    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipCreateFromHDC(st.bb_dc, &mut g) != 0 || g.is_null() {
        return;
    }
    paint_options_into(st, g);
    GdipDeleteGraphics(g);
    BitBlt(hdc, 0, 0, st.w, st.h, st.bb_dc, 0, 0, SRCCOPY);
}

struct PreviewSpec<'a> {
    tab: PrefsTab,
    autostart: bool,
    info_open: bool,
    recording: Option<RecordTarget>,
    update: &'a UpdateStatus,
    overlay_toast: Option<(&'a str, &'a str)>,
    scale: f32,
}

fn render_options_surface_to_png(
    path: &str,
    cfg: &Config,
    spec: PreviewSpec<'_>,
) -> Result<(), String> {
    let PreviewSpec {
        tab,
        autostart,
        info_open,
        recording,
        update,
        overlay_toast,
        scale,
    } = spec;
    let note_lines = if tab == PrefsTab::General {
        match update {
            UpdateStatus::Available(rel) | UpdateStatus::Downloading { release: rel, .. } => unsafe {
                let mut fonts = OptFonts::create(scale * SUPERSAMPLE);
                let lines = measure_note_lines(&fonts, &rel.notes, scale);
                fonts.destroy();
                lines
            },
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    };
    let extra_h = whats_new_extra_h(note_lines.len());
    let pw = ((CLIENT_W as f32) * scale).round() as i32;
    let ph = (((BASE_CLIENT_H as f32) + extra_h) * scale).round() as i32;
    let ss_w = (pw as f32 * SUPERSAMPLE).round() as i32;
    let ss_h = (ph as f32 * SUPERSAMPLE).round() as i32;
    let mut ss_buf = vec![0u8; (ss_w * ss_h * 4) as usize];
    let mut bgra = vec![0u8; (pw * ph * 4) as usize];
    let toggles = [
        if cfg.show_notifications { 1.0 } else { 0.0 },
        if cfg.keep_selection { 1.0 } else { 0.0 },
        if cfg.capture_cursor { 1.0 } else { 0.0 },
        if autostart { 1.0 } else { 0.0 },
        if cfg.prioritize_screenshot { 1.0 } else { 0.0 },
        if cfg.auto_close_shot_set { 1.0 } else { 0.0 },
        if cfg.hotkey_enabled { 1.0 } else { 0.0 },
        if cfg.multi_hotkey_enabled { 1.0 } else { 0.0 },
        if cfg.scroll_hotkey_enabled { 1.0 } else { 0.0 },
    ];
    unsafe {
        let mut ss_bmp: *mut GpBitmap = ptr::null_mut();
        if GdipCreateBitmapFromScan0(ss_w, ss_h, ss_w * 4, PixelFormat32bppARGB, ss_buf.as_mut_ptr(), &mut ss_bmp) != 0
            || ss_bmp.is_null()
        {
            return Err("GdipCreateBitmapFromScan0 failed for options supersample".into());
        }
        let mut ss_g: *mut GpGraphics = ptr::null_mut();
        if GdipGetImageGraphicsContext(ss_bmp, &mut ss_g) == 0 && !ss_g.is_null() {
            let mut fonts = OptFonts::create(scale * SUPERSAMPLE);
            paint_options_surface(
                ss_g,
                &fonts,
                OptionsView {
                    cfg,
                    tab,
                    toggle_anim: &toggles,
                    hover: None,
                    info_pinned: info_open,
                    recording,
                    shortcut_note: None,
                    update,
                    note_lines: &note_lines,
                    extra_h,
                    scale,
                },
            );
            if let Some((from_ver, to_ver)) = overlay_toast {
                let ox = ((TOAST_ANCHOR_RIGHT - crate::toast::CARD_W - crate::toast::SHADOW_PAD) * scale).round() * SUPERSAMPLE;
                let oy = ((TOAST_ANCHOR_BOTTOM - crate::toast::CARD_H - crate::toast::SHADOW_PAD) * scale).round() * SUPERSAMPLE;
                let sub = format!("Updated from v{} to v{}", from_ver, to_ver);
                crate::toast::paint_toast_surface_at(
                    ss_g,
                    crate::toast::ToastDrawSpec {
                        ox,
                        oy,
                        title: "Update successful",
                        subtitle: &sub,
                        progress: 0.72,
                        hover_close: false,
                        scale: scale * SUPERSAMPLE,
                    },
                );
            }
            fonts.destroy();
            GdipDeleteGraphics(ss_g);
        }

        let mut dst_bmp: *mut GpBitmap = ptr::null_mut();
        if GdipCreateBitmapFromScan0(pw, ph, pw * 4, PixelFormat32bppARGB, bgra.as_mut_ptr(), &mut dst_bmp) != 0
            || dst_bmp.is_null()
        {
            GdipDisposeImage(ss_bmp);
            return Err("GdipCreateBitmapFromScan0 failed for options preview".into());
        }
        let mut dst_g: *mut GpGraphics = ptr::null_mut();
        if GdipGetImageGraphicsContext(dst_bmp, &mut dst_g) == 0 && !dst_g.is_null() {
            GdipSetInterpolationMode(dst_g, InterpolationModeHighQualityBicubic);
            GdipSetPixelOffsetMode(dst_g, PixelOffsetModeHighQuality);
            GdipDrawImageRectRectI(
                dst_g,
                ss_bmp,
                0,
                0,
                pw,
                ph,
                0,
                0,
                ss_w,
                ss_h,
                UnitPixel,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
            );
            GdipDeleteGraphics(dst_g);
        }
        GdipDisposeImage(dst_bmp);
        GdipDisposeImage(ss_bmp);
    }
    crate::capture::save_bgra_to_file_with_quality(&bgra, pw, ph, path, 100)
}

/// Renders the exact 2x-supersampled Options dialog surface to PNG for `--selftest`.
pub(crate) fn render_options_preview(
    path: &str,
    cfg: &Config,
    autostart: bool,
    info_open: bool,
    recording_hotkey: bool,
    scale: f32,
) -> Result<(), String> {
    render_options_surface_to_png(
        path,
        cfg,
        PreviewSpec {
            tab: PrefsTab::General,
            autostart,
            info_open,
            recording: recording_hotkey.then_some(RecordTarget::GlobalCapture),
            update: &UpdateStatus::Idle,
            overlay_toast: None,
            scale,
        },
    )
}

/// Renders the Options dialog with an expanded "What's new" update card for `--selftest`.
pub(crate) fn render_options_update_preview(path: &str, cfg: &Config, scale: f32) -> Result<(), String> {
    let sample = UpdateStatus::Available(ReleaseInfo {
        tag: "v0.3.0".into(),
        version: "0.3.0".into(),
        notes: vec![
            "• Multi-screenshot sets (A–Z) with Album & One image copy".into(),
            "• Double-click existing text annotations to edit in place".into(),
            "• One-click GitHub updates with legacy Cishoot cleanup".into(),
        ],
        asset_name: "Cishot-Setup-0.3.0.exe".into(),
        download_url: "https://github.com/Rodiala/cishoot/releases/download/v0.3.0/Cishot-Setup-0.3.0.exe".into(),
        size: 2_380_000,
    });
    render_options_surface_to_png(
        path,
        cfg,
        PreviewSpec {
            tab: PrefsTab::General,
            autostart: true,
            info_open: false,
            recording: None,
            update: &sample,
            overlay_toast: None,
            scale,
        },
    )
}

/// Renders the Options dialog after update with the toast anchored over the Update button for `--selftest`.
pub(crate) fn render_options_updated_preview(
    path: &str,
    cfg: &Config,
    from_ver: &str,
    to_ver: &str,
    scale: f32,
) -> Result<(), String> {
    render_options_surface_to_png(
        path,
        cfg,
        PreviewSpec {
            tab: PrefsTab::General,
            autostart: true,
            info_open: false,
            recording: None,
            update: &UpdateStatus::Idle,
            overlay_toast: Some((from_ver, to_ver)),
            scale,
        },
    )
}

/// Renders the Shortcuts tab showing global and toolbar shortcut bindings for `--selftest`.
pub(crate) fn render_options_shortcuts_preview(path: &str, cfg: &Config, scale: f32) -> Result<(), String> {
    render_options_surface_to_png(
        path,
        cfg,
        PreviewSpec {
            tab: PrefsTab::Shortcuts,
            autostart: true,
            info_open: false,
            recording: None,
            update: &UpdateStatus::Idle,
            overlay_toast: None,
            scale,
        },
    )
}

fn push_update_event(hwnd: HWND, ev: UpdateEvent) {
    if let Ok(mut q) = UPDATE_QUEUE.lock() {
        q.push(ev);
    }
    unsafe {
        PostMessageW(hwnd, WM_APP_UPDATE, 0, 0);
    }
}

fn spawn_update_check(hwnd: HWND) {
    let gen = UPDATE_GEN.load(Ordering::Relaxed);
    std::thread::spawn(move || {
        let ev = match fetch_latest_release() {
            Ok(rel) => {
                if is_newer_version(&rel.version, CURRENT_VERSION) {
                    UpdateEvent::CheckOk { gen, release: Some(rel) }
                } else {
                    UpdateEvent::CheckOk { gen, release: None }
                }
            }
            Err(msg) => UpdateEvent::CheckErr { gen, msg },
        };
        push_update_event(hwnd, ev);
    });
}

fn spawn_update_download(hwnd: HWND, release: ReleaseInfo) {
    let gen = UPDATE_GEN.load(Ordering::Relaxed);
    std::thread::spawn(move || {
        let mut last_pct = u32::MAX;
        let mut last_bytes = 0u64;
        let res = download_installer(&release, |received, total| {
            let denom = total.max(release.size);
            let pct = if denom > 0 {
                ((received as f64 / denom as f64) * 100.0).round() as u32
            } else {
                0
            };
            if pct != last_pct || received.saturating_sub(last_bytes) >= 128 * 1024 {
                last_pct = pct;
                last_bytes = received;
                push_update_event(hwnd, UpdateEvent::Progress { gen, received, total });
            }
        });
        match res {
            Ok(path) => push_update_event(hwnd, UpdateEvent::Downloaded { gen, path }),
            Err(msg) => push_update_event(hwnd, UpdateEvent::DownloadErr { gen, msg }),
        }
    });
}

fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk,
        0x10 | 0x11 | 0x12 | 0x5B | 0x5C | VK_LSHIFT | VK_RSHIFT | VK_LCONTROL | VK_RCONTROL | VK_LMENU | VK_RMENU
    )
}

unsafe fn capture_hotkey_key(vk: u32) {
    let mut mods = 0u32;
    if (GetKeyState(VK_CONTROL) as u16 & 0x8000) != 0 { mods |= MOD_CONTROL; }
    if (GetKeyState(VK_MENU) as u16 & 0x8000) != 0 { mods |= MOD_ALT; }
    if (GetKeyState(VK_SHIFT) as u16 & 0x8000) != 0 { mods |= MOD_SHIFT; }
    if ((GetKeyState(VK_LWIN) as u16 & 0x8000) != 0) || ((GetKeyState(VK_RWIN) as u16 & 0x8000) != 0) {
        mods |= MOD_WIN;
    }

    let cb = OPT_STATE.with(|s| {
        let mut b = s.try_borrow_mut().ok()?;
        let st = b.as_mut()?;
        let target = st.recording?;
        match target {
            RecordTarget::GlobalCapture => {
                let clash = (st.cfg.multi_hotkey_enabled
                    && st.cfg.multi_hotkey_vk == vk
                    && st.cfg.multi_hotkey_mods == mods)
                    || (st.cfg.scroll_hotkey_enabled
                        && st.cfg.scroll_hotkey_vk == vk
                        && st.cfg.scroll_hotkey_mods == mods);
                if clash {
                    st.shortcut_note = Some("Conflicts with another global shortcut".into());
                } else {
                    st.cfg.hotkey_mods = mods;
                    st.cfg.hotkey_vk = vk;
                    st.shortcut_note = None;
                }
            }
            RecordTarget::GlobalMulti => {
                let clash = (st.cfg.hotkey_enabled
                    && st.cfg.hotkey_vk == vk
                    && st.cfg.hotkey_mods == mods)
                    || (st.cfg.scroll_hotkey_enabled
                        && st.cfg.scroll_hotkey_vk == vk
                        && st.cfg.scroll_hotkey_mods == mods);
                if clash {
                    st.shortcut_note = Some("Conflicts with another global shortcut".into());
                } else {
                    st.cfg.multi_hotkey_mods = mods;
                    st.cfg.multi_hotkey_vk = vk;
                    st.cfg.multi_hotkey_enabled = true;
                    st.animating = true;
                    st.shortcut_note = None;
                }
            }
            RecordTarget::GlobalScroll => {
                let clash = (st.cfg.hotkey_enabled
                    && st.cfg.hotkey_vk == vk
                    && st.cfg.hotkey_mods == mods)
                    || (st.cfg.multi_hotkey_enabled
                        && st.cfg.multi_hotkey_vk == vk
                        && st.cfg.multi_hotkey_mods == mods);
                if clash {
                    st.shortcut_note = Some("Conflicts with another global shortcut".into());
                } else {
                    st.cfg.scroll_hotkey_mods = mods;
                    st.cfg.scroll_hotkey_vk = vk;
                    st.cfg.scroll_hotkey_enabled = true;
                    st.animating = true;
                    st.shortcut_note = None;
                }
            }
            RecordTarget::Toolbar(action) => {
                let hk = Hotkey::new(mods, vk);
                let displaced = st.cfg.toolbar_shortcuts.clear_conflicts(action, hk);
                st.cfg.toolbar_shortcuts.set(action, Some(hk));
                let shared_global = if st.cfg.hotkey_enabled
                    && st.cfg.hotkey_vk == hk.vk
                    && st.cfg.hotkey_mods == hk.mods
                {
                    Some("Capture screenshot")
                } else if st.cfg.multi_hotkey_enabled
                    && st.cfg.multi_hotkey_vk == hk.vk
                    && st.cfg.multi_hotkey_mods == hk.mods
                {
                    Some("Multi-screenshot")
                } else if st.cfg.scroll_hotkey_enabled
                    && st.cfg.scroll_hotkey_vk == hk.vk
                    && st.cfg.scroll_hotkey_mods == hk.mods
                {
                    Some("Long screenshot")
                } else {
                    None
                };
                st.shortcut_note = match (displaced, shared_global) {
                    (Some(a), _) => Some(format!("Moved from {}", a.label())),
                    (None, Some(g)) => Some(format!("Also used by {} (works inside overlay)", g)),
                    (None, None) => None,
                };
            }
        }
        let cb = set_recording(st, None);
        InvalidateRect(st.hwnd, ptr::null(), 0);
        cb
    });
    if let Some(f) = cb {
        f(false);
    }
}

unsafe fn clear_recording_target() {
    let cb = OPT_STATE.with(|s| {
        let mut b = s.try_borrow_mut().ok()?;
        let st = b.as_mut()?;
        let target = st.recording?;
        match target {
            RecordTarget::GlobalCapture => {
                st.cfg.hotkey_enabled = false;
                st.cfg.hotkey_mods = 0;
                st.cfg.hotkey_vk = 0;
                st.animating = true;
                st.shortcut_note = Some("Shortcut cleared".into());
            }
            RecordTarget::GlobalMulti => {
                st.cfg.multi_hotkey_enabled = false;
                st.cfg.multi_hotkey_mods = 0;
                st.cfg.multi_hotkey_vk = 0;
                st.animating = true;
                st.shortcut_note = Some("Shortcut cleared".into());
            }
            RecordTarget::GlobalScroll => {
                st.cfg.scroll_hotkey_enabled = false;
                st.cfg.scroll_hotkey_mods = 0;
                st.cfg.scroll_hotkey_vk = 0;
                st.animating = true;
                st.shortcut_note = Some("Shortcut cleared".into());
            }
            RecordTarget::Toolbar(action) => {
                st.cfg.toolbar_shortcuts.set(action, None);
                st.shortcut_note = Some("Shortcut cleared".into());
            }
        }
        let cb = set_recording(st, None);
        InvalidateRect(st.hwnd, ptr::null(), 0);
        cb
    });
    if let Some(f) = cb {
        f(false);
    }
}

unsafe fn do_save_and_close() {
    let payload = OPT_STATE.with(|s| {
        let b = s.try_borrow().ok()?;
        let st = b.as_ref()?;
        let mut cfg = st.cfg.clone();
        cfg.jpeg_quality = 100;
        Some((st.hwnd, st.on_apply, cfg, st.autostart))
    });
    if let Some((hwnd, on_apply, cfg, autostart)) = payload {
        on_apply(cfg, autostart);
        DestroyWindow(hwnd);
    }
}

unsafe extern "system" fn options_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = std::mem::zeroed::<PAINTSTRUCT>();
            let hdc = BeginPaint(hwnd, &mut ps);
            OPT_STATE.with(|s| {
                if let Ok(mut b) = s.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        paint_options(st, hdc);
                    }
                }
            });
            EndPaint(hwnd, &ps);
            0
        }
        WM_TIMER => {
            if wparam == TIMER_ANIM {
                let need_repaint = OPT_STATE.with(|s| {
                    let Ok(mut b) = s.try_borrow_mut() else { return false };
                    let Some(st) = b.as_mut() else { return false };
                    if !st.animating {
                        return false;
                    }
                    let targets = toggle_targets(st);
                    let mut still = false;
                    for (slot, &target) in st.toggle_anim.iter_mut().zip(&targets) {
                        let diff = target - *slot;
                        if diff.abs() > 0.01 {
                            *slot += diff * 0.34;
                            still = true;
                        } else {
                            *slot = target;
                        }
                    }
                    st.animating = still;
                    true
                });
                if need_repaint {
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
            }
            0
        }
        WM_SETCURSOR => {
            if (lparam & 0xFFFF) != 1 {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            let pointer = OPT_STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|b| b.as_ref().map(|st| st.hover.is_some()))
                    .unwrap_or(false)
            });
            SetCursor(LoadCursorW(0, if pointer { IDC_HAND } else { IDC_ARROW }));
            1
        }
        WM_MOUSEMOVE => {
            let raw_x = loword_i32(lparam) as f32;
            let raw_y = hiword_i32(lparam) as f32;
            let changed = OPT_STATE.with(|s| {
                let Ok(mut b) = s.try_borrow_mut() else { return false };
                let Some(st) = b.as_mut() else { return false };
                if !st.tracking_leave {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    if TrackMouseEvent((&mut tme as *mut TRACKMOUSEEVENT) as *mut c_void) != 0 {
                        st.tracking_leave = true;
                    }
                }
                let inv = if st.scale > 0.0 { 1.0 / st.scale } else { 1.0 };
                let next = hit_test(
                    st.tab,
                    &st.cfg,
                    st.info_rect,
                    st.extra_h,
                    raw_x * inv,
                    raw_y * inv,
                );
                if next != st.hover {
                    st.hover = next;
                    return true;
                }
                false
            });
            if changed {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_MOUSELEAVE => {
            let changed = OPT_STATE.with(|s| {
                let Ok(mut b) = s.try_borrow_mut() else { return false };
                let Some(st) = b.as_mut() else { return false };
                st.tracking_leave = false;
                st.hover.take().is_some()
            });
            if changed {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_APP_UPDATE => {
            let events: Vec<UpdateEvent> = UPDATE_QUEUE
                .lock()
                .map(|mut q| std::mem::take(&mut *q))
                .unwrap_or_default();
            let current_gen = UPDATE_GEN.load(Ordering::Relaxed);
            let mut need_repaint = false;
            let mut install_job: Option<(InstallUpdateFn, PathBuf)> = None;
            OPT_STATE.with(|s| {
                let Ok(mut b) = s.try_borrow_mut() else { return };
                let Some(st) = b.as_mut() else { return };
                for ev in events {
                    match ev {
                        UpdateEvent::CheckOk { gen, release } if gen == current_gen => {
                            if let Some(rel) = release {
                                let lines = measure_note_lines(&st.fonts, &rel.notes, st.scale);
                                let new_extra = whats_new_extra_h(lines.len());
                                st.update_note_lines = lines;
                                st.update_extra_h = new_extra;
                                st.update = UpdateStatus::Available(rel);
                                if st.tab == PrefsTab::General {
                                    resize_options_window(st, new_extra);
                                }
                            } else {
                                st.update_note_lines.clear();
                                st.update_extra_h = 0.0;
                                st.update = UpdateStatus::UpToDate;
                                if st.tab == PrefsTab::General {
                                    resize_options_window(st, 0.0);
                                }
                            }
                            need_repaint = true;
                        }
                        UpdateEvent::CheckErr { gen, msg } if gen == current_gen => {
                            st.update_note_lines.clear();
                            st.update_extra_h = 0.0;
                            st.update = UpdateStatus::Error(msg);
                            if st.tab == PrefsTab::General {
                                resize_options_window(st, 0.0);
                            }
                            need_repaint = true;
                        }
                        UpdateEvent::Progress { gen, received, total } if gen == current_gen => {
                            if let UpdateStatus::Downloading { release, .. } = &st.update {
                                st.update = UpdateStatus::Downloading {
                                    release: release.clone(),
                                    received,
                                    total,
                                };
                                need_repaint = true;
                            }
                        }
                        UpdateEvent::Downloaded { gen, path } if gen == current_gen => {
                            st.update = UpdateStatus::Installing;
                            st.fade = Some(FadeKind::OutForInstall { path, started: None });
                            need_repaint = true;
                        }
                        UpdateEvent::DownloadErr { gen, msg } if gen == current_gen => {
                            st.update_note_lines.clear();
                            st.update_extra_h = 0.0;
                            st.update = UpdateStatus::Error(msg);
                            if st.tab == PrefsTab::General {
                                resize_options_window(st, 0.0);
                            }
                            need_repaint = true;
                        }
                        _ => {}
                    }
                }
            });
            if need_repaint {
                InvalidateRect(hwnd, ptr::null(), 0);
                // Flush "Installing…" into the DWM surface before starting the fade-out ticker.
                let start_out = OPT_STATE.with(|s| {
                    s.try_borrow()
                        .ok()
                        .and_then(|b| {
                            b.as_ref().map(|st| {
                                matches!(st.fade, Some(FadeKind::OutForInstall { .. }))
                                    && st.fade_ticker.is_none()
                            })
                        })
                        .unwrap_or(false)
                });
                if start_out {
                    UpdateWindow(hwnd);
                    if SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) != 0 {
                        OPT_STATE.with(|s| {
                            if let Ok(mut b) = s.try_borrow_mut() {
                                if let Some(st) = b.as_mut() {
                                    st.fade_ticker = Some(VsyncTicker::start(hwnd, WM_APP_FADE));
                                }
                            }
                        });
                    } else {
                        let fallback = OPT_STATE.with(|s| {
                            let mut b = s.try_borrow_mut().ok()?;
                            let st = b.as_mut()?;
                            match st.fade.take() {
                                Some(FadeKind::OutForInstall { path, .. }) => Some((st.on_install_update, path)),
                                _ => None,
                            }
                        });
                        if fallback.is_some() {
                            install_job = fallback;
                        }
                    }
                }
            }
            if let Some((installer_cb, path)) = install_job {
                if let Err(err) = installer_cb(&path) {
                    OPT_STATE.with(|s| {
                        if let Ok(mut b) = s.try_borrow_mut() {
                            if let Some(st) = b.as_mut() {
                                st.update_note_lines.clear();
                                st.update = UpdateStatus::Error(err);
                                resize_options_window(st, 0.0);
                            }
                        }
                    });
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
            }
            0
        }
        WM_APP_FADE => {
            enum FadeDone {
                None,
                ShowToast(fn(HWND)),
                Install(InstallUpdateFn, PathBuf),
            }
            let done_action = OPT_STATE.with(|s| {
                let Ok(mut b) = s.try_borrow_mut() else { return FadeDone::None };
                let Some(st) = b.as_mut() else { return FadeDone::None };
                if let Some(ticker) = st.fade_ticker.as_ref() {
                    ticker.ack();
                }
                let Some(fade) = st.fade.as_mut() else {
                    st.fade_ticker = None;
                    return FadeDone::None;
                };
                match fade {
                    FadeKind::In { started } => {
                        let t0 = *started.get_or_insert_with(std::time::Instant::now);
                        let (alpha, done) = fade_alpha(t0.elapsed().as_millis() as u64, ENTER_FADE_MS, true);
                        let _ = SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
                        if done {
                            st.fade = None;
                            st.fade_ticker = None;
                            if let Some(cb) = st.on_fade_in_done {
                                return FadeDone::ShowToast(cb);
                            }
                        }
                        FadeDone::None
                    }
                    FadeKind::OutForInstall { path, started } => {
                        let t0 = *started.get_or_insert_with(std::time::Instant::now);
                        let (alpha, done) = fade_alpha(t0.elapsed().as_millis() as u64, EXIT_FADE_MS, false);
                        let _ = SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);
                        if done {
                            let p = path.clone();
                            let cb = st.on_install_update;
                            st.fade = None;
                            st.fade_ticker = None;
                            return FadeDone::Install(cb, p);
                        }
                        FadeDone::None
                    }
                }
            });
            match done_action {
                FadeDone::None => {}
                FadeDone::ShowToast(cb) => cb(hwnd),
                FadeDone::Install(installer_cb, path) => {
                    ShowWindow(hwnd, SW_HIDE);
                    if let Err(err) = installer_cb(&path) {
                        let _ = SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
                        ShowWindow(hwnd, SW_SHOW);
                        OPT_STATE.with(|s| {
                            if let Ok(mut b) = s.try_borrow_mut() {
                                if let Some(st) = b.as_mut() {
                                    st.update_note_lines.clear();
                                    st.update = UpdateStatus::Error(err);
                                    resize_options_window(st, 0.0);
                                }
                            }
                        });
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                }
            }
            0
        }
        WM_LBUTTONDOWN => {
            let fading_out = OPT_STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|b| b.as_ref().map(|st| matches!(st.fade, Some(FadeKind::OutForInstall { .. }))))
                    .unwrap_or(false)
            });
            if fading_out {
                return 0;
            }
            let raw_x = loword_i32(lparam) as f32;
            let raw_y = hiword_i32(lparam) as f32;

            enum ClickAction {
                None,
                Repaint,
                BrowseDir,
                CheckUpdate,
                StartDownload(ReleaseInfo),
                Cancel,
                Save,
            }

            let (action, rec_cb) = OPT_STATE.with(|s| {
                let Ok(mut b) = s.try_borrow_mut() else { return (ClickAction::None, None) };
                let Some(st) = b.as_mut() else { return (ClickAction::None, None) };
                let inv = if st.scale > 0.0 { 1.0 / st.scale } else { 1.0 };
                let hit = hit_test(
                    st.tab,
                    &st.cfg,
                    st.info_rect,
                    st.extra_h,
                    raw_x * inv,
                    raw_y * inv,
                );

                let hit_target = match hit {
                    Some(HitId::CaptureHotkeyBox) => Some(RecordTarget::GlobalCapture),
                    Some(HitId::MultiHotkeyBox) => Some(RecordTarget::GlobalMulti),
                    Some(HitId::ScrollHotkeyBox) => Some(RecordTarget::GlobalScroll),
                    Some(HitId::ToolbarHotkeyBox(a)) => Some(RecordTarget::Toolbar(a)),
                    _ => None,
                };
                let mut rec_change = None;
                if hit_target.is_none() && st.recording.is_some() {
                    rec_change = set_recording(st, None).map(|f| (f, false));
                }
                if hit != Some(HitId::InfoPrioritize) && st.info_pinned {
                    st.info_pinned = false;
                }

                let act = match hit {
                    Some(HitId::TabGeneral) => {
                        if st.tab != PrefsTab::General {
                            st.tab = PrefsTab::General;
                            st.shortcut_note = None;
                            resize_options_window(st, st.update_extra_h);
                        }
                        ClickAction::Repaint
                    }
                    Some(HitId::TabShortcuts) => {
                        if st.tab != PrefsTab::Shortcuts {
                            st.tab = PrefsTab::Shortcuts;
                            st.info_pinned = false;
                            st.shortcut_note = None;
                            resize_options_window(st, 0.0);
                        }
                        ClickAction::Repaint
                    }
                    Some(HitId::ToggleNotify) => {
                        st.cfg.show_notifications = !st.cfg.show_notifications;
                        st.animating = true;
                        ClickAction::Repaint
                    }
                    Some(HitId::ToggleKeepSel) => {
                        st.cfg.keep_selection = !st.cfg.keep_selection;
                        st.animating = true;
                        ClickAction::Repaint
                    }
                    Some(HitId::ToggleCursor) => {
                        st.cfg.capture_cursor = !st.cfg.capture_cursor;
                        st.animating = true;
                        ClickAction::Repaint
                    }
                    Some(HitId::ToggleAutostart) => {
                        st.autostart = !st.autostart;
                        st.animating = true;
                        ClickAction::Repaint
                    }
                    Some(HitId::TogglePrioritize) => {
                        st.cfg.prioritize_screenshot = !st.cfg.prioritize_screenshot;
                        st.animating = true;
                        ClickAction::Repaint
                    }
                    Some(HitId::ToggleAutoCloseShotSet) => {
                        st.cfg.auto_close_shot_set = !st.cfg.auto_close_shot_set;
                        st.animating = true;
                        ClickAction::Repaint
                    }
                    Some(HitId::InfoPrioritize) => {
                        st.info_pinned = !st.info_pinned;
                        ClickAction::Repaint
                    }
                    Some(HitId::ToggleHotkey) => {
                        if st.cfg.hotkey_enabled {
                            st.cfg.hotkey_enabled = false;
                            st.shortcut_note = None;
                        } else if st.cfg.hotkey_vk == 0 {
                            rec_change = set_recording(st, Some(RecordTarget::GlobalCapture)).map(|f| (f, true));
                            st.shortcut_note = Some("Press a key combo to enable Capture screenshot".into());
                        } else {
                            st.cfg.hotkey_enabled = true;
                            st.shortcut_note = None;
                        }
                        st.animating = true;
                        ClickAction::Repaint
                    }
                    Some(HitId::ClearCaptureHotkey) => {
                        st.cfg.hotkey_enabled = false;
                        st.cfg.hotkey_mods = 0;
                        st.cfg.hotkey_vk = 0;
                        st.animating = true;
                        st.shortcut_note = Some("Shortcut cleared".into());
                        ClickAction::Repaint
                    }
                    Some(HitId::ToggleMultiHotkey) => {
                        if st.cfg.multi_hotkey_enabled {
                            st.cfg.multi_hotkey_enabled = false;
                            st.shortcut_note = None;
                        } else if st.cfg.multi_hotkey_vk == 0 {
                            rec_change = set_recording(st, Some(RecordTarget::GlobalMulti)).map(|f| (f, true));
                            st.shortcut_note = Some("Press a key combo to enable Multi-screenshot".into());
                        } else {
                            st.cfg.multi_hotkey_enabled = true;
                            st.shortcut_note = None;
                        }
                        st.animating = true;
                        ClickAction::Repaint
                    }
                    Some(HitId::ClearMultiHotkey) => {
                        st.cfg.multi_hotkey_enabled = false;
                        st.cfg.multi_hotkey_mods = 0;
                        st.cfg.multi_hotkey_vk = 0;
                        st.animating = true;
                        st.shortcut_note = Some("Shortcut cleared".into());
                        ClickAction::Repaint
                    }
                    Some(HitId::ToggleScrollHotkey) => {
                        if st.cfg.scroll_hotkey_enabled {
                            st.cfg.scroll_hotkey_enabled = false;
                            st.shortcut_note = None;
                        } else if st.cfg.scroll_hotkey_vk == 0 {
                            rec_change = set_recording(st, Some(RecordTarget::GlobalScroll)).map(|f| (f, true));
                            st.shortcut_note = Some("Press a key combo to enable Long screenshot".into());
                        } else {
                            st.cfg.scroll_hotkey_enabled = true;
                            st.shortcut_note = None;
                        }
                        st.animating = true;
                        ClickAction::Repaint
                    }
                    Some(HitId::ClearScrollHotkey) => {
                        st.cfg.scroll_hotkey_enabled = false;
                        st.cfg.scroll_hotkey_mods = 0;
                        st.cfg.scroll_hotkey_vk = 0;
                        st.animating = true;
                        st.shortcut_note = Some("Shortcut cleared".into());
                        ClickAction::Repaint
                    }
                    Some(HitId::CaptureHotkeyBox)
                    | Some(HitId::MultiHotkeyBox)
                    | Some(HitId::ScrollHotkeyBox)
                    | Some(HitId::ToolbarHotkeyBox(_)) => {
                        let next = if st.recording == hit_target { None } else { hit_target };
                        let next_on = next.is_some();
                        rec_change = set_recording(st, next).map(|f| (f, next_on));
                        if next_on {
                            st.shortcut_note = None;
                        }
                        ClickAction::Repaint
                    }
                    Some(HitId::ClearToolbarHotkey(action)) => {
                        st.cfg.toolbar_shortcuts.set(action, None);
                        st.shortcut_note = Some("Shortcut cleared".into());
                        ClickAction::Repaint
                    }
                    Some(HitId::BtnResetShortcuts) => {
                        st.cfg.toolbar_shortcuts.reset_defaults();
                        st.shortcut_note = Some("Toolbar defaults restored (Copy & Save only)".into());
                        ClickAction::Repaint
                    }
                    Some(HitId::BrowseDir) => ClickAction::BrowseDir,
                    Some(HitId::ResetDir) => {
                        st.cfg.save_dir = default_save_dir();
                        ClickAction::Repaint
                    }
                    Some(HitId::FmtPng) => {
                        st.cfg.save_format = SaveFormat::Png;
                        ClickAction::Repaint
                    }
                    Some(HitId::FmtJpg) => {
                        st.cfg.save_format = SaveFormat::Jpeg;
                        ClickAction::Repaint
                    }
                    Some(HitId::FmtBmp) => {
                        st.cfg.save_format = SaveFormat::Bmp;
                        ClickAction::Repaint
                    }
                    Some(HitId::BtnUpdate) => match st.update.clone() {
                        UpdateStatus::Idle | UpdateStatus::UpToDate | UpdateStatus::Error(_) => {
                            st.update_note_lines.clear();
                            st.update_extra_h = 0.0;
                            st.update = UpdateStatus::Checking;
                            resize_options_window(st, 0.0);
                            ClickAction::CheckUpdate
                        }
                        UpdateStatus::Available(rel) => {
                            st.update = UpdateStatus::Downloading {
                                release: rel.clone(),
                                received: 0,
                                total: rel.size,
                            };
                            ClickAction::StartDownload(rel)
                        }
                        UpdateStatus::Checking
                        | UpdateStatus::Downloading { .. }
                        | UpdateStatus::Installing => ClickAction::None,
                    },
                    Some(HitId::BtnCancel) => ClickAction::Cancel,
                    Some(HitId::BtnSave) => ClickAction::Save,
                    None => ClickAction::Repaint,
                };
                (act, rec_change)
            });

            if let Some((f, rec)) = rec_cb {
                f(rec);
            }

            match action {
                ClickAction::Repaint => {
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                ClickAction::BrowseDir => {
                    if let Some(dir) = pick_folder_modern(hwnd, "Choose folder to save screenshots") {
                        OPT_STATE.with(|s| {
                            if let Ok(mut b) = s.try_borrow_mut() {
                                if let Some(st) = b.as_mut() {
                                    st.cfg.save_dir = dir;
                                }
                            }
                        });
                        InvalidateRect(hwnd, ptr::null(), 0);
                    }
                    SetFocus(hwnd);
                }
                ClickAction::CheckUpdate => {
                    InvalidateRect(hwnd, ptr::null(), 0);
                    spawn_update_check(hwnd);
                }
                ClickAction::StartDownload(rel) => {
                    InvalidateRect(hwnd, ptr::null(), 0);
                    spawn_update_download(hwnd, rel);
                }
                ClickAction::Cancel => {
                    DestroyWindow(hwnd);
                }
                ClickAction::Save => {
                    do_save_and_close();
                }
                ClickAction::None => {}
            }
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam as u32;
            let recording = is_recording_hotkey();
            if recording {
                if vk == VK_ESCAPE as u32 {
                    let cb = OPT_STATE.with(|s| {
                        let mut b = s.try_borrow_mut().ok()?;
                        let st = b.as_mut()?;
                        set_recording(st, None)
                    });
                    if let Some(f) = cb {
                        f(false);
                    }
                    InvalidateRect(hwnd, ptr::null(), 0);
                    return 0;
                }
                if vk == VK_BACK || vk == VK_DELETE {
                    clear_recording_target();
                    return 0;
                }
                if is_modifier_vk(vk) {
                    return 0;
                }
                capture_hotkey_key(vk);
                return 0;
            }
            let fading_out = OPT_STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|b| b.as_ref().map(|st| matches!(st.fade, Some(FadeKind::OutForInstall { .. }))))
                    .unwrap_or(false)
            });
            if fading_out {
                return 0;
            }
            if vk == VK_ESCAPE as u32 {
                DestroyWindow(hwnd);
                return 0;
            }
            if vk == VK_RETURN as u32 {
                do_save_and_close();
                return 0;
            }
            0
        }
        WM_KEYUP if wparam as u32 == VK_SNAPSHOT => {
            if is_recording_hotkey() {
                capture_hotkey_key(VK_SNAPSHOT);
            }
            0
        }
        0x0008 => {
            // WM_KILLFOCUS: release hotkey recording so global shortcut re-arms immediately
            let cb = OPT_STATE.with(|s| {
                let mut b = s.try_borrow_mut().ok()?;
                let st = b.as_mut()?;
                set_recording(st, None)
            });
            if let Some(f) = cb {
                f(false);
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_CLOSE => {
            let fading_out = OPT_STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|b| b.as_ref().map(|st| matches!(st.fade, Some(FadeKind::OutForInstall { .. }))))
                    .unwrap_or(false)
            });
            if !fading_out {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_DESTROY => {
            UPDATE_GEN.fetch_add(1, Ordering::Relaxed);
            if let Ok(mut q) = UPDATE_QUEUE.lock() {
                q.clear();
            }
            KillTimer(hwnd, TIMER_ANIM);
            let _ = timeEndPeriod(1);
            RECORDING_HOTKEY.with(|f| f.set(false));
            OPT_HWND.with(|h| *h.borrow_mut() = 0);
            let taken = OPT_STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut b| b.take()));
            if let Some(mut st) = taken {
                st.fonts.destroy();
                if st.bb_dc != 0 {
                    if st.bb_old != 0 { SelectObject(st.bb_dc, st.bb_old); }
                    if st.bb_bmp != 0 { DeleteObject(st.bb_bmp); }
                    DeleteDC(st.bb_dc);
                }
                (st.on_close)();
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub(crate) fn verify_layered_fade(hinst: HINSTANCE) -> Result<String, String> {
    unsafe {
        let cname = wide("STATIC");
        let hwnd = CreateWindowExW(
            WS_EX_DLGMODALFRAME | WS_EX_LAYERED,
            cname.as_ptr(),
            ptr::null(),
            WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU,
            0,
            0,
            120,
            80,
            0,
            0,
            hinst,
            ptr::null_mut(),
        );
        if hwnd == 0 {
            return Err("layered fade probe window creation failed".into());
        }
        let has_layered = (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_LAYERED as isize) != 0;
        let ok_init = SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA) != 0;
        let ok_mid = SetLayeredWindowAttributes(hwnd, 0, 128, LWA_ALPHA) != 0;
        let ok_zero = SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA) != 0;
        let ticker = VsyncTicker::start(hwnd, WM_APP_FADE);
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(120);
        let mut msg = MSG::default();
        let mut fade_msgs = 0u32;
        while std::time::Instant::now() < deadline {
            while PeekMessageW(&mut msg, hwnd, WM_APP_FADE, WM_APP_FADE, PM_REMOVE) != 0 {
                ticker.ack();
                fade_msgs = fade_msgs.saturating_add(1);
            }
            Sleep(2);
        }
        drop(ticker);
        DestroyWindow(hwnd);
        if !has_layered || !ok_init || !ok_mid || !ok_zero || fade_msgs < 4 {
            return Err(format!(
                "layered fade probe failed: layered={} alpha=({},{},{}) fade_msgs={}",
                has_layered, ok_init, ok_mid, ok_zero, fade_msgs
            ));
        }
        Ok(format!("layered={} fade_msgs={}", has_layered, fade_msgs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_keys_split_modifiers_and_single_key() {
        assert_eq!(hotkey_keys(0, VK_F1), vec!["F1"]);
        assert_eq!(hotkey_keys(MOD_CONTROL | MOD_SHIFT, 'S' as u32), vec!["Ctrl", "Shift", "S"]);
    }

    #[test]
    fn hit_test_matches_all_controls_and_respects_disabled_hotkey() {
        let info = INFO_ICON_FALLBACK;
        let cfg_on = Config {
            hotkey_enabled: true,
            hotkey_vk: VK_F1,
            multi_hotkey_enabled: true,
            multi_hotkey_vk: 'D' as u32,
            scroll_hotkey_enabled: true,
            scroll_hotkey_vk: 'S' as u32,
            ..Default::default()
        };
        let cfg_off = Config {
            hotkey_enabled: false,
            hotkey_vk: 0,
            multi_hotkey_enabled: false,
            multi_hotkey_vk: 0,
            scroll_hotkey_enabled: false,
            scroll_hotkey_vk: 0,
            ..Default::default()
        };
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 120.0, 91.0), Some(HitId::TabGeneral));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 480.0, 91.0), Some(HitId::TabShortcuts));

        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 100.0, 162.0), Some(HitId::ToggleNotify));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 100.0, 202.0), Some(HitId::ToggleKeepSel));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 100.0, 242.0), Some(HitId::ToggleCursor));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 100.0, 282.0), Some(HitId::ToggleAutostart));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 100.0, 322.0), Some(HitId::TogglePrioritize));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 190.0, 322.0), Some(HitId::InfoPrioritize));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 100.0, 362.0), Some(HitId::ToggleAutoCloseShotSet));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 506.0, 450.0), Some(HitId::ResetDir));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 582.0, 450.0), Some(HitId::BrowseDir));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 468.0, 530.0), Some(HitId::FmtPng));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 528.0, 530.0), Some(HitId::FmtJpg));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 588.0, 530.0), Some(HitId::FmtBmp));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 550.0, 621.0), Some(HitId::BtnUpdate));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 485.0, 703.0), Some(HitId::BtnCancel));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 586.0, 703.0), Some(HitId::BtnSave));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 80.0, 485.0, 783.0), Some(HitId::BtnCancel));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 80.0, 586.0, 783.0), Some(HitId::BtnSave));
        assert_eq!(hit_test(PrefsTab::General, &cfg_on, info, 0.0, 12.0, 12.0), None);

        assert_eq!(hit_test(PrefsTab::Shortcuts, &cfg_on, info, 0.0, 100.0, 163.0), Some(HitId::ToggleHotkey));
        assert_eq!(hit_test(PrefsTab::Shortcuts, &cfg_on, info, 0.0, 480.0, 163.0), Some(HitId::CaptureHotkeyBox));
        assert_eq!(hit_test(PrefsTab::Shortcuts, &cfg_on, info, 0.0, 608.0, 163.0), Some(HitId::ClearCaptureHotkey));
        assert_eq!(hit_test(PrefsTab::Shortcuts, &cfg_off, info, 0.0, 480.0, 163.0), None);
        assert_eq!(hit_test(PrefsTab::Shortcuts, &cfg_off, info, 0.0, 608.0, 163.0), None);

        assert_eq!(hit_test(PrefsTab::Shortcuts, &cfg_on, info, 0.0, 100.0, 205.0), Some(HitId::ToggleMultiHotkey));
        assert_eq!(hit_test(PrefsTab::Shortcuts, &cfg_on, info, 0.0, 480.0, 205.0), Some(HitId::MultiHotkeyBox));
        assert_eq!(hit_test(PrefsTab::Shortcuts, &cfg_on, info, 0.0, 608.0, 205.0), Some(HitId::ClearMultiHotkey));
        assert_eq!(hit_test(PrefsTab::Shortcuts, &cfg_off, info, 0.0, 480.0, 205.0), Some(HitId::MultiHotkeyBox));

        assert_eq!(hit_test(PrefsTab::Shortcuts, &cfg_on, info, 0.0, 100.0, 247.0), Some(HitId::ToggleScrollHotkey));
        assert_eq!(hit_test(PrefsTab::Shortcuts, &cfg_on, info, 0.0, 480.0, 247.0), Some(HitId::ScrollHotkeyBox));
        assert_eq!(hit_test(PrefsTab::Shortcuts, &cfg_on, info, 0.0, 608.0, 247.0), Some(HitId::ClearScrollHotkey));
        assert_eq!(hit_test(PrefsTab::Shortcuts, &cfg_off, info, 0.0, 608.0, 247.0), None);

        assert_eq!(hit_test(PrefsTab::Shortcuts, &cfg_on, info, 0.0, 570.0, 292.0), Some(HitId::BtnResetShortcuts));
        for action in ToolbarAction::ALL {
            let b = sc_toolbar_box(action);
            assert_eq!(
                hit_test(PrefsTab::Shortcuts, &cfg_on, info, 0.0, b.x + b.w * 0.5, b.y + b.h * 0.5),
                Some(HitId::ToolbarHotkeyBox(action))
            );
            let d = sc_toolbar_del(action);
            let expected_del = cfg_on.toolbar_shortcuts.get(action).map(|_| HitId::ClearToolbarHotkey(action));
            assert_eq!(
                hit_test(PrefsTab::Shortcuts, &cfg_on, info, 0.0, d.x + d.w * 0.5, d.y + d.h * 0.5),
                expected_del
            );
        }
    }

    #[test]
    fn right_rail_controls_align_cleanly() {
        assert_eq!((TOGGLE_X + TOGGLE_W) as i32, INNER_R as i32);
        assert_eq!((SC_CAP_DEL.x + SC_CAP_DEL.w) as i32, INNER_R as i32);
        assert_eq!((SC_MULTI_DEL.x + SC_MULTI_DEL.w) as i32, INNER_R as i32);
        assert_eq!((SC_SCROLL_DEL.x + SC_SCROLL_DEL.w) as i32, INNER_R as i32);
        assert_eq!((BTN_RESET_SHORTCUTS.x + BTN_RESET_SHORTCUTS.w) as i32, (CARD_X + CARD_W) as i32);
        assert_eq!((BTN_BROWSE.x + BTN_BROWSE.w) as i32, INNER_R as i32);
        assert_eq!((FMT_TRACK.x + FMT_TRACK.w) as i32, INNER_R as i32);
        assert_eq!((BTN_UPDATE.x + BTN_UPDATE.w) as i32, INNER_R as i32);
        assert_eq!((BTN_SAVE_BASE.x + BTN_SAVE_BASE.w) as i32, (CARD_X + CARD_W) as i32);
    }

    #[test]
    fn update_toast_covers_update_button_without_blocking_footer_buttons() {
        let toast_l = TOAST_ANCHOR_RIGHT - crate::toast::CARD_W;
        let toast_t = TOAST_ANCHOR_BOTTOM - crate::toast::CARD_H;
        assert!(toast_l < BTN_UPDATE.x && TOAST_ANCHOR_RIGHT >= BTN_UPDATE.x + BTN_UPDATE.w);
        assert!(toast_t <= BTN_UPDATE.y && TOAST_ANCHOR_BOTTOM >= BTN_UPDATE.y + BTN_UPDATE.h);
        const {
            assert!(TOAST_ANCHOR_BOTTOM < BTN_CANCEL_BASE.y);
            assert!(TOAST_ANCHOR_BOTTOM < BTN_SAVE_BASE.y);
        }
    }

    #[test]
    fn fade_alpha_is_smooth_for_open_and_close() {
        assert_eq!(fade_alpha(0, ENTER_FADE_MS, true), (0, false));
        let in_mid = fade_alpha(ENTER_FADE_MS / 2, ENTER_FADE_MS, true).0;
        assert!(in_mid > 180 && in_mid < 255, "fade-in midpoint={}", in_mid);
        assert_eq!(fade_alpha(ENTER_FADE_MS, ENTER_FADE_MS, true), (255, true));

        assert_eq!(fade_alpha(0, EXIT_FADE_MS, false), (255, false));
        let out_early = fade_alpha(EXIT_FADE_MS / 5, EXIT_FADE_MS, false).0;
        assert!(out_early > 240, "fade-out should ease in gently, got {}", out_early);
        assert_eq!(fade_alpha(EXIT_FADE_MS, EXIT_FADE_MS, false), (0, true));
    }
}
