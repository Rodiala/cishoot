use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr;

use crate::capture::{
    create_geist_font, create_typographic_format, fill_round, lerp_color, stroke_round,
};
use crate::config::{default_save_dir, format_hotkey, next_screenshot_name, Config, SaveFormat};
use crate::win32::*;

const OPTIONS_CLASS: &str = "Cishoot.Options";
const TIMER_ANIM: usize = 2;

const CLIENT_W: i32 = 540;
const CLIENT_H: i32 = 618;
const SUPERSAMPLE: f32 = 2.0;

// Cishoot Obsidian Dark palette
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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HitId {
    ToggleNotify,
    ToggleKeepSel,
    ToggleCursor,
    ToggleAutostart,
    TogglePrioritize,
    InfoPrioritize,
    ToggleHotkey,
    HotkeyBox,
    BrowseDir,
    ResetDir,
    FmtPng,
    FmtJpg,
    FmtBmp,
    BtnCancel,
    BtnSave,
}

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

// Strict 4px logical grid (single window, shared x=40..500 inner rail, x=24..516 outer rail)
const MARGIN_X: f32 = 24.0;
const CARD_X: f32 = MARGIN_X;
const CARD_W: f32 = (CLIENT_W as f32) - MARGIN_X * 2.0; // 492
const INNER_L: f32 = CARD_X + 16.0; // 40
const INNER_R: f32 = CARD_X + CARD_W - 16.0; // 500
const INNER_W: f32 = INNER_R - INNER_L; // 460

const HEADER_DIV_Y: f32 = 68.0;

const BEHAVIOR_LABEL_Y: f32 = 82.0;
const GENERAL_Y: f32 = 102.0;
const ROW_H: f32 = 38.0;
const GENERAL_ROWS: usize = 5;
const GENERAL_H: f32 = ROW_H * (GENERAL_ROWS as f32); // 190
const TOGGLE_W: f32 = 38.0;
const TOGGLE_H: f32 = 20.0;
const TOGGLE_X: f32 = INNER_R - TOGGLE_W; // 462
const INFO_ICON_D: f32 = 16.0;
const INFO_ICON_FALLBACK: RectFBox = RectFBox::new(178.0, 261.0, 24.0, 24.0);

const HOTKEY_LABEL_Y: f32 = 308.0;
const HOTKEY_Y: f32 = 328.0;
const HOTKEY_H: f32 = 54.0;
const HK_BOX: RectFBox = RectFBox::new(328.0, 338.0, 172.0, 34.0);

const OUTPUT_LABEL_Y: f32 = 398.0;
const OUTPUT_Y: f32 = 418.0;
const OUTPUT_ROW1_H: f32 = 68.0;
const OUTPUT_ROW2_H: f32 = 50.0;
const OUTPUT_H: f32 = OUTPUT_ROW1_H + OUTPUT_ROW2_H; // 118
const PATH_BOX: RectFBox = RectFBox::new(INNER_L, 432.0, 308.0, 32.0);
const BTN_RESET_DIR: RectFBox = RectFBox::new(356.0, 432.0, 60.0, 32.0);
const BTN_BROWSE: RectFBox = RectFBox::new(424.0, 432.0, 76.0, 32.0);

const FMT_TRACK: RectFBox = RectFBox::new(316.0, 495.0, 184.0, 32.0);
const FMT_PNG_BOX: RectFBox = RectFBox::new(319.0, 498.0, 58.0, 26.0);
const FMT_JPG_BOX: RectFBox = RectFBox::new(379.0, 498.0, 58.0, 26.0);
const FMT_BMP_BOX: RectFBox = RectFBox::new(439.0, 498.0, 58.0, 26.0);

const FOOTER_DIV_Y: f32 = 552.0;
const BTN_CANCEL: RectFBox = RectFBox::new(324.0, 564.0, 82.0, 34.0);
const BTN_SAVE: RectFBox = RectFBox::new(416.0, 564.0, 100.0, 34.0);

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

    toggle_anim: [f32; 6],
    animating: bool,

    hover: Option<HitId>,
    info_rect: RectFBox,
    info_pinned: bool,
    recording_hotkey: bool,

    on_apply: fn(Config, bool),
    on_recording_changed: fn(bool),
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

fn set_recording(st: &mut OptionsState, recording: bool) -> Option<fn(bool)> {
    if st.recording_hotkey == recording {
        return None;
    }
    st.recording_hotkey = recording;
    RECORDING_HOTKEY.with(|f| f.set(recording));
    Some(st.on_recording_changed)
}

fn toggle_targets(st: &OptionsState) -> [f32; 6] {
    [
        if st.cfg.show_notifications { 1.0 } else { 0.0 },
        if st.cfg.keep_selection { 1.0 } else { 0.0 },
        if st.cfg.capture_cursor { 1.0 } else { 0.0 },
        if st.autostart { 1.0 } else { 0.0 },
        if st.cfg.prioritize_screenshot { 1.0 } else { 0.0 },
        if st.cfg.hotkey_enabled { 1.0 } else { 0.0 },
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

fn hotkey_toggle_rect() -> RectFBox {
    RectFBox::new(INNER_L, HOTKEY_Y + (HOTKEY_H - TOGGLE_H) * 0.5, TOGGLE_W, TOGGLE_H)
}

fn hotkey_toggle_hit() -> RectFBox {
    RectFBox::new(CARD_X + 6.0, HOTKEY_Y + 6.0, 224.0, HOTKEY_H - 12.0)
}

fn hit_test(hotkey_enabled: bool, info_rect: RectFBox, px: f32, py: f32) -> Option<HitId> {
    if BTN_SAVE.contains(px, py) {
        return Some(HitId::BtnSave);
    }
    if BTN_CANCEL.contains(px, py) {
        return Some(HitId::BtnCancel);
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
    if hotkey_toggle_hit().contains(px, py) {
        return Some(HitId::ToggleHotkey);
    }
    if hotkey_enabled && HK_BOX.contains(px, py) {
        return Some(HitId::HotkeyBox);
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
    None
}

fn hotkey_keys(mods: u32, vk: u32) -> Vec<String> {
    let raw = format_hotkey(mods, vk);
    let parts: Vec<String> = raw
        .split(" + ")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        vec!["None".to_string()]
    } else {
        parts
    }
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
    on_apply: fn(Config, bool),
    on_recording_changed: fn(bool),
    on_close: fn(),
) {
    unsafe {
        let existing = OPT_HWND.with(|h| *h.borrow());
        if existing != 0 && IsWindow(existing) != 0 {
            SetForegroundWindow(existing);
            SetFocus(existing);
            return;
        }

        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU;
        let ex_style = WS_EX_DLGMODALFRAME;
        let sys_dpi = GetDpiForSystem().max(96);
        let init_scale = (sys_dpi as f32) / 96.0;
        let mut phys_w = ((CLIENT_W as f32) * init_scale).round() as i32;
        let mut phys_h = ((CLIENT_H as f32) * init_scale).round() as i32;
        let mut wr = RECT::new(0, 0, phys_w, phys_h);
        if AdjustWindowRectExForDpi(&mut wr, style, 0, ex_style, sys_dpi) == 0 {
            AdjustWindowRectEx(&mut wr, style, 0, ex_style);
        }
        let win_w = wr.width();
        let win_h = wr.height();

        let sw = GetSystemMetrics(0);
        let sh = GetSystemMetrics(1);
        let x = ((sw - win_w) / 2).max(0);
        let y = ((sh - win_h) / 2).max(0);

        let cname = wide(OPTIONS_CLASS);
        let title = wide("Cishoot Preferences");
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
            on_close();
            return;
        }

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
            phys_h = ((CLIENT_H as f32) * scale).round() as i32;
            let mut wr2 = RECT::new(0, 0, phys_w, phys_h);
            if AdjustWindowRectExForDpi(&mut wr2, style, 0, ex_style, win_dpi) == 0 {
                AdjustWindowRectEx(&mut wr2, style, 0, ex_style);
            }
            let x2 = ((sw - wr2.width()) / 2).max(0);
            let y2 = ((sh - wr2.height()) / 2).max(0);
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
            if cfg_init.hotkey_enabled { 1.0 } else { 0.0 },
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
                toggle_anim: init_toggles,
                animating: false,
                hover: None,
                info_rect: INFO_ICON_FALLBACK,
                info_pinned: false,
                recording_hotkey: false,
                on_apply,
                on_recording_changed,
                on_close,
            });
        });
        RECORDING_HOTKEY.with(|f| f.set(false));

        let _ = timeBeginPeriod(1);
        SetTimer(hwnd, TIMER_ANIM, 16, ptr::null());

        ShowWindow(hwnd, SW_SHOW);
        UpdateWindow(hwnd);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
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

/// Draws the Cishoot vector logo (Monolith — Vermilion / Cream / Obsidian) scaled to square `(x, y, s)`.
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

/// Renders the anti-aliased Cishoot vector logo into an HICON of `size x size`.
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
        "ON: Runs Cishoot as administrator so the shortcut works",
        "over Task Manager, admin apps, and open Preferences.",
        "OFF: Removes administrator access (elevated startup is",
        "removed now; restart Cishoot to drop the current session).",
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

struct OptionsView<'a> {
    cfg: &'a Config,
    toggle_anim: &'a [f32; 6],
    hover: Option<HitId>,
    info_pinned: bool,
    recording_hotkey: bool,
    scale: f32,
}

unsafe fn paint_options_surface(g: *mut GpGraphics, fonts: &OptFonts, view: OptionsView<'_>) -> RectFBox {
    let line_w = SUPERSAMPLE;
    let rs = view.scale * SUPERSAMPLE;
    let sx = |v: f32| (v * view.scale).round() * SUPERSAMPLE;
    let sr = |v: f32| (v * rs).max(2.0);
    let box_rc = |b: RectFBox| RectF::new(sx(b.x), sx(b.y), sx(b.w), sx(b.h));
    let full_w = sx(CLIENT_W as f32);
    let full_h = sx(CLIENT_H as f32);

    GdipSetSmoothingMode(g, SmoothingModeHighQuality);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);
    GdipSetTextRenderingHint(g, TextRenderingHintAntiAlias);

    fill_rect(g, 0.0, 0.0, full_w, full_h, COL_BG);

    draw_app_logo(g, sx(MARGIN_X), sx(22.0), sx(32.0));
    draw_text_cached(
        g,
        fonts.title,
        fonts.fmt_near,
        "Cishoot",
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
    let ver = "v0.2.0";
    let ver_w = measure_w(g, fonts.meta, fonts.fmt_near, ver) + 2.0;
    draw_text_cached(
        g,
        fonts.meta,
        fonts.fmt_near,
        ver,
        RectF::new(sx(CARD_X + CARD_W) - ver_w, sx(28.0), ver_w, sx(20.0)),
        COL_INK_MUTED,
    );

    fill_rect(g, sx(CARD_X), sx(HEADER_DIV_Y), sx(CARD_W), line_w, COL_HAIRLINE);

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
    ];
    let mut info_rect_log = INFO_ICON_FALLBACK;
    let mut info_top_px = 0.0f32;
    let info_active = view.info_pinned || view.hover == Some(HitId::InfoPrioritize);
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
            RectF::new(sx(INNER_L), sx(ry), sx(340.0), sx(ROW_H)),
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
        "Capture shortcut",
        RectF::new(sx(CARD_X + 2.0), sx(HOTKEY_LABEL_Y), sx(220.0), sx(16.0)),
        COL_INK_SECONDARY,
    );
    draw_panel(g, sx(CARD_X), sx(HOTKEY_Y), sx(CARD_W), sx(HOTKEY_H), sr(10.0), line_w);

    let hk_tog_hover = view.hover == Some(HitId::ToggleHotkey);
    let hk_tr = hotkey_toggle_rect();
    draw_toggle(g, sx(hk_tr.x), sx(hk_tr.y), sx(hk_tr.w), sx(hk_tr.h), view.toggle_anim[5], hk_tog_hover);
    draw_text_cached(
        g,
        fonts.body,
        fonts.fmt_near,
        "Global shortcut",
        RectF::new(sx(INNER_L + TOGGLE_W + 12.0), sx(HOTKEY_Y), sx(200.0), sx(HOTKEY_H)),
        if view.cfg.hotkey_enabled { COL_INK_PRIMARY } else { COL_INK_MUTED },
    );

    let hk_box_hover = view.hover == Some(HitId::HotkeyBox);
    let hk_bg = if !view.cfg.hotkey_enabled {
        COL_WELL_DEEP
    } else if view.recording_hotkey {
        COL_RECORD_BG
    } else if hk_box_hover {
        COL_SURFACE_HOVER
    } else {
        COL_SURFACE_2
    };
    let hk_border = if !view.cfg.hotkey_enabled {
        COL_HAIRLINE
    } else if view.recording_hotkey {
        COL_ACCENT
    } else if hk_box_hover {
        COL_HAIRLINE_KEYCAP
    } else {
        COL_HAIRLINE_STRONG
    };
    let hk_rc = box_rc(HK_BOX);
    fill_round(g, hk_rc.x, hk_rc.y, hk_rc.width, hk_rc.height, sr(7.0), hk_bg);
    stroke_round(g, hk_rc, sr(7.0), hk_border, if view.recording_hotkey { 1.5 * line_w } else { line_w });

    if view.recording_hotkey {
        draw_text_cached(g, fonts.body_bold, fonts.fmt_center, "Press any key...", hk_rc, COL_RECORD_TEXT);
    } else {
        let keys = hotkey_keys(view.cfg.hotkey_mods, view.cfg.hotkey_vk);
        let kh = sx(24.0);
        let kpad_x = sx(9.0);
        let kmin_w = sx(32.0);
        let kgap = sx(5.0);
        let widths: Vec<f32> = keys
            .iter()
            .map(|k| (measure_w(g, fonts.key, fonts.fmt_center, k) + kpad_x * 2.0).max(kmin_w))
            .collect();
        let total_w: f32 = widths.iter().sum::<f32>() + kgap * (keys.len().saturating_sub(1) as f32);
        let mut kx = (hk_rc.x + (hk_rc.width - total_w) * 0.5).round();
        let ky = (hk_rc.y + (hk_rc.height - kh) * 0.5).round();
        let kstyle = KeycapStyle {
            font: fonts.key,
            fmt: fonts.fmt_center,
            radius: sr(5.0),
            stroke_w: line_w,
            enabled: view.cfg.hotkey_enabled,
        };
        for (k, kw) in keys.iter().zip(widths.iter()) {
            draw_keycap(g, RectF::new(kx, ky, *kw, kh), k, kstyle);
            kx += *kw + kgap;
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
        RectF::new(sx(INNER_L + 2.0), sx(468.0), prefix_w + 4.0, sx(16.0)),
        COL_INK_MUTED,
    );
    draw_text_cached(
        g,
        fonts.meta,
        fonts.fmt_near,
        &next_name,
        RectF::new(sx(INNER_L + 2.0) + prefix_w, sx(468.0), sx(INNER_W) - prefix_w, sx(16.0)),
        COL_INK_SECONDARY,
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

    fill_rect(g, sx(CARD_X), sx(FOOTER_DIV_Y), sx(CARD_W), line_w, COL_HAIRLINE);

    let hy = sx(571.0);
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
    let cancel_rc = box_rc(BTN_CANCEL);
    fill_round(g, cancel_rc.x, cancel_rc.y, cancel_rc.width, cancel_rc.height, sr(7.0), if cancel_hover { COL_SURFACE_HOVER } else { COL_SURFACE_2 });
    stroke_round(g, cancel_rc, sr(7.0), if cancel_hover { COL_HAIRLINE_KEYCAP } else { COL_HAIRLINE_STRONG }, line_w);
    draw_text_cached(g, fonts.body, fonts.fmt_center, "Cancel", cancel_rc, COL_INK_PRIMARY);

    let save_hover = view.hover == Some(HitId::BtnSave);
    let save_rc = box_rc(BTN_SAVE);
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
                toggle_anim: &st.toggle_anim,
                hover: st.hover,
                info_pinned: st.info_pinned,
                recording_hotkey: st.recording_hotkey,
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

/// Renders the exact 2x-supersampled Options dialog surface to PNG for `--selftest`.
pub(crate) fn render_options_preview(
    path: &str,
    cfg: &Config,
    autostart: bool,
    info_open: bool,
    recording_hotkey: bool,
    scale: f32,
) -> Result<(), String> {
    let pw = ((CLIENT_W as f32) * scale).round() as i32;
    let ph = ((CLIENT_H as f32) * scale).round() as i32;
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
        if cfg.hotkey_enabled { 1.0 } else { 0.0 },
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
                    toggle_anim: &toggles,
                    hover: None,
                    info_pinned: info_open,
                    recording_hotkey,
                    scale,
                },
            );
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
        st.cfg.hotkey_mods = mods;
        st.cfg.hotkey_vk = vk;
        let cb = set_recording(st, false);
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
                let inv = if st.scale > 0.0 { 1.0 / st.scale } else { 1.0 };
                let next = hit_test(st.cfg.hotkey_enabled, st.info_rect, raw_x * inv, raw_y * inv);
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
        WM_LBUTTONDOWN => {
            let raw_x = loword_i32(lparam) as f32;
            let raw_y = hiword_i32(lparam) as f32;

            enum ClickAction {
                None,
                Repaint,
                BrowseDir,
                Cancel,
                Save,
            }

            let (action, rec_cb) = OPT_STATE.with(|s| {
                let Ok(mut b) = s.try_borrow_mut() else { return (ClickAction::None, None) };
                let Some(st) = b.as_mut() else { return (ClickAction::None, None) };
                let inv = if st.scale > 0.0 { 1.0 / st.scale } else { 1.0 };
                let hit = hit_test(st.cfg.hotkey_enabled, st.info_rect, raw_x * inv, raw_y * inv);

                let mut rec_change = None;
                if hit != Some(HitId::HotkeyBox) && st.recording_hotkey {
                    rec_change = set_recording(st, false).map(|f| (f, false));
                }
                if hit != Some(HitId::InfoPrioritize) && st.info_pinned {
                    st.info_pinned = false;
                }

                let act = match hit {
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
                    Some(HitId::InfoPrioritize) => {
                        st.info_pinned = !st.info_pinned;
                        ClickAction::Repaint
                    }
                    Some(HitId::ToggleHotkey) => {
                        st.cfg.hotkey_enabled = !st.cfg.hotkey_enabled;
                        st.animating = true;
                        ClickAction::Repaint
                    }
                    Some(HitId::HotkeyBox) => {
                        let next = !st.recording_hotkey;
                        rec_change = set_recording(st, next).map(|f| (f, next));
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
                        set_recording(st, false)
                    });
                    if let Some(f) = cb {
                        f(false);
                    }
                    InvalidateRect(hwnd, ptr::null(), 0);
                    return 0;
                }
                if is_modifier_vk(vk) {
                    return 0;
                }
                capture_hotkey_key(vk);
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
                set_recording(st, false)
            });
            if let Some(f) = cb {
                f(false);
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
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
        assert_eq!(hit_test(true, info, 100.0, 120.0), Some(HitId::ToggleNotify));
        assert_eq!(hit_test(true, info, 100.0, 158.0), Some(HitId::ToggleKeepSel));
        assert_eq!(hit_test(true, info, 100.0, 196.0), Some(HitId::ToggleCursor));
        assert_eq!(hit_test(true, info, 100.0, 234.0), Some(HitId::ToggleAutostart));
        assert_eq!(hit_test(true, info, 100.0, 272.0), Some(HitId::TogglePrioritize));
        assert_eq!(hit_test(true, info, 190.0, 272.0), Some(HitId::InfoPrioritize));
        assert_eq!(hit_test(true, info, 100.0, 355.0), Some(HitId::ToggleHotkey));
        assert_eq!(hit_test(true, info, 410.0, 355.0), Some(HitId::HotkeyBox));
        assert_eq!(hit_test(false, info, 410.0, 355.0), None);
        assert_eq!(hit_test(true, info, 386.0, 448.0), Some(HitId::ResetDir));
        assert_eq!(hit_test(true, info, 462.0, 448.0), Some(HitId::BrowseDir));
        assert_eq!(hit_test(true, info, 348.0, 511.0), Some(HitId::FmtPng));
        assert_eq!(hit_test(true, info, 408.0, 511.0), Some(HitId::FmtJpg));
        assert_eq!(hit_test(true, info, 468.0, 511.0), Some(HitId::FmtBmp));
        assert_eq!(hit_test(true, info, 365.0, 581.0), Some(HitId::BtnCancel));
        assert_eq!(hit_test(true, info, 466.0, 581.0), Some(HitId::BtnSave));
        assert_eq!(hit_test(true, info, 12.0, 12.0), None);
    }

    #[test]
    fn right_rail_controls_align_cleanly() {
        assert_eq!((TOGGLE_X + TOGGLE_W) as i32, INNER_R as i32);
        assert_eq!((HK_BOX.x + HK_BOX.w) as i32, INNER_R as i32);
        assert_eq!((BTN_BROWSE.x + BTN_BROWSE.w) as i32, INNER_R as i32);
        assert_eq!((FMT_TRACK.x + FMT_TRACK.w) as i32, INNER_R as i32);
        assert_eq!((BTN_SAVE.x + BTN_SAVE.w) as i32, (CARD_X + CARD_W) as i32);
    }
}
