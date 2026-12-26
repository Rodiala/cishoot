use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr;

use crate::capture::{
    create_geist_font, create_typographic_format, fill_round, stroke_round,
};
use crate::clipboard::{copy_bgra_reliable, copy_files_hdrop};
use crate::config::{SaveFormat, SheetLayout};
use crate::overlay::SnapshotPayload;
use crate::session::{
    compose_sheet_bgra, load_png_bgra, remove_session_dir, Session, SetCopyMode, Snapshot,
};
use crate::win32::*;

const STRIP_CLASS: &str = "Cishot.Strip";
const TIMER_FEEDBACK: usize = 3;

// Obsidian Dark tokens matching options.rs
const COL_BG: u32 = 0xFF_0B0B0F;
const COL_SURFACE_1: u32 = 0xFF_1E1E26;
const COL_SURFACE_2: u32 = 0xFF_272731;
const COL_SURFACE_KEYCAP: u32 = 0xFF_31313E;
const COL_SURFACE_HOVER: u32 = 0xFF_353544;
const COL_WELL_DEEP: u32 = 0xFF_14141A;
const COL_HAIRLINE: u32 = 0xFF_383847;
const COL_HAIRLINE_KEYCAP: u32 = 0xFF_5B5B6E;
const COL_INK_PRIMARY: u32 = 0xFF_F5F5F7;
const COL_INK_SECONDARY: u32 = 0xFF_B6B6C2;
const COL_INK_MUTED: u32 = 0xFF_9494A3;
const COL_ACCENT: u32 = 0xFF_3B82F6;
const COL_PRIMARY_BTN: u32 = 0xFF_F4F4F6;
const COL_PRIMARY_BTN_HOVER: u32 = 0xFF_FFFFFF;
const COL_PRIMARY_BTN_INK: u32 = 0xFF_111114;
const COL_OK_BG: u32 = 0xFF_166534;
const COL_OK_BORDER: u32 = 0xFF_22C55E;
const COL_OK_TEXT: u32 = 0xFF_DCFCE7;
const COL_DANGER_BG: u32 = 0xFF_3A181B;
const COL_DANGER_BORDER: u32 = 0xFF_7F2930;
const COL_DANGER_TEXT: u32 = 0xFF_FCA5A5;

// Logical dimensions (scaled by monitor DPI)
const PANEL_W: f32 = 256.0;
const PAD: f32 = 12.0;
const HEAD_H: f32 = 54.0;
const CARD_W: f32 = PANEL_W - PAD * 2.0;
const CARD_H: f32 = 104.0;
const CARD_GAP: f32 = 8.0;
const FOOT_H_ALBUM: f32 = 160.0;
const FOOT_H_PICTURE: f32 = 196.0;
const MAX_PANEL_H: f32 = 680.0;
const MIN_PANEL_H: f32 = 340.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum StripHit {
    Header,
    HidePanel,
    Preview(char),
    Remove(char),
    EmptySlotAdd,
    ModeAlbum,
    ModePicture,
    LayoutAuto,
    LayoutVertical,
    LayoutHorizontal,
    CopyAll,
    NewShot,
    SaveAll,
    Close,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Feedback {
    None,
    CopiedImage,
    CopiedFiles,
}

pub struct StripCallbacks {
    pub owner_hwnd: HWND,
    pub on_new_capture: fn(),
    pub get_save_cfg: fn() -> (String, SaveFormat),
    pub get_auto_close: fn() -> bool,
    pub on_layout_changed: fn(SheetLayout),
    pub on_notify: fn(String, String, u32),
}

struct StripState {
    hwnd: HWND,
    hinst: HINSTANCE,
    session: Session,
    cbs: StripCallbacks,
    pos: Option<(i32, i32)>,
    scale: f32,
    scroll_y: f32,
    feedback: Feedback,
    hover: Option<StripHit>,
    tracking_leave: bool,
    files_on_clipboard: bool,
    auto_files_for_tall: bool,
    last_clipboard_dir: Option<PathBuf>,
    dragging: bool,
    drag_cursor: POINT,
    drag_win: (i32, i32),
    win_size: (i32, i32),
}

struct StripFonts {
    fam_reg: *mut GpFontFamily,
    fam_bold: *mut GpFontFamily,
    title: *mut GpFont,
    body: *mut GpFont,
    body_bold: *mut GpFont,
    meta: *mut GpFont,
    badge: *mut GpFont,
    fmt_near: *mut GpStringFormat,
    fmt_center: *mut GpStringFormat,
}

impl StripFonts {
    unsafe fn create(scale: f32) -> Self {
        let (fam_bold, title) = create_geist_font(13.5 * scale, true);
        let (fam_reg, body) = create_geist_font(12.0 * scale, false);
        let mut body_bold: *mut GpFont = ptr::null_mut();
        let mut badge: *mut GpFont = ptr::null_mut();
        if !fam_bold.is_null() {
            let _ = GdipCreateFont(fam_bold, 12.0 * scale, FontStyleBold, UnitPixel, &mut body_bold);
            let _ = GdipCreateFont(fam_bold, 10.5 * scale, FontStyleBold, UnitPixel, &mut badge);
        }
        let mut meta: *mut GpFont = ptr::null_mut();
        if !fam_reg.is_null() {
            let _ = GdipCreateFont(fam_reg, 10.5 * scale, FontStyleRegular, UnitPixel, &mut meta);
        }
        let fmt_near = create_typographic_format();
        if !fmt_near.is_null() {
            let _ = GdipSetStringFormatAlign(fmt_near, StringAlignmentNear);
            let _ = GdipSetStringFormatLineAlign(fmt_near, StringAlignmentCenter);
        }
        let fmt_center = create_typographic_format();
        if !fmt_center.is_null() {
            let _ = GdipSetStringFormatAlign(fmt_center, StringAlignmentCenter);
            let _ = GdipSetStringFormatLineAlign(fmt_center, StringAlignmentCenter);
        }
        Self { fam_reg, fam_bold, title, body, body_bold, meta, badge, fmt_near, fmt_center }
    }

    unsafe fn dispose(self) {
        if !self.fmt_center.is_null() { GdipDeleteStringFormat(self.fmt_center); }
        if !self.fmt_near.is_null() { GdipDeleteStringFormat(self.fmt_near); }
        if !self.badge.is_null() { GdipDeleteFont(self.badge); }
        if !self.meta.is_null() { GdipDeleteFont(self.meta); }
        if !self.body_bold.is_null() { GdipDeleteFont(self.body_bold); }
        if !self.body.is_null() { GdipDeleteFont(self.body); }
        if !self.title.is_null() { GdipDeleteFont(self.title); }
        if !self.fam_reg.is_null() { GdipDeleteFontFamily(self.fam_reg); }
        if !self.fam_bold.is_null() { GdipDeleteFontFamily(self.fam_bold); }
    }
}

thread_local! {
    static STRIP: RefCell<Option<StripState>> = const { RefCell::new(None) };
}

pub fn register_strip_class(hinst: HINSTANCE) {
    unsafe {
        let cname = wide(STRIP_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: strip_proc,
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

pub fn init_strip(hinst: HINSTANCE, initial_layout: SheetLayout, cbs: StripCallbacks) {
    let scale = unsafe { (GetDpiForSystem() as f32 / 96.0).clamp(1.0, 2.5) };
    let mut session = Session::new_temp();
    session.sheet_layout = initial_layout;
    STRIP.with(|cell| {
        *cell.borrow_mut() = Some(StripState {
            hwnd: 0,
            hinst,
            session,
            cbs,
            pos: None,
            scale,
            scroll_y: 0.0,
            feedback: Feedback::None,
            hover: None,
            tracking_leave: false,
            files_on_clipboard: false,
            auto_files_for_tall: false,
            last_clipboard_dir: None,
            dragging: false,
            drag_cursor: POINT::default(),
            drag_win: (0, 0),
            win_size: ((PANEL_W * scale).round() as i32, (MIN_PANEL_H * scale).round() as i32),
        });
    });
}

pub fn snapshot_count() -> usize {
    STRIP.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.session.snapshots.len()))
            .unwrap_or(0)
    })
}

fn refresh_hwnd_after_unlock(hwnd: Option<HWND>) {
    if let Some(h) = hwnd {
        unsafe {
            InvalidateRect(h, ptr::null(), 0);
            UpdateWindow(h);
        }
    }
}

const TALL_SHOT_RATIO: f64 = 1.8;

fn is_tall_shot(width: i32, height: i32) -> bool {
    width > 0 && height > 0 && (height as f64) > (width as f64) * TALL_SHOT_RATIO
}

fn next_copy_mode_on_add(
    current: SetCopyMode,
    auto_files_for_tall: bool,
    width: i32,
    height: i32,
) -> (SetCopyMode, bool, bool) {
    if is_tall_shot(width, height) && current == SetCopyMode::OnePicture {
        (SetCopyMode::Album, true, true)
    } else {
        (current, auto_files_for_tall, false)
    }
}

fn sync_copy_mode_after_removal(
    current: SetCopyMode,
    auto_files_for_tall: bool,
    snapshots: &[Snapshot],
) -> (SetCopyMode, bool) {
    if auto_files_for_tall && !snapshots.iter().any(|s| is_tall_shot(s.width, s.height)) {
        (SetCopyMode::OnePicture, false)
    } else {
        (current, auto_files_for_tall)
    }
}

pub fn add_snapshot(payload: SnapshotPayload) {
    let (msg, notify, is_err, paint_hwnd) = STRIP.with(|cell| {
        let Ok(mut b) = cell.try_borrow_mut() else {
            return ("Strip state unavailable".into(), None, true, None);
        };
        let Some(st) = b.as_mut() else {
            return ("Strip not initialized".into(), None, true, None);
        };
        let notify = st.cbs.on_notify;
        let was_empty = st.session.is_empty();
        match st.session.add(
            &payload.bgra,
            payload.width,
            payload.height,
            payload.scale,
            payload.comment_count,
        ) {
            Ok(letter) => {
                let count = st.session.snapshots.len();
                st.feedback = Feedback::None;
                if was_empty {
                    // Place strip on the monitor where the user just captured.
                    st.pos = None;
                    st.scale = payload.scale.clamp(1.0, 2.5);
                }
                let (next_mode, next_auto, auto_switched) = next_copy_mode_on_add(
                    st.session.copy_mode,
                    st.auto_files_for_tall,
                    payload.width,
                    payload.height,
                );
                st.session.copy_mode = next_mode;
                st.auto_files_for_tall = next_auto;
                let mode = st.session.copy_mode;
                let total_h = content_height(count);
                let view_h = list_view_height(
                    panel_height_logical(
                        count,
                        mode,
                        max_panel_h_logical(st, Some(payload.anchor_pt)),
                    ),
                    mode,
                );
                st.scroll_y = (total_h - view_h).max(0.0);
                let h = unsafe { show_or_refresh_locked(st, Some(payload.anchor_pt)) };
                let msg = if auto_switched {
                    format!(
                        "Added Shot {} ({}×{}). Switched to Files to keep HD width.",
                        letter, payload.width, payload.height
                    )
                } else {
                    format!("Added Shot {} ({} in set). Click + Add for more, then Copy image.", letter, count)
                };
                (msg, Some(notify), false, h)
            }
            Err(e) => (e, Some(notify), true, None),
        }
    });
    // Paint AFTER dropping STRIP RefMut so WM_PAINT can borrow STRIP cleanly.
    refresh_hwnd_after_unlock(paint_hwnd);
    if let Some(n) = notify {
        let title = if is_err { "Cishot set error" } else { "Cishot" };
        n(title.into(), msg, if is_err { NIIF_WARNING } else { NIIF_INFO });
    }
}

pub fn hide_strip() {
    STRIP.with(|cell| {
        if let Ok(b) = cell.try_borrow() {
            if let Some(st) = b.as_ref() {
                if st.hwnd != 0 {
                    unsafe { ShowWindow(st.hwnd, SW_HIDE); }
                }
            }
        }
    });
}

pub fn show_if_nonempty() {
    let paint_hwnd = STRIP.with(|cell| {
        let Ok(mut b) = cell.try_borrow_mut() else { return None };
        let st = b.as_mut()?;
        if !st.session.is_empty() {
            unsafe { show_or_refresh_locked(st, None) }
        } else {
            None
        }
    });
    refresh_hwnd_after_unlock(paint_hwnd);
}

pub fn destroy_strip() {
    let taken = STRIP.with(|cell| cell.try_borrow_mut().ok().and_then(|mut b| b.take()));
    if let Some(mut st) = taken {
        crate::preview::close_preview();
        st.session.clear();
        if st.hwnd != 0 {
            unsafe { DestroyWindow(st.hwnd); }
        }
    }
}

fn work_area_for_point(st: &StripState, anchor: Option<POINT>) -> RECT {
    unsafe {
        let pt = match (anchor, st.pos) {
            (Some(a), None) => a,
            (_, Some((x, y))) => POINT { x, y },
            (None, None) => POINT { x: 0, y: 0 },
        };
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if mon != 0 {
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                rcMonitor: RECT::default(),
                rcWork: RECT::default(),
                dwFlags: 0,
            };
            if GetMonitorInfoW(mon, &mut mi) != 0 {
                return mi.rcWork;
            }
        }
        RECT::new(0, 0, GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN))
    }
}

fn max_panel_h_logical(st: &StripState, anchor: Option<POINT>) -> f32 {
    let wa = work_area_for_point(st, anchor);
    let avail = (wa.height() as f32 / st.scale) - 32.0;
    avail.clamp(MIN_PANEL_H, MAX_PANEL_H)
}

fn display_slot_count(count: usize) -> usize {
    if count == 1 { 2 } else { count }
}

fn content_height(count: usize) -> f32 {
    let slots = display_slot_count(count);
    if slots == 0 {
        return 0.0;
    }
    (slots as f32) * CARD_H + ((slots - 1) as f32) * CARD_GAP
}

fn footer_h(mode: SetCopyMode) -> f32 {
    match mode {
        SetCopyMode::OnePicture => FOOT_H_PICTURE,
        SetCopyMode::Album => FOOT_H_ALBUM,
    }
}

fn panel_height_logical(count: usize, mode: SetCopyMode, max_h: f32) -> f32 {
    let fh = footer_h(mode);
    let min_h = HEAD_H + PAD * 2.0 + CARD_H + fh;
    let desired = HEAD_H + PAD * 2.0 + content_height(count) + fh;
    desired.clamp(min_h, max_h.max(min_h))
}

fn list_view_height(panel_h: f32, mode: SetCopyMode) -> f32 {
    (panel_h - HEAD_H - footer_h(mode) - PAD * 2.0).max(CARD_H)
}

fn hide_button_rect() -> (f32, f32, f32, f32) {
    (PANEL_W - PAD - 22.0, (HEAD_H - 22.0) * 0.5, 22.0, 22.0)
}

unsafe fn ensure_window_locked(st: &mut StripState) {
    if st.hwnd != 0 {
        return;
    }
    let cname = wide(STRIP_CLASS);
    let title = wide("Cishot Set");
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        cname.as_ptr(),
        title.as_ptr(),
        WS_POPUP | WS_CLIPCHILDREN,
        0,
        0,
        10,
        10,
        st.cbs.owner_hwnd,
        0,
        st.hinst,
        ptr::null_mut(),
    );
    if hwnd != 0 {
        st.hwnd = hwnd;
    }
}

unsafe fn show_or_refresh_locked(st: &mut StripState, anchor: Option<POINT>) -> Option<HWND> {
    if st.session.is_empty() {
        if st.hwnd != 0 {
            ShowWindow(st.hwnd, SW_HIDE);
        }
        return None;
    }
    ensure_window_locked(st);
    if st.hwnd == 0 {
        return None;
    }
    let wa = work_area_for_point(st, anchor);
    let mode = st.session.copy_mode;
    let max_h = ((wa.height() as f32 / st.scale) - 32.0).clamp(MIN_PANEL_H, MAX_PANEL_H);
    let panel_h = panel_height_logical(st.session.snapshots.len(), mode, max_h);
    let view_h = list_view_height(panel_h, mode);
    let max_scroll = (content_height(st.session.snapshots.len()) - view_h).max(0.0);
    st.scroll_y = st.scroll_y.clamp(0.0, max_scroll);

    let pw = (PANEL_W * st.scale).round() as i32;
    let ph = (panel_h * st.scale).round() as i32;
    let margin = (16.0 * st.scale).round() as i32;
    let (x, y) = match st.pos {
        Some((px, py)) => (
            px.clamp(wa.left + 4, (wa.right - pw - 4).max(wa.left + 4)),
            py.clamp(wa.top + 4, (wa.bottom - ph - 4).max(wa.top + 4)),
        ),
        None => (
            (wa.right - pw - margin).max(wa.left + 4),
            wa.top + ((wa.height() - ph) / 2).max(margin),
        ),
    };
    st.pos = Some((x, y));
    st.win_size = (pw, ph);

    SetWindowPos(st.hwnd, HWND_TOPMOST, x, y, pw, ph, SWP_SHOWWINDOW | SWP_NOACTIVATE);
    ShowWindow(st.hwnd, SW_SHOWNOACTIVATE);
    let dpi = GetDpiForWindow(st.hwnd);
    if dpi > 0 {
        let new_scale = (dpi as f32 / 96.0).clamp(1.0, 2.5);
        if (new_scale - st.scale).abs() > 0.01 {
            st.scale = new_scale;
            let pw2 = (PANEL_W * st.scale).round() as i32;
            let ph2 = (panel_h * st.scale).round() as i32;
            let x2 = (wa.right - pw2 - margin).max(wa.left + 4);
            let y2 = y.clamp(wa.top + 4, (wa.bottom - ph2 - 4).max(wa.top + 4));
            st.pos = Some((x2, y2));
            st.win_size = (pw2, ph2);
            SetWindowPos(st.hwnd, HWND_TOPMOST, x2, y2, pw2, ph2, SWP_NOACTIVATE);
        }
    }
    Some(st.hwnd)
}

#[derive(Clone, Copy)]
struct FooterRects {
    top: f32,
    mode_track: (f32, f32, f32, f32),
    mode_album: (f32, f32, f32, f32),
    mode_picture: (f32, f32, f32, f32),
    layout_track: Option<(f32, f32, f32, f32)>,
    layout_auto: (f32, f32, f32, f32),
    layout_vertical: (f32, f32, f32, f32),
    layout_horizontal: (f32, f32, f32, f32),
    copy_all: (f32, f32, f32, f32),
    new_shot: (f32, f32, f32, f32),
    save_all: (f32, f32, f32, f32),
    close: (f32, f32, f32, f32),
}

fn footer_rects(panel_h: f32, mode: SetCopyMode) -> FooterRects {
    let fh = footer_h(mode);
    let top = panel_h - fh;
    let track = (PAD, top + 12.0, CARD_W, 30.0);
    let half = (track.2 - 6.0) * 0.5;
    let mode_picture = (track.0 + 3.0, track.1 + 3.0, half, track.3 - 6.0);
    let mode_album = (mode_picture.0 + half, track.1 + 3.0, half, track.3 - 6.0);

    let (layout_track, layout_auto, layout_vertical, layout_horizontal, copy_y) =
        if mode == SetCopyMode::OnePicture {
            let lt = (PAD, top + 70.0, CARD_W, 28.0);
            let seg_w = (lt.2 - 6.0) / 3.0;
            let la = (lt.0 + 3.0, lt.1 + 3.0, seg_w, lt.3 - 6.0);
            let lv = (la.0 + seg_w, lt.1 + 3.0, seg_w, lt.3 - 6.0);
            let lh = (lv.0 + seg_w, lt.1 + 3.0, seg_w, lt.3 - 6.0);
            (Some(lt), la, lv, lh, top + 110.0)
        } else {
            let z = (0.0, 0.0, 0.0, 0.0);
            (None, z, z, z, top + 74.0)
        };

    let copy_all = (PAD, copy_y, CARD_W, 34.0);
    let row_y = copy_all.1 + copy_all.3 + 8.0;
    let gap = 6.0;
    let bw = (CARD_W - gap * 2.0) / 3.0;
    let new_shot = (PAD, row_y, bw, 32.0);
    let save_all = (new_shot.0 + bw + gap, row_y, bw, 32.0);
    let close = (save_all.0 + bw + gap, row_y, bw, 32.0);
    FooterRects {
        top,
        mode_track: track,
        mode_album,
        mode_picture,
        layout_track,
        layout_auto,
        layout_vertical,
        layout_horizontal,
        copy_all,
        new_shot,
        save_all,
        close,
    }
}

fn in_rect(x: f32, y: f32, r: (f32, f32, f32, f32)) -> bool {
    x >= r.0 && x <= r.0 + r.2 && y >= r.1 && y <= r.1 + r.3
}

fn hit_test(
    snapshots: &[Snapshot],
    mode: SetCopyMode,
    panel_h: f32,
    scroll_y: f32,
    x: f32,
    y: f32,
) -> Option<StripHit> {
    if (0.0..=HEAD_H).contains(&y) && (0.0..=PANEL_W).contains(&x) {
        if in_rect(x, y, hide_button_rect()) {
            return Some(StripHit::HidePanel);
        }
        return Some(StripHit::Header);
    }
    let fr = footer_rects(panel_h, mode);
    if in_rect(x, y, fr.mode_album) {
        return Some(StripHit::ModeAlbum);
    }
    if in_rect(x, y, fr.mode_picture) {
        return Some(StripHit::ModePicture);
    }
    if fr.layout_track.is_some() {
        if in_rect(x, y, fr.layout_auto) {
            return Some(StripHit::LayoutAuto);
        }
        if in_rect(x, y, fr.layout_vertical) {
            return Some(StripHit::LayoutVertical);
        }
        if in_rect(x, y, fr.layout_horizontal) {
            return Some(StripHit::LayoutHorizontal);
        }
    }
    if in_rect(x, y, fr.copy_all) {
        return Some(StripHit::CopyAll);
    }
    if in_rect(x, y, fr.new_shot) {
        return Some(StripHit::NewShot);
    }
    if in_rect(x, y, fr.save_all) {
        return Some(StripHit::SaveAll);
    }
    if in_rect(x, y, fr.close) {
        return Some(StripHit::Close);
    }

    let list_top = HEAD_H + PAD;
    let list_bottom = fr.top - PAD;
    if y >= list_top && y <= list_bottom {
        for (i, snap) in snapshots.iter().enumerate() {
            let cy = list_top + (i as f32) * (CARD_H + CARD_GAP) - scroll_y;
            let close_r = (PAD + CARD_W - 24.0, cy + 6.0, 18.0, 18.0);
            if in_rect(x, y, close_r) {
                return Some(StripHit::Remove(snap.letter));
            }
            if in_rect(x, y, (PAD, cy, CARD_W, CARD_H)) {
                return Some(StripHit::Preview(snap.letter));
            }
        }
        if snapshots.len() == 1 {
            let slot_y = list_top + (CARD_H + CARD_GAP) - scroll_y;
            if in_rect(x, y, (PAD, slot_y, CARD_W, CARD_H)) {
                return Some(StripHit::EmptySlotAdd);
            }
        }
    }
    None
}

unsafe fn draw_text(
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
    let w: Vec<u16> = text.encode_utf16().collect();
    let mut br: *mut GpBrush = ptr::null_mut();
    if GdipCreateSolidFill(color, &mut br) == 0 && !br.is_null() {
        GdipDrawString(g, w.as_ptr(), w.len() as i32, font, &rc, fmt, br);
        GdipDeleteBrush(br);
    }
}

unsafe fn fill_rect(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, color: u32) {
    let mut br: *mut GpBrush = ptr::null_mut();
    if GdipCreateSolidFill(color, &mut br) == 0 && !br.is_null() {
        GdipFillRectangle(g, br, x, y, w, h);
        GdipDeleteBrush(br);
    }
}

unsafe fn stroke_rect(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, color: u32, lw: f32) {
    let mut pen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(color, lw, UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipDrawRectangle(g, pen, x, y, w, h);
        GdipDeletePen(pen);
    }
}

struct StripPaintView<'a> {
    snapshots: &'a [Snapshot],
    copy_mode: SetCopyMode,
    sheet_layout: SheetLayout,
    panel_h: f32,
    scroll_y: f32,
    feedback: Feedback,
    hover: Option<StripHit>,
    scale: f32,
}

unsafe fn paint_strip_surface(g: *mut GpGraphics, view: StripPaintView<'_>) {
    let scale = view.scale;
    let sx = |v: f32| v * scale;
    let lw = (1.0 * scale).max(1.0);
    let fonts = StripFonts::create(scale);

    fill_rect(g, 0.0, 0.0, sx(PANEL_W), sx(view.panel_h), COL_BG);
    stroke_rect(g, lw * 0.5, lw * 0.5, sx(PANEL_W) - lw, sx(view.panel_h) - lw, COL_HAIRLINE, lw);

    let count = view.snapshots.len();
    let total_comments: usize = view.snapshots.iter().map(|s| s.comment_count).sum();
    let title = format!("Shot set · {}", count);
    let subtitle = if total_comments == 1 {
        "1 note · ready to share".to_string()
    } else if total_comments > 1 {
        format!("{} notes · ready to share", total_comments)
    } else if count == 1 {
        "Add more, then copy or save".to_string()
    } else {
        "Copy or save together".to_string()
    };
    draw_text(g, fonts.title, fonts.fmt_near, &title, RectF::new(sx(PAD), sx(9.0), sx(170.0), sx(20.0)), COL_INK_PRIMARY);
    draw_text(g, fonts.meta, fonts.fmt_near, &subtitle, RectF::new(sx(PAD), sx(28.0), sx(170.0), sx(16.0)), COL_INK_MUTED);
    for row in 0..3 {
        for col in 0..2 {
            fill_round(
                g,
                sx(PANEL_W - PAD - 38.0 + col as f32 * 5.0),
                sx(20.0 + row as f32 * 5.0),
                sx(2.5),
                sx(2.5),
                sx(1.25),
                COL_HAIRLINE_KEYCAP,
            );
        }
    }
    let hr = hide_button_rect();
    let hide_hov = view.hover == Some(StripHit::HidePanel);
    if hide_hov {
        fill_round(g, sx(hr.0), sx(hr.1), sx(hr.2), sx(hr.3), sx(5.0), COL_SURFACE_HOVER);
    }
    let mut hpen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(
        if hide_hov { COL_INK_PRIMARY } else { COL_INK_MUTED },
        (1.4 * scale).max(1.2),
        UnitPixel,
        &mut hpen,
    ) == 0
        && !hpen.is_null()
    {
        GdipSetPenStartCap(hpen, LineCapRound);
        GdipSetPenEndCap(hpen, LineCapRound);
        let mx = sx(hr.0 + hr.2 * 0.5);
        let my = sx(hr.1 + hr.3 * 0.5);
        let d = sx(4.0);
        GdipDrawLine(g, hpen, mx - d, my - d, mx + d, my + d);
        GdipDrawLine(g, hpen, mx + d, my - d, mx - d, my + d);
        GdipDeletePen(hpen);
    }
    fill_rect(g, sx(0.0), sx(HEAD_H - 1.0), sx(PANEL_W), lw, COL_HAIRLINE);

    let list_top = HEAD_H + PAD;
    let list_h = list_view_height(view.panel_h, view.copy_mode);
    let mut clip_state = 0u32;
    let _ = GdipSaveGraphics(g, &mut clip_state);
    let _ = GdipSetClipRectI(
        g,
        0,
        sx(list_top).floor() as i32,
        sx(PANEL_W).ceil() as i32,
        sx(list_h).ceil() as i32,
        CombineModeIntersect,
    );

    for (i, snap) in view.snapshots.iter().enumerate() {
        let cy = list_top + (i as f32) * (CARD_H + CARD_GAP) - view.scroll_y;
        if cy + CARD_H < list_top || cy > list_top + list_h {
            continue;
        }
        let cx = sx(PAD);
        let cy_s = sx(cy);
        let cw = sx(CARD_W);
        let ch = sx(CARD_H);
        fill_round(g, cx, cy_s, cw, ch, sx(8.0), COL_SURFACE_1);

        if !snap.thumb_bgra.is_empty() && snap.thumb_w > 0 && snap.thumb_h > 0 {
            let pad_i = sx(4.0);
            let avail_w = cw - pad_i * 2.0;
            let avail_h = ch - pad_i * 2.0;
            let fit = (avail_w / snap.thumb_w as f32)
                .min(avail_h / snap.thumb_h as f32)
                .min(1.0);
            let dw = (snap.thumb_w as f32 * fit).round() as i32;
            let dh = (snap.thumb_h as f32 * fit).round() as i32;
            let dx = (cx + (cw - dw as f32) * 0.5).round() as i32;
            let dy = (cy_s + (ch - dh as f32) * 0.5).round() as i32;
            let mut tbmp: *mut GpBitmap = ptr::null_mut();
            if GdipCreateBitmapFromScan0(
                snap.thumb_w,
                snap.thumb_h,
                snap.thumb_w * 4,
                PixelFormat32bppARGB,
                snap.thumb_bgra.as_ptr() as *mut u8,
                &mut tbmp,
            ) == 0
                && !tbmp.is_null()
            {
                let _ = GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
                let _ = GdipDrawImageRectRectI(
                    g,
                    tbmp,
                    dx,
                    dy,
                    dw,
                    dh,
                    0,
                    0,
                    snap.thumb_w,
                    snap.thumb_h,
                    UnitPixel,
                    ptr::null(),
                    ptr::null(),
                    ptr::null_mut(),
                );
                GdipDisposeImage(tbmp);
            }
        }
        let prev_hov = view.hover == Some(StripHit::Preview(snap.letter));
        stroke_round(
            g,
            RectF::new(cx, cy_s, cw, ch),
            sx(8.0),
            if prev_hov { COL_ACCENT } else { COL_HAIRLINE },
            if prev_hov { (1.5 * scale).max(1.5) } else { lw },
        );

        let bx = cx + sx(6.0);
        let by = cy_s + sx(6.0);
        let bs = sx(20.0);
        fill_round(g, bx, by, bs, bs, sx(6.0), COL_ACCENT);
        draw_text(
            g,
            fonts.badge,
            fonts.fmt_center,
            &snap.letter.to_string(),
            RectF::new(bx, by + sx(0.5), bs, bs),
            COL_INK_PRIMARY,
        );

        if snap.comment_count > 0 {
            let lbl = if snap.comment_count == 1 {
                "1 note".to_string()
            } else {
                format!("{} notes", snap.comment_count)
            };
            let nw = sx(44.0);
            let nh = sx(18.0);
            fill_round(g, bx, cy_s + ch - nh - sx(6.0), nw, nh, sx(5.0), 0xE6_0B0B0F);
            stroke_round(g, RectF::new(bx, cy_s + ch - nh - sx(6.0), nw, nh), sx(5.0), COL_HAIRLINE, lw);
            draw_text(g, fonts.meta, fonts.fmt_center, &lbl, RectF::new(bx, cy_s + ch - nh - sx(6.0), nw, nh), COL_INK_PRIMARY);
        }

        let rm_x = sx(PAD + CARD_W - 24.0);
        let rm_y = sx(cy + 6.0);
        let rm_s = sx(18.0);
        let rm_hov = view.hover == Some(StripHit::Remove(snap.letter));
        fill_round(g, rm_x, rm_y, rm_s, rm_s, sx(5.0), if rm_hov { COL_DANGER_BG } else { 0xDD_16161B });
        stroke_round(
            g,
            RectF::new(rm_x, rm_y, rm_s, rm_s),
            sx(5.0),
            if rm_hov { COL_DANGER_BORDER } else { COL_HAIRLINE },
            lw,
        );
        let mut xpen: *mut GpPen = ptr::null_mut();
        if GdipCreatePen1(
            if rm_hov { COL_DANGER_TEXT } else { COL_INK_SECONDARY },
            (1.4 * scale).max(1.3),
            UnitPixel,
            &mut xpen,
        ) == 0
            && !xpen.is_null()
        {
            GdipSetPenStartCap(xpen, LineCapRound);
            GdipSetPenEndCap(xpen, LineCapRound);
            let m = rm_x + rm_s * 0.5;
            let my = rm_y + rm_s * 0.5;
            let d = sx(3.2);
            GdipDrawLine(g, xpen, m - d, my - d, m + d, my + d);
            GdipDrawLine(g, xpen, m + d, my - d, m - d, my + d);
            GdipDeletePen(xpen);
        }
    }
    if view.snapshots.len() == 1 {
        let sy = list_top + (CARD_H + CARD_GAP) - view.scroll_y;
        let sx_c = sx(PAD);
        let sy_c = sx(sy);
        let sw_c = sx(CARD_W);
        let sh_c = sx(CARD_H);
        let hov = view.hover == Some(StripHit::EmptySlotAdd);
        fill_round(g, sx_c, sy_c, sw_c, sh_c, sx(8.0), if hov { COL_SURFACE_2 } else { COL_WELL_DEEP });
        let mut dpen: *mut GpPen = ptr::null_mut();
        if GdipCreatePen1(
            if hov { COL_ACCENT } else { COL_HAIRLINE_KEYCAP },
            (1.2 * scale).max(1.0),
            UnitPixel,
            &mut dpen,
        ) == 0
            && !dpen.is_null()
        {
            GdipSetPenDashStyle(dpen, DASH_STYLE_DASH);
            let path = {
                let mut p: *mut GpPath = ptr::null_mut();
                if GdipCreatePath(0, &mut p) == 0 { p } else { ptr::null_mut() }
            };
            if !path.is_null() {
                let rad = sx(8.0);
                let d = rad * 2.0;
                GdipAddPathArc(path, sx_c + 1.0, sy_c + 1.0, d, d, 180.0, 90.0);
                GdipAddPathArc(path, sx_c + sw_c - 1.0 - d, sy_c + 1.0, d, d, 270.0, 90.0);
                GdipAddPathArc(path, sx_c + sw_c - 1.0 - d, sy_c + sh_c - 1.0 - d, d, d, 0.0, 90.0);
                GdipAddPathArc(path, sx_c + 1.0, sy_c + sh_c - 1.0 - d, d, d, 90.0, 90.0);
                GdipClosePathFigure(path);
                GdipDrawPath(g, dpen, path);
                GdipDeletePath(path);
            }
            GdipDeletePen(dpen);
        }
        draw_text(
            g,
            fonts.body_bold,
            fonts.fmt_center,
            "+ Add shot B",
            RectF::new(sx_c, sy_c + sx(28.0), sw_c, sx(22.0)),
            if hov { COL_INK_PRIMARY } else { COL_INK_SECONDARY },
        );
        draw_text(
            g,
            fonts.meta,
            fonts.fmt_center,
            "Combine multiple captures",
            RectF::new(sx_c, sy_c + sx(50.0), sw_c, sx(18.0)),
            COL_INK_MUTED,
        );
    }
    let _ = GdipRestoreGraphics(g, clip_state);

    let fr = footer_rects(view.panel_h, view.copy_mode);
    fill_rect(g, 0.0, sx(fr.top), sx(PANEL_W), lw, COL_HAIRLINE);

    let tr = RectF::new(sx(fr.mode_track.0), sx(fr.mode_track.1), sx(fr.mode_track.2), sx(fr.mode_track.3));
    fill_round(g, tr.x, tr.y, tr.width, tr.height, sx(7.0), COL_WELL_DEEP);
    stroke_round(g, tr, sx(7.0), COL_HAIRLINE, lw);

    for (rect, label, active, hid) in [
        (fr.mode_picture, "One image", view.copy_mode == SetCopyMode::OnePicture, StripHit::ModePicture),
        (fr.mode_album, "Files", view.copy_mode == SetCopyMode::Album, StripHit::ModeAlbum),
    ] {
        let rc = RectF::new(sx(rect.0), sx(rect.1), sx(rect.2), sx(rect.3));
        if active {
            fill_round(g, rc.x, rc.y, rc.width, rc.height, sx(5.0), COL_SURFACE_KEYCAP);
            stroke_round(g, rc, sx(5.0), COL_HAIRLINE_KEYCAP, lw);
        } else if view.hover == Some(hid) {
            fill_round(g, rc.x, rc.y, rc.width, rc.height, sx(5.0), 0xFF_22222C);
        }
        draw_text(
            g,
            if active { fonts.body_bold } else { fonts.body },
            fonts.fmt_center,
            label,
            rc,
            if active { COL_INK_PRIMARY } else { COL_INK_SECONDARY },
        );
    }

    let has_tall = view.snapshots.iter().any(|s| is_tall_shot(s.width, s.height));
    let mode_hint = match (view.copy_mode, has_tall) {
        (SetCopyMode::OnePicture, true) => "Chats may shrink tall images",
        (SetCopyMode::OnePicture, false) => "Joins shots into 1 PNG (Ctrl+V)",
        (SetCopyMode::Album, true) => "Lossless PNG file (keeps HD width)",
        (SetCopyMode::Album, false) => "Separate files (Telegram, Discord)",
    };
    draw_text(
        g,
        fonts.meta,
        fonts.fmt_center,
        mode_hint,
        RectF::new(sx(PAD), sx(fr.mode_track.1 + fr.mode_track.3 + 4.0), sx(CARD_W), sx(16.0)),
        COL_INK_MUTED,
    );

    if let Some(lt) = fr.layout_track {
        let ltr = RectF::new(sx(lt.0), sx(lt.1), sx(lt.2), sx(lt.3));
        fill_round(g, ltr.x, ltr.y, ltr.width, ltr.height, sx(7.0), COL_WELL_DEEP);
        stroke_round(g, ltr, sx(7.0), COL_HAIRLINE, lw);
        for (rect, label, active, hid) in [
            (fr.layout_auto, "Auto", view.sheet_layout == SheetLayout::Auto, StripHit::LayoutAuto),
            (fr.layout_vertical, "Vertical", view.sheet_layout == SheetLayout::Vertical, StripHit::LayoutVertical),
            (fr.layout_horizontal, "Horizontal", view.sheet_layout == SheetLayout::Horizontal, StripHit::LayoutHorizontal),
        ] {
            let rc = RectF::new(sx(rect.0), sx(rect.1), sx(rect.2), sx(rect.3));
            if active {
                fill_round(g, rc.x, rc.y, rc.width, rc.height, sx(5.0), COL_SURFACE_KEYCAP);
                stroke_round(g, rc, sx(5.0), COL_HAIRLINE_KEYCAP, lw);
            } else if view.hover == Some(hid) {
                fill_round(g, rc.x, rc.y, rc.width, rc.height, sx(5.0), 0xFF_22222C);
            }
            draw_text(
                g,
                if active { fonts.badge } else { fonts.meta },
                fonts.fmt_center,
                label,
                rc,
                if active { COL_INK_PRIMARY } else { COL_INK_SECONDARY },
            );
        }
    }

    let cr = RectF::new(sx(fr.copy_all.0), sx(fr.copy_all.1), sx(fr.copy_all.2), sx(fr.copy_all.3));
    let (copy_label, c_bg, c_fg, c_border) = match view.feedback {
        Feedback::CopiedImage => ("Copied image!", COL_OK_BG, COL_OK_TEXT, Some(COL_OK_BORDER)),
        Feedback::CopiedFiles => ("Copied files!", COL_OK_BG, COL_OK_TEXT, Some(COL_OK_BORDER)),
        Feedback::None => {
            let lbl = if view.copy_mode == SetCopyMode::OnePicture { "Copy image" } else { "Copy files" };
            let bg = if view.hover == Some(StripHit::CopyAll) { COL_PRIMARY_BTN_HOVER } else { COL_PRIMARY_BTN };
            (lbl, bg, COL_PRIMARY_BTN_INK, None)
        }
    };
    fill_round(g, cr.x, cr.y, cr.width, cr.height, sx(7.0), c_bg);
    if let Some(bd) = c_border {
        stroke_round(g, cr, sx(7.0), bd, lw);
    }
    draw_text(g, fonts.body_bold, fonts.fmt_center, copy_label, cr, c_fg);

    for (rect, label, hid, danger) in [
        (fr.new_shot, "+ Add", StripHit::NewShot, false),
        (fr.save_all, "Save", StripHit::SaveAll, false),
        (fr.close, "Close", StripHit::Close, true),
    ] {
        let rc = RectF::new(sx(rect.0), sx(rect.1), sx(rect.2), sx(rect.3));
        let hov = view.hover == Some(hid);
        let bg = if hov && danger {
            COL_DANGER_BG
        } else if hov {
            COL_SURFACE_HOVER
        } else {
            COL_SURFACE_2
        };
        let bd = if hov && danger { COL_DANGER_BORDER } else { COL_HAIRLINE };
        let fg = if hov && danger { COL_DANGER_TEXT } else { COL_INK_SECONDARY };
        fill_round(g, rc.x, rc.y, rc.width, rc.height, sx(6.0), bg);
        stroke_round(g, rc, sx(6.0), bd, lw);
        draw_text(g, fonts.body, fonts.fmt_center, label, rc, fg);
    }

    fonts.dispose();
}

unsafe fn draw_strip_window(st: &StripState, hdc: HDC) {
    let (pw, ph) = st.win_size;
    if pw <= 0 || ph <= 0 {
        return;
    }
    let mem_dc = CreateCompatibleDC(hdc);
    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = pw;
    bmi.bmiHeader.biHeight = -ph;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut c_void = ptr::null_mut();
    let bmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
    if bmp == 0 {
        DeleteDC(mem_dc);
        return;
    }
    let old = SelectObject(mem_dc, bmp);
    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipCreateFromHDC(mem_dc, &mut g) == 0 && !g.is_null() {
        GdipSetSmoothingMode(g, SmoothingModeHighQuality);
        GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);
        GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
        let panel_h = ph as f32 / st.scale;
        paint_strip_surface(
            g,
            StripPaintView {
                snapshots: &st.session.snapshots,
                copy_mode: st.session.copy_mode,
                sheet_layout: st.session.sheet_layout,
                panel_h,
                scroll_y: st.scroll_y,
                feedback: st.feedback,
                hover: st.hover,
                scale: st.scale,
            },
        );
        GdipDeleteGraphics(g);
    }
    BitBlt(hdc, 0, 0, pw, ph, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old);
    DeleteObject(bmp);
    DeleteDC(mem_dc);
}

enum StripAction {
    None,
    Hide,
    CopyAll,
    SaveAll,
    NewShot,
    Preview {
        hinst: HINSTANCE,
        owner: HWND,
        letter: char,
        path: PathBuf,
        scale: f32,
    },
    Refresh,
    RefreshHwnd(Option<HWND>),
}

unsafe fn set_feedback(hwnd: HWND, fb: Feedback) {
    STRIP.with(|cell| {
        if let Ok(mut b) = cell.try_borrow_mut() {
            if let Some(st) = b.as_mut() {
                st.feedback = fb;
            }
        }
    });
    SetTimer(hwnd, TIMER_FEEDBACK, 1500, ptr::null());
    InvalidateRect(hwnd, ptr::null(), 0);
}

fn clear_strip_locked(st: &mut StripState) {
    if st.files_on_clipboard {
        let new_dir = st.session.detach_for_clipboard();
        if let Some(prev) = st.last_clipboard_dir.take() {
            if new_dir.as_ref() != Some(&prev) {
                remove_session_dir(&prev);
            }
        }
        st.last_clipboard_dir = new_dir;
        st.files_on_clipboard = false;
    } else {
        st.session.clear();
    }
    if st.auto_files_for_tall {
        st.session.copy_mode = SetCopyMode::OnePicture;
        st.auto_files_for_tall = false;
    }
    st.feedback = Feedback::None;
    st.hover = None;
}

unsafe fn clear_and_hide_strip() {
    let h = STRIP.with(|cell| {
        let Ok(mut b) = cell.try_borrow_mut() else { return None };
        let st = b.as_mut()?;
        clear_strip_locked(st);
        show_or_refresh_locked(st, None)
    });
    crate::preview::close_preview();
    refresh_hwnd_after_unlock(h);
}

unsafe fn perform_copy_all(hwnd: HWND) {
    let payload = STRIP.with(|cell| {
        let b = cell.try_borrow().ok()?;
        let st = b.as_ref()?;
        if st.session.is_empty() {
            return None;
        }
        Some((
            st.cbs.owner_hwnd,
            st.cbs.on_notify,
            (st.cbs.get_auto_close)(),
            st.session.copy_mode,
            st.session.sheet_layout,
            st.session.snapshots.clone(),
        ))
    });
    let Some((owner, notify, auto_close, mode, layout, snaps)) = payload else { return };
    let count = snaps.len();
    match mode {
        SetCopyMode::Album => {
            let paths: Vec<_> = snaps.into_iter().map(|s| s.path).collect();
            match copy_files_hdrop(owner, &paths) {
                Ok(_) => {
                    STRIP.with(|cell| {
                        if let Ok(mut b) = cell.try_borrow_mut() {
                            if let Some(st) = b.as_mut() {
                                if let Some(prev) = st.last_clipboard_dir.take() {
                                    if prev != st.session.dir {
                                        remove_session_dir(&prev);
                                    }
                                }
                                st.files_on_clipboard = true;
                            }
                        }
                    });
                    if auto_close {
                        KillTimer(hwnd, TIMER_FEEDBACK);
                        clear_and_hide_strip();
                    } else {
                        set_feedback(hwnd, Feedback::CopiedFiles);
                    }
                    let msg = if count == 1 {
                        "Copied 1 PNG file (full HD — Win+V ignores files)".to_string()
                    } else {
                        format!("Copied {} PNG files (chat/Explorer — Win+V ignores files)", count)
                    };
                    notify("Cishot".into(), msg, NIIF_INFO);
                }
                Err(e) => notify("Cishot copy failed".into(), e, NIIF_ERROR),
            }
        }
        SetCopyMode::OnePicture => {
            // Bypass sheet caps for single snapshots (preserves full 1:1 resolution of long screenshots).
            let image_res = if snaps.len() == 1 {
                load_png_bgra(&snaps[0].path)
            } else {
                compose_sheet_bgra(&snaps, "Screenshot", layout)
            };
            match image_res {
                Ok((bgra, w, h)) => match copy_bgra_reliable(owner, &bgra, w, h) {
                    Ok(rep) => {
                        STRIP.with(|cell| {
                            if let Ok(mut b) = cell.try_borrow_mut() {
                                if let Some(st) = b.as_mut() {
                                    if let Some(prev) = st.last_clipboard_dir.take() {
                                        remove_session_dir(&prev);
                                    }
                                    st.files_on_clipboard = false;
                                }
                            }
                        });
                        if auto_close {
                            KillTimer(hwnd, TIMER_FEEDBACK);
                            clear_and_hide_strip();
                        } else {
                            set_feedback(hwnd, Feedback::CopiedImage);
                        }
                        let mut msg = format!("Copied {} shots as 1 image ({}×{})", count, w, h);
                        if rep.exceeds_win_history_limit() {
                            msg.push_str(" · >4 MB, Win+V may skip");
                        }
                        notify("Cishot".into(), msg, NIIF_INFO);
                    }
                    Err(e) => notify("Cishot copy failed".into(), e, NIIF_ERROR),
                },
                Err(e) => notify("Cishot sheet error".into(), e, NIIF_ERROR),
            }
        }
    }
}

unsafe fn perform_save_all(hwnd: HWND) {
    let payload = STRIP.with(|cell| {
        let b = cell.try_borrow().ok()?;
        let st = b.as_ref()?;
        if st.session.is_empty() {
            return None;
        }
        let (dir, fmt) = (st.cbs.get_save_cfg)();
        let res = st.session.save_all(&dir, fmt);
        Some((st.cbs.on_notify, st.session.copy_mode, res))
    });
    let Some((notify, mode, res)) = payload else { return };
    match res {
        Ok(paths) => {
            KillTimer(hwnd, TIMER_FEEDBACK);
            clear_and_hide_strip();
            let msg = if mode == SetCopyMode::OnePicture {
                paths.first().map(|p| p.to_string_lossy().to_string()).unwrap_or_default()
            } else {
                format!("Saved {} screenshots", paths.len())
            };
            notify("Cishot saved".into(), msg, NIIF_INFO);
        }
        Err(e) => notify("Cishot save failed".into(), e, NIIF_ERROR),
    }
}

unsafe extern "system" fn strip_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_TIMER => {
            if wparam == TIMER_FEEDBACK {
                KillTimer(hwnd, TIMER_FEEDBACK);
                STRIP.with(|cell| {
                    if let Ok(mut b) = cell.try_borrow_mut() {
                        if let Some(st) = b.as_mut() {
                            st.feedback = Feedback::None;
                        }
                    }
                });
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_PAINT => {
            let mut ps = std::mem::zeroed::<PAINTSTRUCT>();
            let hdc = BeginPaint(hwnd, &mut ps);
            STRIP.with(|cell| {
                if let Ok(b) = cell.try_borrow() {
                    if let Some(st) = b.as_ref() {
                        draw_strip_window(st, hdc);
                    }
                }
            });
            EndPaint(hwnd, &ps);
            0
        }
        WM_SETCURSOR => {
            let cursor = STRIP.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|b| b.as_ref().and_then(|st| st.hover))
                    .map(|h| if h == StripHit::Header { IDC_SIZEALL } else { IDC_HAND })
                    .unwrap_or(IDC_ARROW)
            });
            SetCursor(LoadCursorW(0, cursor));
            1
        }
        WM_MOUSEMOVE => {
            let x = loword_i32(lparam) as f32;
            let y = hiword_i32(lparam) as f32;
            let moved = STRIP.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return false };
                let Some(st) = b.as_mut() else { return false };
                if st.dragging {
                    let mut pt = POINT::default();
                    GetCursorPos(&mut pt);
                    let nx = st.drag_win.0 + (pt.x - st.drag_cursor.x);
                    let ny = st.drag_win.1 + (pt.y - st.drag_cursor.y);
                    st.pos = Some((nx, ny));
                    SetWindowPos(st.hwnd, HWND_TOPMOST, nx, ny, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE);
                    return false;
                }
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
                let panel_h = st.win_size.1 as f32 / st.scale;
                let next = hit_test(
                    &st.session.snapshots,
                    st.session.copy_mode,
                    panel_h,
                    st.scroll_y,
                    x / st.scale,
                    y / st.scale,
                );
                if next != st.hover {
                    st.hover = next;
                    return true;
                }
                false
            });
            if moved {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_MOUSELEAVE => {
            let changed = STRIP.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return false };
                let Some(st) = b.as_mut() else { return false };
                st.tracking_leave = false;
                st.hover.take().is_some()
            });
            if changed {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) as i16) as f32;
            let changed = STRIP.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return false };
                let Some(st) = b.as_mut() else { return false };
                let panel_h = st.win_size.1 as f32 / st.scale;
                let view_h = list_view_height(panel_h, st.session.copy_mode);
                let max_scroll = (content_height(st.session.snapshots.len()) - view_h).max(0.0);
                let next = (st.scroll_y - delta * 0.35).clamp(0.0, max_scroll);
                if (next - st.scroll_y).abs() > 0.5 {
                    st.scroll_y = next;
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
            let x = loword_i32(lparam) as f32;
            let y = hiword_i32(lparam) as f32;
            let (action, layout_cb, close_preview) = STRIP.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return (StripAction::None, None, false) };
                let Some(st) = b.as_mut() else { return (StripAction::None, None, false) };
                let panel_h = st.win_size.1 as f32 / st.scale;
                let hit = hit_test(
                    &st.session.snapshots,
                    st.session.copy_mode,
                    panel_h,
                    st.scroll_y,
                    x / st.scale,
                    y / st.scale,
                );
                match hit {
                    Some(StripHit::Header) => {
                        let mut pt = POINT::default();
                        GetCursorPos(&mut pt);
                        st.dragging = true;
                        st.drag_cursor = pt;
                        st.drag_win = st.pos.unwrap_or((0, 0));
                        SetCapture(hwnd);
                        (StripAction::None, None, false)
                    }
                    Some(StripHit::HidePanel) => (StripAction::Hide, None, false),
                    Some(StripHit::Preview(letter)) => {
                        if let Some(snap) = st.session.snapshots.iter().find(|s| s.letter == letter) {
                            (
                                StripAction::Preview {
                                    hinst: st.hinst,
                                    owner: st.cbs.owner_hwnd,
                                    letter: snap.letter,
                                    path: snap.path.clone(),
                                    scale: st.scale,
                                },
                                None,
                                false,
                            )
                        } else {
                            (StripAction::None, None, false)
                        }
                    }
                    Some(StripHit::Remove(letter)) => {
                        st.session.remove(letter);
                        let (next_mode, next_auto) = sync_copy_mode_after_removal(
                            st.session.copy_mode,
                            st.auto_files_for_tall,
                            &st.session.snapshots,
                        );
                        st.session.copy_mode = next_mode;
                        st.auto_files_for_tall = next_auto;
                        st.feedback = Feedback::None;
                        st.hover = None;
                        (StripAction::RefreshHwnd(show_or_refresh_locked(st, None)), None, true)
                    }
                    Some(StripHit::EmptySlotAdd) | Some(StripHit::NewShot) => (StripAction::NewShot, None, false),
                    Some(StripHit::ModeAlbum) => {
                        st.session.copy_mode = SetCopyMode::Album;
                        st.auto_files_for_tall = false;
                        st.feedback = Feedback::None;
                        (StripAction::RefreshHwnd(show_or_refresh_locked(st, None)), None, false)
                    }
                    Some(StripHit::ModePicture) => {
                        st.session.copy_mode = SetCopyMode::OnePicture;
                        st.auto_files_for_tall = false;
                        st.feedback = Feedback::None;
                        (StripAction::RefreshHwnd(show_or_refresh_locked(st, None)), None, false)
                    }
                    Some(StripHit::LayoutAuto) => {
                        st.session.sheet_layout = SheetLayout::Auto;
                        st.feedback = Feedback::None;
                        (StripAction::Refresh, Some((st.cbs.on_layout_changed, SheetLayout::Auto)), false)
                    }
                    Some(StripHit::LayoutVertical) => {
                        st.session.sheet_layout = SheetLayout::Vertical;
                        st.feedback = Feedback::None;
                        (StripAction::Refresh, Some((st.cbs.on_layout_changed, SheetLayout::Vertical)), false)
                    }
                    Some(StripHit::LayoutHorizontal) => {
                        st.session.sheet_layout = SheetLayout::Horizontal;
                        st.feedback = Feedback::None;
                        (StripAction::Refresh, Some((st.cbs.on_layout_changed, SheetLayout::Horizontal)), false)
                    }
                    Some(StripHit::CopyAll) => (StripAction::CopyAll, None, false),
                    Some(StripHit::SaveAll) => (StripAction::SaveAll, None, false),
                    Some(StripHit::Close) => {
                        KillTimer(hwnd, TIMER_FEEDBACK);
                        clear_strip_locked(st);
                        (StripAction::RefreshHwnd(show_or_refresh_locked(st, None)), None, true)
                    }
                    None => (StripAction::None, None, false),
                }
            });
            if close_preview {
                crate::preview::close_preview();
            }
            if let Some((f, layout)) = layout_cb {
                f(layout);
            }
            match action {
                StripAction::Hide => { ShowWindow(hwnd, SW_HIDE); }
                StripAction::Refresh => { InvalidateRect(hwnd, ptr::null(), 0); }
                StripAction::RefreshHwnd(h) => refresh_hwnd_after_unlock(h),
                StripAction::CopyAll => perform_copy_all(hwnd),
                StripAction::SaveAll => perform_save_all(hwnd),
                StripAction::NewShot => {
                    let cb = STRIP.with(|cell| cell.try_borrow().ok().and_then(|b| b.as_ref().map(|s| s.cbs.on_new_capture)));
                    if let Some(f) = cb {
                        f();
                    }
                }
                StripAction::Preview { hinst, owner, letter, path, scale } => {
                    crate::preview::open_preview(hinst, owner, letter, path, scale);
                }
                StripAction::None => {}
            }
            0
        }
        WM_LBUTTONUP => {
            STRIP.with(|cell| {
                if let Ok(mut b) = cell.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        if st.dragging {
                            st.dragging = false;
                            ReleaseCapture();
                        }
                    }
                }
            });
            0
        }
        WM_CLOSE => {
            ShowWindow(hwnd, SW_HIDE);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub(crate) fn render_strip_preview(path: &str) -> Result<(), String> {
    let scale = 1.5f32;
    let mut sess = Session::new_temp();
    let make_card = |w: i32, h: i32, accent: [u8; 3]| -> Vec<u8> {
        let mut buf = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let off = ((y * w + x) * 4) as usize;
                let border = x < 4 || x >= w - 4 || y < 4 || y >= h - 4;
                let header = y < 38;
                let bar = (y > 68 && y < 86 && x > 28 && x < w - 90)
                    || (y > 106 && y < 120 && x > 28 && x < w - 140);
                let btn = y > h - 54 && y < h - 22 && x > 28 && x < 146;
                let (b, g, r) = if border {
                    (46, 38, 32)
                } else if btn {
                    (accent[2], accent[1], accent[0])
                } else if bar {
                    (92, 78, 66)
                } else if header {
                    (36, 30, 24)
                } else {
                    (28, 22, 18)
                };
                buf[off] = b;
                buf[off + 1] = g;
                buf[off + 2] = r;
                buf[off + 3] = 255;
            }
        }
        buf
    };
    let render_one = |snaps: &[Snapshot], mode: SetCopyMode, layout: SheetLayout, fb: Feedback, out_path: &str| -> Result<(), String> {
        let panel_h = panel_height_logical(snaps.len(), mode, MAX_PANEL_H);
        let pw = (PANEL_W * scale).round() as i32;
        let ph = (panel_h * scale).round() as i32;
        let mut bgra = vec![0u8; (pw * ph * 4) as usize];
        unsafe {
            let mut bmp: *mut GpBitmap = ptr::null_mut();
            if GdipCreateBitmapFromScan0(pw, ph, pw * 4, PixelFormat32bppARGB, bgra.as_mut_ptr(), &mut bmp) != 0
                || bmp.is_null()
            {
                return Err("Could not allocate strip preview canvas".into());
            }
            let mut g: *mut GpGraphics = ptr::null_mut();
            if GdipGetImageGraphicsContext(bmp, &mut g) == 0 && !g.is_null() {
                GdipSetSmoothingMode(g, SmoothingModeHighQuality);
                GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);
                GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
                paint_strip_surface(
                    g,
                    StripPaintView {
                        snapshots: snaps,
                        copy_mode: mode,
                        sheet_layout: layout,
                        panel_h,
                        scroll_y: 0.0,
                        feedback: fb,
                        hover: None,
                        scale,
                    },
                );
                GdipDeleteGraphics(g);
            }
            GdipDisposeImage(bmp);
        }
        crate::capture::save_bgra_to_file_with_quality(&bgra, pw, ph, out_path, 100)
    };

    // Mixed sizes to visually verify uniform obsidian card alignment across layouts.
    let a = make_card(560, 210, [59, 130, 246]);
    let b = make_card(460, 250, [239, 68, 68]);
    let c = make_card(360, 180, [34, 197, 94]);
    let d = make_card(480, 210, [168, 85, 247]);
    sess.add(&a, 560, 210, 1.0, 1)?;
    let one_shot_path = std::env::temp_dir().join("cishot_strip_1shot_preview.png");
    render_one(&sess.snapshots, SetCopyMode::OnePicture, SheetLayout::Auto, Feedback::None, &one_shot_path.to_string_lossy())?;

    sess.add(&b, 460, 250, 1.0, 0)?;
    render_one(&sess.snapshots, SetCopyMode::OnePicture, SheetLayout::Vertical, Feedback::CopiedImage, path)?;

    let files_path = std::env::temp_dir().join("cishot_strip_files_preview.png");
    render_one(&sess.snapshots, SetCopyMode::Album, SheetLayout::Vertical, Feedback::None, &files_path.to_string_lossy())?;

    sess.add(&c, 360, 180, 1.0, 0)?;
    let horiz_path = std::env::temp_dir().join("cishot_sheet_horizontal_preview.png");
    let (h_bgra, hw, hh) = compose_sheet_bgra(&sess.snapshots, "Screenshot", SheetLayout::Horizontal)?;
    crate::capture::save_bgra_to_file_with_quality(&h_bgra, hw, hh, &horiz_path.to_string_lossy(), 100)?;

    sess.add(&d, 480, 210, 1.0, 0)?;
    let sheet_path = std::env::temp_dir().join("cishot_sheet_preview.png");
    let (a_bgra, aw, ah) = compose_sheet_bgra(&sess.snapshots, "Screenshot", SheetLayout::Auto)?;
    crate::capture::save_bgra_to_file_with_quality(&a_bgra, aw, ah, &sheet_path.to_string_lossy(), 100)?;

    let vert_path = std::env::temp_dir().join("cishot_sheet_vertical_preview.png");
    let (v_bgra, vw, vh) = compose_sheet_bgra(&sess.snapshots, "Screenshot", SheetLayout::Vertical)?;
    crate::capture::save_bgra_to_file_with_quality(&v_bgra, vw, vh, &vert_path.to_string_lossy(), 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stub_snap(letter: char, width: i32, height: i32) -> Snapshot {
        Snapshot {
            letter,
            path: PathBuf::new(),
            width,
            height,
            scale: 1.0,
            comment_count: 0,
            thumb_bgra: Vec::new(),
            thumb_w: 0,
            thumb_h: 0,
        }
    }

    #[test]
    fn tall_shot_auto_switches_to_files_and_resets_when_removed() {
        assert!(!is_tall_shot(1920, 1080));
        assert!(!is_tall_shot(1080, 1920));
        assert!(is_tall_shot(1920, 4000));
        assert!(is_tall_shot(2560, 13400));

        // Normal shot leaves OnePicture untouched.
        assert_eq!(
            next_copy_mode_on_add(SetCopyMode::OnePicture, false, 1920, 1080),
            (SetCopyMode::OnePicture, false, false)
        );
        // Tall long screenshot auto-switches OnePicture -> Album (CF_HDROP).
        assert_eq!(
            next_copy_mode_on_add(SetCopyMode::OnePicture, false, 2560, 13400),
            (SetCopyMode::Album, true, true)
        );
        // Already in manual Album mode: keep auto flag false.
        assert_eq!(
            next_copy_mode_on_add(SetCopyMode::Album, false, 2560, 13400),
            (SetCopyMode::Album, false, false)
        );

        // Removing the tall shot reverts auto-switched Album back to OnePicture.
        assert_eq!(
            sync_copy_mode_after_removal(SetCopyMode::Album, true, &[stub_snap('A', 1920, 1080)]),
            (SetCopyMode::OnePicture, false)
        );
        // Keeping a tall shot stays in Album.
        assert_eq!(
            sync_copy_mode_after_removal(SetCopyMode::Album, true, &[stub_snap('A', 1920, 4200)]),
            (SetCopyMode::Album, true)
        );
        // Manual Album mode is never reverted on removal.
        assert_eq!(
            sync_copy_mode_after_removal(SetCopyMode::Album, false, &[stub_snap('A', 1920, 1080)]),
            (SetCopyMode::Album, false)
        );
    }
}
