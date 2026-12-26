use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr;

use crate::capture::{
    create_geist_font, create_typographic_format, fill_round, measure_line_width,
    save_bgra_to_file_with_quality, stroke_round,
};
use crate::session::load_png_bgra;
use crate::win32::*;

const PREVIEW_CLASS: &str = "Cishot.Preview";

const MIN_ZOOM: f32 = 0.05;
const MAX_ZOOM: f32 = 8.0;
const TALL_RATIO: f64 = 1.8;
const ZOOM_STEP: f32 = 1.25;
const WHEEL_ZOOM_BASE: f32 = 1.18;
const TOOLBAR_H: f32 = 44.0;
const CANVAS_PAD: f32 = 16.0;
const PAN_KEY_STEP: f32 = 80.0;
const WHEEL_PAN_FACTOR: f32 = 0.8;
const MIN_WIN_W: i32 = 720;
const MIN_WIN_H: i32 = 520;

// Obsidian Dark tokens matching DESIGN.md
const COL_BG: u32 = 0xFF_0B0B0F;
const COL_TOOLBAR_BG: u32 = 0xFF_14141A;
const COL_SURFACE_1: u32 = 0xFF_1E1E26;
const COL_SURFACE_2: u32 = 0xFF_272731;
const COL_SURFACE_KEYCAP: u32 = 0xFF_31313E;
const COL_SURFACE_HOVER: u32 = 0xFF_353544;
const COL_HAIRLINE: u32 = 0xFF_383847;
const COL_HAIRLINE_KEYCAP: u32 = 0xFF_5B5B6E;
const COL_INK_PRIMARY: u32 = 0xFF_F5F5F7;
const COL_INK_SECONDARY: u32 = 0xFF_B6B6C2;
const COL_INK_MUTED: u32 = 0xFF_9494A3;
const COL_ACCENT: u32 = 0xFF_3B82F6;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ToolbarHit {
    ZoomOut,
    ZoomIn,
    Fit,
    OneToOne,
}

#[derive(Clone, Copy)]
struct ToolbarRects {
    zoom_out: (f32, f32, f32, f32),
    readout: (f32, f32, f32, f32),
    zoom_in: (f32, f32, f32, f32),
    fit: (f32, f32, f32, f32),
    one_to_one: (f32, f32, f32, f32),
    hint_right: f32,
}

struct PreviewFonts {
    fam_reg: *mut GpFontFamily,
    fam_bold: *mut GpFontFamily,
    label_bold: *mut GpFont,
    control: *mut GpFont,
    control_bold: *mut GpFont,
    meta: *mut GpFont,
    badge: *mut GpFont,
    fmt_near: *mut GpStringFormat,
    fmt_center: *mut GpStringFormat,
}

impl PreviewFonts {
    unsafe fn create(scale: f32) -> Self {
        let (fam_bold, label_bold) = create_geist_font(12.5 * scale, true);
        let (fam_reg, control) = create_geist_font(12.0 * scale, false);
        let mut control_bold: *mut GpFont = ptr::null_mut();
        let mut badge: *mut GpFont = ptr::null_mut();
        if !fam_bold.is_null() {
            let _ = GdipCreateFont(fam_bold, 12.0 * scale, FontStyleBold, UnitPixel, &mut control_bold);
            let _ = GdipCreateFont(fam_bold, 11.5 * scale, FontStyleBold, UnitPixel, &mut badge);
        }
        let mut meta: *mut GpFont = ptr::null_mut();
        if !fam_reg.is_null() {
            let _ = GdipCreateFont(fam_reg, 11.5 * scale, FontStyleRegular, UnitPixel, &mut meta);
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
        Self {
            fam_reg,
            fam_bold,
            label_bold,
            control,
            control_bold,
            meta,
            badge,
            fmt_near,
            fmt_center,
        }
    }

    unsafe fn dispose(&mut self) {
        if !self.fmt_center.is_null() {
            GdipDeleteStringFormat(self.fmt_center);
            self.fmt_center = ptr::null_mut();
        }
        if !self.fmt_near.is_null() {
            GdipDeleteStringFormat(self.fmt_near);
            self.fmt_near = ptr::null_mut();
        }
        if !self.badge.is_null() {
            GdipDeleteFont(self.badge);
            self.badge = ptr::null_mut();
        }
        if !self.meta.is_null() {
            GdipDeleteFont(self.meta);
            self.meta = ptr::null_mut();
        }
        if !self.control_bold.is_null() {
            GdipDeleteFont(self.control_bold);
            self.control_bold = ptr::null_mut();
        }
        if !self.control.is_null() {
            GdipDeleteFont(self.control);
            self.control = ptr::null_mut();
        }
        if !self.label_bold.is_null() {
            GdipDeleteFont(self.label_bold);
            self.label_bold = ptr::null_mut();
        }
        if !self.fam_reg.is_null() {
            GdipDeleteFontFamily(self.fam_reg);
            self.fam_reg = ptr::null_mut();
        }
        if !self.fam_bold.is_null() {
            GdipDeleteFontFamily(self.fam_bold);
            self.fam_bold = ptr::null_mut();
        }
    }
}

struct PreviewState {
    hwnd: HWND,
    letter: char,
    // Heap-boxed slice keeps its address stable for `src_bmp` until `src_bmp` is disposed first.
    bgra: Box<[u8]>,
    src_bmp: *mut GpBitmap,
    img_w: i32,
    img_h: i32,
    scale: f32,
    client_w: i32,
    client_h: i32,
    zoom: f32,
    initial_zoom: f32,
    fit_active: bool,
    pan_x: f32,
    pan_y: f32,
    hover: Option<ToolbarHit>,
    tracking_leave: bool,
    dragging: bool,
    drag_start: (f32, f32),
    drag_start_pan: (f32, f32),
    fonts: PreviewFonts,
}

impl PreviewState {
    unsafe fn dispose_src_bmp(&mut self) {
        if !self.src_bmp.is_null() {
            GdipDisposeImage(self.src_bmp);
            self.src_bmp = ptr::null_mut();
        }
    }
}

impl Drop for PreviewState {
    fn drop(&mut self) {
        unsafe {
            // Dispose `src_bmp` strictly before `bgra` is dropped.
            self.dispose_src_bmp();
            self.fonts.dispose();
        }
    }
}

thread_local! {
    static PREVIEW: RefCell<Option<PreviewState>> = const { RefCell::new(None) };
}

pub fn clamp_zoom(z: f32) -> f32 {
    if !z.is_finite() {
        return 1.0;
    }
    z.clamp(MIN_ZOOM, MAX_ZOOM)
}

/// Computes the initial zoom and whether tall Fit-Width mode applies.
pub fn compute_initial_zoom(img_w: i32, img_h: i32, view_w: i32, view_h: i32) -> (f32, bool) {
    if img_w <= 0 || img_h <= 0 || view_w <= 0 || view_h <= 0 {
        return (1.0, false);
    }
    let is_tall = (img_h as f64) > (img_w as f64) * TALL_RATIO;
    if is_tall {
        let zoom = clamp_zoom((view_w as f32 / img_w as f32).min(1.0));
        (zoom, true)
    } else {
        let fit_w = view_w as f32 / img_w as f32;
        let fit_h = view_h as f32 / img_h as f32;
        (clamp_zoom(fit_w.min(fit_h).min(1.0)), false)
    }
}

/// Centers axes that fit inside the viewport and clamps overflowing axes to `[0.0, scaled - view]`.
pub fn clamp_pan(
    pan_x: f32,
    pan_y: f32,
    zoom: f32,
    img_w: f32,
    img_h: f32,
    view_w: f32,
    view_h: f32,
) -> (f32, f32) {
    let z = clamp_zoom(zoom);
    let clamp_axis = |pan: f32, scaled: f32, view: f32| -> f32 {
        if scaled <= view {
            (scaled - view) * 0.5
        } else {
            let max_pan = scaled - view;
            let p = if pan.is_finite() { pan } else { 0.0 };
            p.clamp(0.0, max_pan)
        }
    };
    (
        clamp_axis(pan_x, img_w.max(0.0) * z, view_w.max(0.0)),
        clamp_axis(pan_y, img_h.max(0.0) * z, view_h.max(0.0)),
    )
}

/// Returns a clamped `(pan_x, pan_y)` that keeps the image pixel under `(anchor_x, anchor_y)` stationary.
#[allow(clippy::too_many_arguments)]
pub fn zoom_at_point(
    old_zoom: f32,
    new_zoom: f32,
    pan_x: f32,
    pan_y: f32,
    anchor_x: f32,
    anchor_y: f32,
    img_w: f32,
    img_h: f32,
    view_w: f32,
    view_h: f32,
) -> (f32, f32) {
    let old_z = clamp_zoom(old_zoom);
    let new_z = clamp_zoom(new_zoom);
    let img_x = (pan_x + anchor_x) / old_z;
    let img_y = (pan_y + anchor_y) / old_z;
    let raw_px = img_x * new_z - anchor_x;
    let raw_py = img_y * new_z - anchor_y;
    clamp_pan(raw_px, raw_py, new_z, img_w, img_h, view_w, view_h)
}

fn toolbar_height_px(scale: f32) -> i32 {
    (TOOLBAR_H * scale).round() as i32
}

fn in_rect(x: f32, y: f32, r: (f32, f32, f32, f32)) -> bool {
    x >= r.0 && x <= r.0 + r.2 && y >= r.1 && y <= r.1 + r.3
}

fn toolbar_rects(client_w: i32, scale: f32) -> ToolbarRects {
    let s = |v: f32| v * scale;
    let h = s(26.0);
    let y = ((toolbar_height_px(scale) as f32) - h) * 0.5;
    let gap = s(4.0);
    let right = (client_w as f32) - s(12.0);

    let one_w = s(40.0);
    let one_to_one = (right - one_w, y, one_w, h);
    let fit_w = s(40.0);
    let fit = (one_to_one.0 - gap - fit_w, y, fit_w, h);
    let btn_w = s(28.0);
    let zoom_in = (fit.0 - gap - btn_w, y, btn_w, h);
    let read_w = s(54.0);
    let readout = (zoom_in.0 - gap - read_w, y, read_w, h);
    let zoom_out = (readout.0 - gap - btn_w, y, btn_w, h);

    ToolbarRects {
        zoom_out,
        readout,
        zoom_in,
        fit,
        one_to_one,
        hint_right: zoom_out.0 - s(14.0),
    }
}

fn hit_test_toolbar(client_w: i32, scale: f32, x: f32, y: f32) -> Option<ToolbarHit> {
    if y < 0.0 || y >= toolbar_height_px(scale) as f32 {
        return None;
    }
    let tr = toolbar_rects(client_w, scale);
    if in_rect(x, y, tr.zoom_out) {
        Some(ToolbarHit::ZoomOut)
    } else if in_rect(x, y, tr.zoom_in) {
        Some(ToolbarHit::ZoomIn)
    } else if in_rect(x, y, tr.fit) {
        Some(ToolbarHit::Fit)
    } else if in_rect(x, y, tr.one_to_one) {
        Some(ToolbarHit::OneToOne)
    } else {
        None
    }
}

fn is_sharp_zoom(zoom: f32) -> bool {
    (zoom - 1.0).abs() < 0.005 || (zoom >= 2.0 && (zoom - zoom.round()).abs() < 0.01)
}

unsafe fn create_src_bitmap(bgra: &[u8], img_w: i32, img_h: i32) -> *mut GpBitmap {
    if img_w <= 0 || img_h <= 0 || bgra.is_empty() {
        return ptr::null_mut();
    }
    let mut bmp: *mut GpBitmap = ptr::null_mut();
    if GdipCreateBitmapFromScan0(
        img_w,
        img_h,
        img_w * 4,
        PixelFormat32bppARGB,
        bgra.as_ptr() as *mut u8,
        &mut bmp,
    ) == 0
        && !bmp.is_null()
    {
        bmp
    } else {
        ptr::null_mut()
    }
}

fn canvas_size(st: &PreviewState) -> (i32, i32) {
    let tb_h = toolbar_height_px(st.scale);
    (st.client_w.max(1), (st.client_h - tb_h).max(1))
}

fn apply_initial_fit(st: &mut PreviewState, reset_tall_top: bool) {
    let (cw, ch) = canvas_size(st);
    let pad = (CANVAS_PAD * st.scale).round() as i32;
    let fit_w = (cw - pad * 2).max(1);
    let fit_h = (ch - pad * 2).max(1);
    let (zoom, tall) = compute_initial_zoom(st.img_w, st.img_h, fit_w, fit_h);
    st.zoom = zoom;
    st.initial_zoom = zoom;
    st.fit_active = true;
    let desired_y = if tall {
        if reset_tall_top { 0.0 } else { st.pan_y }
    } else {
        0.0
    };
    let (px, py) = clamp_pan(0.0, desired_y, zoom, st.img_w as f32, st.img_h as f32, cw as f32, ch as f32);
    st.pan_x = px;
    st.pan_y = py;
}

fn apply_zoom_at(st: &mut PreviewState, new_zoom: f32, anchor_x: f32, anchor_y: f32) {
    let (cw, ch) = canvas_size(st);
    let clamped = clamp_zoom(new_zoom);
    let (px, py) = zoom_at_point(
        st.zoom,
        clamped,
        st.pan_x,
        st.pan_y,
        anchor_x,
        anchor_y,
        st.img_w as f32,
        st.img_h as f32,
        cw as f32,
        ch as f32,
    );
    st.zoom = clamped;
    st.pan_x = px;
    st.pan_y = py;
    st.fit_active = false;
}

fn active_work_area(owner_hwnd: HWND) -> RECT {
    unsafe {
        let mut pt = POINT::default();
        if owner_hwnd != 0 && IsWindow(owner_hwnd) != 0 {
            let mut rc = RECT::default();
            if GetWindowRect(owner_hwnd, &mut rc) != 0 && rc.width() > 0 && rc.height() > 0 {
                pt = POINT {
                    x: rc.left + rc.width() / 2,
                    y: rc.top + rc.height() / 2,
                };
            } else {
                let _ = GetCursorPos(&mut pt);
            }
        } else {
            let _ = GetCursorPos(&mut pt);
        }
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
        RECT::new(
            0,
            0,
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    }
}

pub fn register_preview_class(hinst: HINSTANCE) {
    unsafe {
        let cname = wide(PREVIEW_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: preview_proc,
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

pub fn open_preview(
    hinst: HINSTANCE,
    owner_hwnd: HWND,
    letter: char,
    path: PathBuf,
    scale: f32,
) {
    let Ok((vec_bgra, img_w, img_h)) = load_png_bgra(&path) else {
        return;
    };
    let mut bgra_slot = Some(vec_bgra.into_boxed_slice());
    let title_str = format!("Cishot Preview — Shot {}", letter);
    let title_w = wide(&title_str);

    // Check whether an existing preview window can be reused before touching PREVIEW state.
    let existing_hwnd = PREVIEW.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.hwnd))
            .filter(|&h| h != 0 && unsafe { IsWindow(h) != 0 })
    });

    if let Some(hwnd) = existing_hwnd {
        let replaced = PREVIEW.with(|cell| {
            let Ok(mut b) = cell.try_borrow_mut() else { return false };
            let Some(st) = b.as_mut() else { return false };
            let Some(bgra) = bgra_slot.take() else { return false };
            unsafe {
                st.dispose_src_bmp();
                st.bgra = bgra;
                st.src_bmp = create_src_bitmap(&st.bgra, img_w, img_h);
                st.img_w = img_w;
                st.img_h = img_h;
                st.letter = letter;
                st.hover = None;
                st.dragging = false;
                let mut crc = RECT::default();
                if GetClientRect(hwnd, &mut crc) != 0 && crc.width() > 0 && crc.height() > 0 {
                    st.client_w = crc.width();
                    st.client_h = crc.height();
                }
                let dpi = GetDpiForWindow(hwnd);
                let new_scale = if dpi > 0 {
                    (dpi as f32 / 96.0).clamp(1.0, 2.5)
                } else {
                    scale.clamp(1.0, 2.5)
                };
                if (new_scale - st.scale).abs() > 0.01 {
                    st.scale = new_scale;
                    st.fonts.dispose();
                    st.fonts = PreviewFonts::create(new_scale);
                }
                apply_initial_fit(st, true);
            }
            true
        });
        if replaced {
            unsafe {
                SetWindowTextW(hwnd, title_w.as_ptr());
                ShowWindow(hwnd, SW_SHOW);
                SetForegroundWindow(hwnd);
                SetFocus(hwnd);
                InvalidateRect(hwnd, ptr::null(), 0);
                UpdateWindow(hwnd);
            }
            return;
        }
    }

    let wa = active_work_area(owner_hwnd);
    let win_w = ((wa.width() as f32 * 0.82).round() as i32)
        .max(MIN_WIN_W)
        .min(wa.width().max(1));
    let win_h = ((wa.height() as f32 * 0.82).round() as i32)
        .max(MIN_WIN_H)
        .min(wa.height().max(1));
    let win_x = wa.left + (wa.width() - win_w) / 2;
    let win_y = wa.top + (wa.height() - win_h) / 2;

    let cname = wide(PREVIEW_CLASS);
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            cname.as_ptr(),
            title_w.as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            win_x,
            win_y,
            win_w,
            win_h,
            0,
            0,
            hinst,
            ptr::null_mut(),
        )
    };
    if hwnd == 0 {
        return;
    }

    let (client_w, client_h, resolved_scale) = unsafe {
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&dark as *const i32) as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
        let mut crc = RECT::default();
        let (cw, ch) = if GetClientRect(hwnd, &mut crc) != 0 {
            (crc.width().max(1), crc.height().max(1))
        } else {
            (win_w, win_h)
        };
        let dpi = GetDpiForWindow(hwnd);
        let sc = if dpi > 0 {
            (dpi as f32 / 96.0).clamp(1.0, 2.5)
        } else {
            scale.clamp(1.0, 2.5)
        };
        (cw, ch, sc)
    };

    let Some(bgra) = bgra_slot else {
        return;
    };
    let src_bmp = unsafe { create_src_bitmap(&bgra, img_w, img_h) };
    let fonts = unsafe { PreviewFonts::create(resolved_scale) };
    let mut state = PreviewState {
        hwnd,
        letter,
        bgra,
        src_bmp,
        img_w,
        img_h,
        scale: resolved_scale,
        client_w,
        client_h,
        zoom: 1.0,
        initial_zoom: 1.0,
        fit_active: true,
        pan_x: 0.0,
        pan_y: 0.0,
        hover: None,
        tracking_leave: false,
        dragging: false,
        drag_start: (0.0, 0.0),
        drag_start_pan: (0.0, 0.0),
        fonts,
    };
    apply_initial_fit(&mut state, true);

    PREVIEW.with(|cell| {
        if let Ok(mut b) = cell.try_borrow_mut() {
            *b = Some(state);
        }
    });

    unsafe {
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        InvalidateRect(hwnd, ptr::null(), 0);
        UpdateWindow(hwnd);
    }
}

pub fn close_preview() {
    let hwnd = PREVIEW.with(|cell| {
        cell.try_borrow()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.hwnd))
            .unwrap_or(0)
    });
    if hwnd != 0 && unsafe { IsWindow(hwnd) != 0 } {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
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

struct PreviewPaintView<'a> {
    letter: char,
    src_bmp: *mut GpBitmap,
    img_w: i32,
    img_h: i32,
    client_w: i32,
    client_h: i32,
    scale: f32,
    zoom: f32,
    fit_active: bool,
    pan_x: f32,
    pan_y: f32,
    hover: Option<ToolbarHit>,
    fonts: &'a PreviewFonts,
}

unsafe fn paint_preview_surface(g: *mut GpGraphics, v: PreviewPaintView<'_>) {
    let s = |val: f32| val * v.scale;
    let lw = (1.0 * v.scale).max(1.0);
    let tb_h = toolbar_height_px(v.scale);
    let cw = v.client_w.max(1);
    let ch = (v.client_h - tb_h).max(1);
    let f = v.fonts;

    // 1. Canvas background
    fill_rect(g, 0.0, 0.0, v.client_w as f32, v.client_h as f32, COL_BG);

    // 2. Visible image sub-rect clipped strictly to canvas area
    let mut clip_state = 0u32;
    let _ = GdipSaveGraphics(g, &mut clip_state);
    let _ = GdipSetClipRectI(g, 0, tb_h, cw, ch, CombineModeIntersect);

    if !v.src_bmp.is_null() && v.img_w > 0 && v.img_h > 0 {
        let z = clamp_zoom(v.zoom);
        let src_x0 = ((v.pan_x / z).floor() as i32).clamp(0, v.img_w);
        let src_y0 = ((v.pan_y / z).floor() as i32).clamp(0, v.img_h);
        let src_x1 = (((v.pan_x + cw as f32) / z).ceil() as i32).clamp(0, v.img_w);
        let src_y1 = (((v.pan_y + ch as f32) / z).ceil() as i32).clamp(0, v.img_h);
        let src_w = src_x1 - src_x0;
        let src_h = src_y1 - src_y0;

        if src_w > 0 && src_h > 0 {
            let dst_x0 = (src_x0 as f32 * z - v.pan_x).round() as i32;
            let dst_y0 = tb_h + (src_y0 as f32 * z - v.pan_y).round() as i32;
            let dst_x1 = (src_x1 as f32 * z - v.pan_x).round() as i32;
            let dst_y1 = tb_h + (src_y1 as f32 * z - v.pan_y).round() as i32;
            let dst_w = (dst_x1 - dst_x0).max(1);
            let dst_h = (dst_y1 - dst_y0).max(1);

            let interp = if is_sharp_zoom(z) {
                InterpolationModeNearestNeighbor
            } else {
                InterpolationModeHighQualityBicubic
            };
            let _ = GdipSetInterpolationMode(g, interp);
            let _ = GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
            let _ = GdipDrawImageRectRectI(
                g,
                v.src_bmp,
                dst_x0,
                dst_y0,
                dst_w,
                dst_h,
                src_x0,
                src_y0,
                src_w,
                src_h,
                UnitPixel,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
            );
        }

        // Subtle frame around full scaled image bounds (clamped past clip rect to avoid huge GDI+ coords)
        let bx = (-v.pan_x).round() - 0.5;
        let by = tb_h as f32 + (-v.pan_y).round() - 0.5;
        let bx1 = bx + (v.img_w as f32 * z).round() + 1.0;
        let by1 = by + (v.img_h as f32 * z).round() + 1.0;
        let c_top = tb_h as f32;
        let fx0 = bx.max(-2.0);
        let fy0 = by.max(c_top - 2.0);
        let fx1 = bx1.min(cw as f32 + 2.0);
        let fy1 = by1.min(c_top + ch as f32 + 2.0);
        if fx1 > fx0 && fy1 > fy0 {
            let mut pen: *mut GpPen = ptr::null_mut();
            if GdipCreatePen1(COL_HAIRLINE, lw, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                GdipDrawRectangle(g, pen, fx0, fy0, fx1 - fx0, fy1 - fy0);
                GdipDeletePen(pen);
            }
        }
    } else {
        draw_text(
            g,
            f.control,
            f.fmt_center,
            "Could not prepare preview image",
            RectF::new(0.0, tb_h as f32, cw as f32, ch as f32),
            COL_INK_MUTED,
        );
    }
    let _ = GdipRestoreGraphics(g, clip_state);

    // 3. Top HUD toolbar
    let _ = GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);
    fill_rect(g, 0.0, 0.0, v.client_w as f32, tb_h as f32, COL_TOOLBAR_BG);
    fill_rect(g, 0.0, tb_h as f32 - lw, v.client_w as f32, lw, COL_HAIRLINE);

    let tr = toolbar_rects(v.client_w, v.scale);

    // Left: accent pill + Shot label + dimensions
    let badge_s = s(22.0);
    let badge_x = s(12.0);
    let badge_y = ((tb_h as f32) - badge_s) * 0.5;
    fill_round(g, badge_x, badge_y, badge_s, badge_s, s(6.0), COL_ACCENT);
    draw_text(
        g,
        f.badge,
        f.fmt_center,
        &v.letter.to_string(),
        RectF::new(badge_x, badge_y + s(0.5), badge_s, badge_s),
        COL_INK_PRIMARY,
    );

    let shot_label = format!("Shot {}", v.letter);
    let label_x = badge_x + badge_s + s(8.0);
    let label_w = if !f.label_bold.is_null() && !f.fmt_near.is_null() {
        measure_line_width(g, &shot_label, f.label_bold, f.fmt_near)
    } else {
        s(48.0)
    };
    draw_text(
        g,
        f.label_bold,
        f.fmt_near,
        &shot_label,
        RectF::new(label_x, 0.0, label_w + s(8.0), tb_h as f32),
        COL_INK_PRIMARY,
    );

    let dims_text = format!("{} × {} px", v.img_w, v.img_h);
    let dims_x = label_x + label_w + s(10.0);
    let dims_w = if !f.meta.is_null() && !f.fmt_near.is_null() {
        measure_line_width(g, &dims_text, f.meta, f.fmt_near)
    } else {
        s(90.0)
    };
    let mut left_end = label_x + label_w;
    if dims_x + dims_w + s(12.0) <= tr.zoom_out.0 {
        draw_text(
            g,
            f.meta,
            f.fmt_near,
            &dims_text,
            RectF::new(dims_x, 0.0, dims_w + s(8.0), tb_h as f32),
            COL_INK_MUTED,
        );
        left_end = dims_x + dims_w;
    }

    // Optional muted shortcut hint (hidden cleanly when window narrows)
    let hint = "Ctrl + Scroll / Ctrl ± · Esc";
    let hint_w = if !f.meta.is_null() && !f.fmt_near.is_null() {
        measure_line_width(g, hint, f.meta, f.fmt_near)
    } else {
        s(160.0)
    };
    if tr.hint_right - (left_end + s(18.0)) >= hint_w {
        draw_text(
            g,
            f.meta,
            f.fmt_near,
            hint,
            RectF::new(tr.hint_right - hint_w - s(2.0), 0.0, hint_w + s(4.0), tb_h as f32),
            COL_INK_MUTED,
        );
    }

    // Right: compact zoom controls
    let is_one_to_one = (v.zoom - 1.0).abs() < 0.005;
    let draw_btn = |r: (f32, f32, f32, f32), label: &str, active: bool, hit: ToolbarHit| {
        let rc = RectF::new(r.0, r.1, r.2, r.3);
        let hov = v.hover == Some(hit);
        let (bg, bd, fg) = if active {
            (COL_SURFACE_KEYCAP, COL_HAIRLINE_KEYCAP, COL_INK_PRIMARY)
        } else if hov {
            (COL_SURFACE_HOVER, COL_HAIRLINE_KEYCAP, COL_INK_PRIMARY)
        } else {
            (COL_SURFACE_2, COL_HAIRLINE, COL_INK_SECONDARY)
        };
        fill_round(g, rc.x, rc.y, rc.width, rc.height, s(6.0), bg);
        stroke_round(g, rc, s(6.0), bd, lw);
        draw_text(
            g,
            if active { f.control_bold } else { f.control },
            f.fmt_center,
            label,
            rc,
            fg,
        );
    };

    draw_btn(tr.zoom_out, "−", false, ToolbarHit::ZoomOut);

    let r_rc = RectF::new(tr.readout.0, tr.readout.1, tr.readout.2, tr.readout.3);
    fill_round(g, r_rc.x, r_rc.y, r_rc.width, r_rc.height, s(6.0), COL_SURFACE_1);
    stroke_round(g, r_rc, s(6.0), COL_HAIRLINE, lw);
    let pct = format!("{}%", (v.zoom * 100.0).round() as i32);
    draw_text(g, f.control_bold, f.fmt_center, &pct, r_rc, COL_INK_PRIMARY);

    draw_btn(tr.zoom_in, "+", false, ToolbarHit::ZoomIn);
    draw_btn(tr.fit, "Fit", v.fit_active, ToolbarHit::Fit);
    draw_btn(tr.one_to_one, "1:1", is_one_to_one, ToolbarHit::OneToOne);
}

unsafe fn draw_preview_window(st: &PreviewState, hdc: HDC) {
    let mut crc = RECT::default();
    let (pw, ph) = if GetClientRect(st.hwnd, &mut crc) != 0 {
        (crc.width(), crc.height())
    } else {
        (st.client_w, st.client_h)
    };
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
        GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
        paint_preview_surface(
            g,
            PreviewPaintView {
                letter: st.letter,
                src_bmp: st.src_bmp,
                img_w: st.img_w,
                img_h: st.img_h,
                client_w: pw,
                client_h: ph,
                scale: st.scale,
                zoom: st.zoom,
                fit_active: st.fit_active,
                pan_x: st.pan_x,
                pan_y: st.pan_y,
                hover: st.hover,
                fonts: &st.fonts,
            },
        );
        GdipDeleteGraphics(g);
    }
    BitBlt(hdc, 0, 0, pw, ph, mem_dc, 0, 0, SRCCOPY);
    SelectObject(mem_dc, old);
    DeleteObject(bmp);
    DeleteDC(mem_dc);
}

unsafe fn client_origin_in_screen(hwnd: HWND) -> POINT {
    let mut pt = POINT { x: 0, y: 0 };
    let _ = ClientToScreen(hwnd, &mut pt);
    pt
}

unsafe extern "system" fn preview_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_SIZE => {
            let nw = loword_i32(lparam);
            let nh = hiword_i32(lparam);
            if nw > 0 && nh > 0 {
                let changed = PREVIEW.with(|cell| {
                    let Ok(mut b) = cell.try_borrow_mut() else { return false };
                    let Some(st) = b.as_mut() else { return false };
                    st.client_w = nw;
                    st.client_h = nh;
                    let dpi = GetDpiForWindow(hwnd);
                    if dpi > 0 {
                        let new_scale = (dpi as f32 / 96.0).clamp(1.0, 2.5);
                        if (new_scale - st.scale).abs() > 0.01 {
                            st.scale = new_scale;
                            st.fonts.dispose();
                            st.fonts = PreviewFonts::create(new_scale);
                        }
                    }
                    if st.fit_active {
                        apply_initial_fit(st, false);
                    } else {
                        let (cw, ch) = canvas_size(st);
                        let (px, py) = clamp_pan(
                            st.pan_x,
                            st.pan_y,
                            st.zoom,
                            st.img_w as f32,
                            st.img_h as f32,
                            cw as f32,
                            ch as f32,
                        );
                        st.pan_x = px;
                        st.pan_y = py;
                    }
                    true
                });
                if changed {
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
            }
            0
        }
        WM_PAINT => {
            let mut ps = std::mem::zeroed::<PAINTSTRUCT>();
            let hdc = BeginPaint(hwnd, &mut ps);
            PREVIEW.with(|cell| {
                if let Ok(b) = cell.try_borrow() {
                    if let Some(st) = b.as_ref() {
                        draw_preview_window(st, hdc);
                    }
                }
            });
            EndPaint(hwnd, &ps);
            0
        }
        WM_SETCURSOR => {
            let hit_code = loword_i32(lparam);
            if hit_code == 1 {
                let cursor = PREVIEW.with(|cell| {
                    cell.try_borrow()
                        .ok()
                        .and_then(|b| {
                            let st = b.as_ref()?;
                            if st.dragging {
                                Some(IDC_SIZEALL)
                            } else if st.hover.is_some() {
                                Some(IDC_HAND)
                            } else {
                                None
                            }
                        })
                        .unwrap_or(IDC_ARROW)
                });
                SetCursor(LoadCursorW(0, cursor));
                return 1;
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_MOUSEMOVE => {
            let x = loword_i32(lparam) as f32;
            let y = hiword_i32(lparam) as f32;
            let changed = PREVIEW.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return false };
                let Some(st) = b.as_mut() else { return false };
                if st.dragging {
                    let (cw, ch) = canvas_size(st);
                    let raw_x = st.drag_start_pan.0 - (x - st.drag_start.0);
                    let raw_y = st.drag_start_pan.1 - (y - st.drag_start.1);
                    let (px, py) = clamp_pan(
                        raw_x,
                        raw_y,
                        st.zoom,
                        st.img_w as f32,
                        st.img_h as f32,
                        cw as f32,
                        ch as f32,
                    );
                    st.pan_x = px;
                    st.pan_y = py;
                    return true;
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
                let next = hit_test_toolbar(st.client_w, st.scale, x, y);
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
            let changed = PREVIEW.with(|cell| {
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
        WM_LBUTTONDOWN => {
            let x = loword_i32(lparam) as f32;
            let y = hiword_i32(lparam) as f32;
            SetFocus(hwnd);
            let changed = PREVIEW.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return false };
                let Some(st) = b.as_mut() else { return false };
                if let Some(hit) = hit_test_toolbar(st.client_w, st.scale, x, y) {
                    let (cw, ch) = canvas_size(st);
                    let ax = cw as f32 * 0.5;
                    let ay = ch as f32 * 0.5;
                    match hit {
                        ToolbarHit::ZoomIn => apply_zoom_at(st, st.zoom * ZOOM_STEP, ax, ay),
                        ToolbarHit::ZoomOut => apply_zoom_at(st, st.zoom / ZOOM_STEP, ax, ay),
                        ToolbarHit::Fit => apply_initial_fit(st, true),
                        ToolbarHit::OneToOne => apply_zoom_at(st, 1.0, ax, ay),
                    }
                    return true;
                }
                let tb_h = toolbar_height_px(st.scale) as f32;
                if y >= tb_h {
                    st.dragging = true;
                    st.drag_start = (x, y);
                    st.drag_start_pan = (st.pan_x, st.pan_y);
                    SetCapture(hwnd);
                    SetCursor(LoadCursorW(0, IDC_SIZEALL));
                }
                false
            });
            if changed {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONUP => {
            let stopped = PREVIEW.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return false };
                let Some(st) = b.as_mut() else { return false };
                if st.dragging {
                    st.dragging = false;
                    return true;
                }
                false
            });
            if stopped {
                ReleaseCapture();
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            let x = loword_i32(lparam) as f32;
            let y = hiword_i32(lparam) as f32;
            let changed = PREVIEW.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return false };
                let Some(st) = b.as_mut() else { return false };
                let tb_h = toolbar_height_px(st.scale) as f32;
                if y < tb_h {
                    return false;
                }
                let (_, ch) = canvas_size(st);
                let ay = (y - tb_h).clamp(0.0, ch as f32);
                if st.fit_active && (st.initial_zoom - 1.0).abs() >= 0.005 {
                    apply_zoom_at(st, 1.0, x, ay);
                } else {
                    apply_initial_fit(st, true);
                }
                true
            });
            if changed {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) as i16) as f32;
            let ctrl = (wparam & MK_CONTROL) != 0 || GetKeyState(VK_CONTROL) < 0;
            let shift = GetKeyState(VK_SHIFT) < 0;
            let origin = client_origin_in_screen(hwnd);
            let cx = loword_i32(lparam) - origin.x;
            let cy = hiword_i32(lparam) - origin.y;
            let changed = PREVIEW.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return false };
                let Some(st) = b.as_mut() else { return false };
                let tb_h = toolbar_height_px(st.scale);
                let (cw, ch) = canvas_size(st);
                if ctrl {
                    let factor = WHEEL_ZOOM_BASE.powf(delta / 120.0);
                    let (ax, ay) = if cy >= tb_h && cx >= 0 && cx <= cw {
                        (cx as f32, (cy - tb_h).clamp(0, ch) as f32)
                    } else {
                        (cw as f32 * 0.5, ch as f32 * 0.5)
                    };
                    apply_zoom_at(st, st.zoom * factor, ax, ay);
                    true
                } else if shift {
                    let (px, py) = clamp_pan(
                        st.pan_x - delta * WHEEL_PAN_FACTOR,
                        st.pan_y,
                        st.zoom,
                        st.img_w as f32,
                        st.img_h as f32,
                        cw as f32,
                        ch as f32,
                    );
                    let moved = (px - st.pan_x).abs() > 0.25 || (py - st.pan_y).abs() > 0.25;
                    st.pan_x = px;
                    st.pan_y = py;
                    moved
                } else {
                    let (px, py) = clamp_pan(
                        st.pan_x,
                        st.pan_y - delta * WHEEL_PAN_FACTOR,
                        st.zoom,
                        st.img_w as f32,
                        st.img_h as f32,
                        cw as f32,
                        ch as f32,
                    );
                    let moved = (px - st.pan_x).abs() > 0.25 || (py - st.pan_y).abs() > 0.25;
                    st.pan_x = px;
                    st.pan_y = py;
                    moved
                }
            });
            if changed {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_MOUSEHWHEEL => {
            let delta = ((wparam >> 16) as i16) as f32;
            let changed = PREVIEW.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return false };
                let Some(st) = b.as_mut() else { return false };
                let (cw, ch) = canvas_size(st);
                let (px, py) = clamp_pan(
                    st.pan_x + delta * WHEEL_PAN_FACTOR,
                    st.pan_y,
                    st.zoom,
                    st.img_w as f32,
                    st.img_h as f32,
                    cw as f32,
                    ch as f32,
                );
                let moved = (px - st.pan_x).abs() > 0.25;
                st.pan_x = px;
                st.pan_y = py;
                moved
            });
            if changed {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_KEYDOWN => {
            if wparam == VK_ESCAPE {
                DestroyWindow(hwnd);
                return 0;
            }
            let ctrl = GetKeyState(VK_CONTROL) < 0;
            let changed = PREVIEW.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return false };
                let Some(st) = b.as_mut() else { return false };
                let (cw, ch) = canvas_size(st);
                let ax = cw as f32 * 0.5;
                let ay = ch as f32 * 0.5;
                if ctrl {
                    match wparam {
                        VK_OEM_PLUS | VK_ADD => {
                            apply_zoom_at(st, st.zoom * ZOOM_STEP, ax, ay);
                            return true;
                        }
                        VK_OEM_MINUS | VK_SUBTRACT => {
                            apply_zoom_at(st, st.zoom / ZOOM_STEP, ax, ay);
                            return true;
                        }
                        VK_0 | VK_NUMPAD0 => {
                            apply_initial_fit(st, true);
                            return true;
                        }
                        _ => {}
                    }
                }
                let page_step = (ch as f32 * 0.85).max(PAN_KEY_STEP);
                let (dx, dy, override_pos) = match wparam {
                    VK_UP => (0.0, -PAN_KEY_STEP, None),
                    VK_DOWN => (0.0, PAN_KEY_STEP, None),
                    VK_LEFT => (-PAN_KEY_STEP, 0.0, None),
                    VK_RIGHT => (PAN_KEY_STEP, 0.0, None),
                    VK_PRIOR => (0.0, -page_step, None),
                    VK_NEXT => (0.0, page_step, None),
                    VK_HOME => {
                        let nx = if ctrl { 0.0 } else { st.pan_x };
                        (0.0, 0.0, Some((nx, 0.0)))
                    }
                    VK_END => (
                        0.0,
                        0.0,
                        Some((st.pan_x, st.img_h as f32 * st.zoom)),
                    ),
                    _ => return false,
                };
                let (raw_x, raw_y) = override_pos.unwrap_or((st.pan_x + dx, st.pan_y + dy));
                let (px, py) = clamp_pan(
                    raw_x,
                    raw_y,
                    st.zoom,
                    st.img_w as f32,
                    st.img_h as f32,
                    cw as f32,
                    ch as f32,
                );
                let moved = (px - st.pan_x).abs() > 0.25 || (py - st.pan_y).abs() > 0.25;
                st.pan_x = px;
                st.pan_y = py;
                moved
            });
            if changed {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            let taken = PREVIEW.with(|cell| cell.try_borrow_mut().ok().and_then(|mut b| b.take()));
            drop(taken);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub(crate) fn render_preview_mock(path: &str) -> Result<(), String> {
    let win_w = 1000i32;
    let win_h = 640i32;
    let scale = 1.0f32;
    let doc_w = 820i32;
    let doc_h = 2200i32;

    // Generate a crisp tall document image to showcase 100% Fit-Width rendering.
    let mut doc = vec![0xFFu8; (doc_w * doc_h * 4) as usize];
    for y in 0..doc_h {
        for x in 0..doc_w {
            let off = ((y * doc_w + x) * 4) as usize;
            let (r, g, b) = if y < 60 {
                (28, 28, 36)
            } else if y < 61 {
                (56, 56, 71)
            } else if (112..252).contains(&y) && (40..doc_w - 40).contains(&x) {
                (30, 34, 46)
            } else if ((284..444).contains(&y) || (476..640).contains(&y))
                && (40..doc_w - 40).contains(&x)
            {
                (24, 24, 32)
            } else {
                (18, 18, 24)
            };
            doc[off] = b;
            doc[off + 1] = g;
            doc[off + 2] = r;
            doc[off + 3] = 255;
        }
    }

    let mut out = vec![0xFFu8; (win_w * win_h * 4) as usize];
    unsafe {
        let mut doc_bmp: *mut GpBitmap = ptr::null_mut();
        if GdipCreateBitmapFromScan0(
            doc_w,
            doc_h,
            doc_w * 4,
            PixelFormat32bppARGB,
            doc.as_mut_ptr(),
            &mut doc_bmp,
        ) != 0
            || doc_bmp.is_null()
        {
            return Err("Could not allocate mock document bitmap".into());
        }
        let mut dg: *mut GpGraphics = ptr::null_mut();
        let mut df = PreviewFonts::create(1.0);
        if GdipGetImageGraphicsContext(doc_bmp, &mut dg) == 0 && !dg.is_null() {
            GdipSetSmoothingMode(dg, SmoothingModeHighQuality);
            GdipSetTextRenderingHint(dg, TextRenderingHintAntiAliasGridFit);
            fill_round(dg, 40.0, 18.0, 24.0, 24.0, 6.0, COL_ACCENT);
            draw_text(
                dg,
                df.label_bold,
                df.fmt_near,
                "Release Notes · v1.4",
                RectF::new(76.0, 0.0, 420.0, 60.0),
                COL_INK_PRIMARY,
            );
            draw_text(
                dg,
                df.label_bold,
                df.fmt_near,
                "Long Screenshot Preview",
                RectF::new(64.0, 134.0, 680.0, 32.0),
                COL_INK_PRIMARY,
            );
            draw_text(
                dg,
                df.control,
                df.fmt_near,
                "Tall captures open at Fit Width (100% when narrower than the viewport) so text stays sharp.",
                RectF::new(64.0, 174.0, 680.0, 24.0),
                COL_INK_SECONDARY,
            );
            draw_text(
                dg,
                df.meta,
                df.fmt_near,
                "Use Ctrl + Scroll to zoom at the cursor, drag to pan, double-click to toggle Fit / 1:1.",
                RectF::new(64.0, 206.0, 680.0, 22.0),
                COL_INK_MUTED,
            );
            for row in 0..4 {
                let ry = 312.0 + row as f32 * 28.0;
                let rw = if row % 2 == 0 { 660.0 } else { 520.0 };
                fill_round(dg, 64.0, ry, rw, 10.0, 4.0, if row == 0 { 0xFF_4A4A5B } else { 0xFF_31313E });
            }
            for row in 0..4 {
                let ry = 504.0 + row as f32 * 28.0;
                let rw = if row == 0 { 420.0 } else { 610.0 - row as f32 * 40.0 };
                fill_round(dg, 64.0, ry, rw, 10.0, 4.0, 0xFF_31313E);
            }
            GdipDeleteGraphics(dg);
        }

        let mut canvas: *mut GpBitmap = ptr::null_mut();
        let st = GdipCreateBitmapFromScan0(
            win_w,
            win_h,
            win_w * 4,
            PixelFormat32bppARGB,
            out.as_mut_ptr(),
            &mut canvas,
        );
        if st != 0 || canvas.is_null() {
            df.dispose();
            GdipDisposeImage(doc_bmp);
            return Err("Could not allocate preview mock canvas".into());
        }
        let mut g: *mut GpGraphics = ptr::null_mut();
        if GdipGetImageGraphicsContext(canvas, &mut g) == 0 && !g.is_null() {
            GdipSetSmoothingMode(g, SmoothingModeHighQuality);
            GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
            let tb_h = toolbar_height_px(scale);
            let ch = win_h - tb_h;
            let (zoom, _) = compute_initial_zoom(doc_w, doc_h, win_w - 32, ch - 32);
            let (pan_x, pan_y) = clamp_pan(0.0, 0.0, zoom, doc_w as f32, doc_h as f32, win_w as f32, ch as f32);
            paint_preview_surface(
                g,
                PreviewPaintView {
                    letter: 'A',
                    src_bmp: doc_bmp,
                    img_w: doc_w,
                    img_h: doc_h,
                    client_w: win_w,
                    client_h: win_h,
                    scale,
                    zoom,
                    fit_active: true,
                    pan_x,
                    pan_y,
                    hover: None,
                    fonts: &df,
                },
            );
            GdipDeleteGraphics(g);
        }
        GdipDisposeImage(canvas);
        df.dispose();
        GdipDisposeImage(doc_bmp);
    }

    for px in out.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    save_bgra_to_file_with_quality(&out, win_w, win_h, path, 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_zoom_bounds_and_non_finite() {
        assert_eq!(clamp_zoom(0.01), MIN_ZOOM);
        assert_eq!(clamp_zoom(12.5), MAX_ZOOM);
        assert_eq!(clamp_zoom(1.0), 1.0);
        assert_eq!(clamp_zoom(f32::NAN), 1.0);
        assert_eq!(clamp_zoom(f32::INFINITY), 1.0);
    }

    #[test]
    fn compute_initial_zoom_normal_vs_tall() {
        // Normal landscape larger than viewport fits whole image.
        let (z, tall) = compute_initial_zoom(1920, 1080, 960, 1080);
        assert!(!tall);
        assert!((z - 0.5).abs() < 0.001);

        // Normal image smaller than viewport caps at 1.0.
        let (z, tall) = compute_initial_zoom(640, 480, 1000, 800);
        assert!(!tall);
        assert_eq!(z, 1.0);

        // Tall screenshot fits width and enables tall mode even when height far exceeds viewport.
        let (z, tall) = compute_initial_zoom(1600, 8000, 800, 600);
        assert!(tall);
        assert!((z - 0.5).abs() < 0.001);

        // Narrow tall screenshot caps at 1.0 in tall mode.
        let (z, tall) = compute_initial_zoom(600, 4000, 1000, 600);
        assert!(tall);
        assert_eq!(z, 1.0);
    }

    #[test]
    fn clamp_pan_centers_fitting_and_clamps_overflow() {
        let (px, py) = clamp_pan(50.0, -30.0, 1.0, 400.0, 300.0, 800.0, 600.0);
        assert_eq!((px, py), (-200.0, -150.0));

        let (px, py) = clamp_pan(-40.0, 900.0, 2.0, 500.0, 400.0, 600.0, 500.0);
        // scaled = 1000x800, max pan = (400, 300)
        assert_eq!((px, py), (0.0, 300.0));

        let (px, py) = clamp_pan(120.0, 80.0, 2.0, 500.0, 400.0, 600.0, 500.0);
        assert_eq!((px, py), (120.0, 80.0));
    }

    #[test]
    fn zoom_at_point_preserves_anchor_pixel() {
        let (img_w, img_h, view_w, view_h) = (2000.0, 2000.0, 800.0, 600.0);
        let (old_z, new_z) = (1.0, 2.5);
        let (pan_x, pan_y) = (300.0, 200.0);
        let (ax, ay) = (520.0, 190.0);
        let expected_ix = (pan_x + ax) / old_z;
        let expected_iy = (pan_y + ay) / old_z;

        let (npx, npy) = zoom_at_point(old_z, new_z, pan_x, pan_y, ax, ay, img_w, img_h, view_w, view_h);
        let got_ix = (npx + ax) / new_z;
        let got_iy = (npy + ay) / new_z;
        assert!((got_ix - expected_ix).abs() < 0.01);
        assert!((got_iy - expected_iy).abs() < 0.01);
    }
}
