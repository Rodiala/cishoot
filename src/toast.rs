use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr;
use std::time::Instant;

use crate::capture::{
    create_geist_font, create_typographic_format, fill_round, save_bgra_to_file_with_quality,
    stroke_round,
};
use crate::win32::*;

const TOAST_CLASS: &str = "Cishot.UpdateToast";

const ENTER_MS: u64 = 280;
const AUTO_CLOSE_MS: u64 = 5000;
const EXIT_MS: u64 = 240;
const ENTER_SLIDE_PX: f32 = 12.0;
const EXIT_SLIDE_PX: f32 = 10.0;

// Logical dimensions (scaled by monitor DPI)
pub(crate) const SHADOW_PAD: f32 = 10.0;
pub(crate) const CARD_W: f32 = 312.0;
pub(crate) const CARD_H: f32 = 70.0;
const WIN_W: f32 = CARD_W + SHADOW_PAD * 2.0;
const WIN_H: f32 = CARD_H + SHADOW_PAD * 2.0;
const MARGIN_EDGE: f32 = 16.0;
const CARD_RADIUS: f32 = 11.0;

// Obsidian Dark tokens matching DESIGN.md & strip.rs
const COL_SURFACE: u32 = 0xFF_1E1E26;
const COL_HAIRLINE: u32 = 0xFF_383847;
const COL_WELL_DEEP: u32 = 0xFF_14141A;
const COL_SURFACE_HOVER: u32 = 0xFF_353544;
const COL_INK_PRIMARY: u32 = 0xFF_F5F5F7;
const COL_INK_SECONDARY: u32 = 0xFF_B6B6C2;
const COL_OK_BG: u32 = 0xFF_166534;
const COL_OK_BORDER: u32 = 0xFF_22C55E;
const COL_OK_TEXT: u32 = 0xFF_DCFCE7;

const CLOSE_BOX: (f32, f32, f32, f32) = (
    SHADOW_PAD + CARD_W - 34.0,
    SHADOW_PAD + 10.0,
    24.0,
    24.0,
);

#[derive(Clone, Copy, Debug, PartialEq)]
struct ToastAnim {
    alpha: u8,
    slide_px: f32,
    progress: f32,
    done: bool,
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

fn ease_in_cubic(t: f32) -> f32 {
    let u = t.clamp(0.0, 1.0);
    u * u * u
}

fn toast_anim_state(elapsed_ms: u64, closing_at_ms: Option<u64>) -> ToastAnim {
    let progress = (1.0 - (elapsed_ms as f32 / AUTO_CLOSE_MS as f32)).clamp(0.0, 1.0);
    if let Some(start) = closing_at_ms {
        let dt = elapsed_ms.saturating_sub(start);
        if dt >= EXIT_MS {
            return ToastAnim {
                alpha: 0,
                slide_px: EXIT_SLIDE_PX,
                progress,
                done: true,
            };
        }
        let t = ease_in_cubic(dt as f32 / EXIT_MS as f32);
        return ToastAnim {
            alpha: ((1.0 - t) * 255.0).round().clamp(0.0, 255.0) as u8,
            slide_px: EXIT_SLIDE_PX * t,
            progress,
            done: false,
        };
    }
    if elapsed_ms >= AUTO_CLOSE_MS + EXIT_MS {
        return ToastAnim {
            alpha: 0,
            slide_px: EXIT_SLIDE_PX,
            progress: 0.0,
            done: true,
        };
    }
    if elapsed_ms >= AUTO_CLOSE_MS {
        let t = ease_in_cubic((elapsed_ms - AUTO_CLOSE_MS) as f32 / EXIT_MS as f32);
        return ToastAnim {
            alpha: ((1.0 - t) * 255.0).round().clamp(0.0, 255.0) as u8,
            slide_px: EXIT_SLIDE_PX * t,
            progress: 0.0,
            done: false,
        };
    }
    if elapsed_ms < ENTER_MS {
        let t = ease_out_cubic(elapsed_ms as f32 / ENTER_MS as f32);
        return ToastAnim {
            alpha: (t * 255.0).round().clamp(0.0, 255.0) as u8,
            slide_px: ENTER_SLIDE_PX * (1.0 - t),
            progress,
            done: false,
        };
    }
    ToastAnim {
        alpha: 255,
        slide_px: 0.0,
        progress,
        done: false,
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ToastAnchor {
    pub owner: HWND,
    pub client_right_x: f32,
    pub client_bottom_y: f32,
}

fn toast_window_pos_for_client(
    origin: (i32, i32),
    client_right_x: f32,
    client_bottom_y: f32,
    scale: f32,
) -> (i32, i32) {
    let win_x = origin.0 + ((client_right_x - CARD_W - SHADOW_PAD) * scale).round() as i32;
    let win_y = origin.1 + ((client_bottom_y - CARD_H - SHADOW_PAD) * scale).round() as i32;
    (win_x, win_y)
}

unsafe fn anchor_screen_pos(anchor: ToastAnchor, scale: f32) -> Option<(i32, i32)> {
    if anchor.owner == 0
        || IsWindow(anchor.owner) == 0
        || IsWindowVisible(anchor.owner) == 0
        || IsIconic(anchor.owner) != 0
    {
        return None;
    }
    let mut origin = POINT { x: 0, y: 0 };
    if ClientToScreen(anchor.owner, &mut origin) == 0 {
        return None;
    }
    Some(toast_window_pos_for_client(
        (origin.x, origin.y),
        anchor.client_right_x,
        anchor.client_bottom_y,
        scale,
    ))
}

struct ToastState {
    hwnd: HWND,
    scale: f32,
    anchor: Option<ToastAnchor>,
    anchor_x: i32,
    anchor_y: i32,
    win_w: i32,
    win_h: i32,
    started: Option<Instant>,
    closing_at_ms: Option<u64>,
    open_ticks: u32,
    close_ticks: u32,
    hover_close: bool,
    tracking_leave: bool,
    last_bar_q: i32,
    last_hover: bool,
    last_alpha: u8,
    last_slide_px: i32,
    last_pos: (i32, i32),
    mem_dc: HDC,
    bmp: HBITMAP,
    old_bmp: HGDIOBJ,
    bits: *mut u8,
    base_normal: Vec<u8>,
    base_hover: Vec<u8>,
    ticker: Option<VsyncTicker>,
}

thread_local! {
    static TOAST: RefCell<Option<ToastState>> = const { RefCell::new(None) };
}

pub fn register_toast_class(hinst: HINSTANCE) {
    unsafe {
        let cname = wide(TOAST_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: toast_proc,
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

fn premultiply_bgra_into(src: &[u8], dst: *mut u8) {
    if dst.is_null() {
        return;
    }
    let out = unsafe { std::slice::from_raw_parts_mut(dst, src.len()) };
    for (s, d) in src.as_chunks::<4>().0.iter().zip(out.as_chunks_mut::<4>().0.iter_mut()) {
        let a = s[3] as u32;
        d[0] = ((s[0] as u32 * a + 127) / 255) as u8;
        d[1] = ((s[1] as u32 * a + 127) / 255) as u8;
        d[2] = ((s[2] as u32 * a + 127) / 255) as u8;
        d[3] = a as u8;
    }
}

pub(crate) struct ToastDrawSpec<'a> {
    pub ox: f32,
    pub oy: f32,
    pub title: &'a str,
    pub subtitle: &'a str,
    pub progress: f32,
    pub hover_close: bool,
    pub scale: f32,
}

pub(crate) unsafe fn paint_toast_surface_at(g: *mut GpGraphics, spec: ToastDrawSpec<'_>) {
    let ToastDrawSpec {
        ox,
        oy,
        title,
        subtitle,
        progress,
        hover_close,
        scale,
    } = spec;
    let sx = |v: f32| v * scale;
    let lw = (1.0 * scale).max(1.0);
    let cx = ox + sx(SHADOW_PAD);
    let cy = oy + sx(SHADOW_PAD);
    let cw = sx(CARD_W);
    let ch = sx(CARD_H);
    let rad = sx(CARD_RADIUS);

    // Soft outer drop shadow (per-pixel alpha)
    fill_round(g, cx - sx(1.0), cy + sx(4.0), cw + sx(2.0), ch + sx(2.0), rad + sx(1.5), 0x22_000000);
    fill_round(g, cx, cy + sx(2.0), cw, ch + sx(1.0), rad + sx(0.5), 0x34_000000);

    // Card fill & border
    fill_round(g, cx, cy, cw, ch, rad, COL_SURFACE);
    let card_rc = RectF::new(cx, cy, cw, ch);
    stroke_round(g, card_rc, rad, COL_HAIRLINE, lw);

    // Top sheen inside card
    let mut sheen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(0x18_FFFFFF, lw, UnitPixel, &mut sheen) == 0 && !sheen.is_null() {
        GdipDrawLine(g, sheen, cx + rad, cy + lw, cx + cw - rad, cy + lw);
        GdipDeletePen(sheen);
    }

    // Left emerald check badge
    let bd = sx(32.0);
    let bx = cx + sx(14.0);
    let by = cy + sx(15.0);
    let mut fbr: *mut GpBrush = ptr::null_mut();
    if GdipCreateSolidFill(COL_OK_BG, &mut fbr) == 0 && !fbr.is_null() {
        GdipFillEllipse(g, fbr, bx, by, bd, bd);
        GdipDeleteBrush(fbr);
    }
    let mut bpen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(COL_OK_BORDER, (1.4 * scale).max(1.2), UnitPixel, &mut bpen) == 0 && !bpen.is_null() {
        GdipDrawEllipse(g, bpen, bx, by, bd, bd);
        GdipDeletePen(bpen);
    }
    let mut cpen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(COL_OK_TEXT, (2.2 * scale).max(1.6), UnitPixel, &mut cpen) == 0 && !cpen.is_null() {
        GdipSetPenStartCap(cpen, LineCapRound);
        GdipSetPenEndCap(cpen, LineCapRound);
        GdipSetPenLineJoin(cpen, LineJoinRound);
        let pts = [
            PointF { x: bx + bd * 0.29, y: by + bd * 0.52 },
            PointF { x: bx + bd * 0.44, y: by + bd * 0.67 },
            PointF { x: bx + bd * 0.72, y: by + bd * 0.36 },
        ];
        GdipDrawLines(g, cpen, pts.as_ptr(), 3);
        GdipDeletePen(cpen);
    }

    // Title & subtitle
    let cl_x = ox + sx(CLOSE_BOX.0);
    let cl_y = oy + sx(CLOSE_BOX.1);
    let tx = bx + bd + sx(12.0);
    let tw = (cl_x - sx(6.0) - tx).max(40.0);
    let (fam_bold, title_font) = create_geist_font(13.5 * scale, true);
    let (fam_reg, sub_font) = create_geist_font(12.0 * scale, false);
    let fmt = create_typographic_format();
    if !fmt.is_null() {
        let _ = GdipSetStringFormatAlign(fmt, StringAlignmentNear);
        let _ = GdipSetStringFormatLineAlign(fmt, StringAlignmentCenter);
    }
    if !title_font.is_null() && !fmt.is_null() {
        let mut br: *mut GpBrush = ptr::null_mut();
        if GdipCreateSolidFill(COL_INK_PRIMARY, &mut br) == 0 && !br.is_null() {
            let wt: Vec<u16> = title.encode_utf16().collect();
            let trc = RectF::new(tx, cy + sx(12.0), tw, sx(20.0));
            GdipDrawString(g, wt.as_ptr(), wt.len() as i32, title_font, &trc, fmt, br);
            GdipDeleteBrush(br);
        }
    }
    if !sub_font.is_null() && !fmt.is_null() {
        let mut br: *mut GpBrush = ptr::null_mut();
        if GdipCreateSolidFill(COL_INK_SECONDARY, &mut br) == 0 && !br.is_null() {
            let ws: Vec<u16> = subtitle.encode_utf16().collect();
            let src_rc = RectF::new(tx, cy + sx(32.0), tw, sx(18.0));
            GdipDrawString(g, ws.as_ptr(), ws.len() as i32, sub_font, &src_rc, fmt, br);
            GdipDeleteBrush(br);
        }
    }
    if !fmt.is_null() { GdipDeleteStringFormat(fmt); }
    if !sub_font.is_null() { GdipDeleteFont(sub_font); }
    if !fam_reg.is_null() { GdipDeleteFontFamily(fam_reg); }
    if !title_font.is_null() { GdipDeleteFont(title_font); }
    if !fam_bold.is_null() { GdipDeleteFontFamily(fam_bold); }

    // Close button (X)
    let cl_w = sx(CLOSE_BOX.2);
    let cl_h = sx(CLOSE_BOX.3);
    if hover_close {
        fill_round(g, cl_x, cl_y, cl_w, cl_h, sx(6.0), COL_SURFACE_HOVER);
    }
    let ic_col = if hover_close { COL_INK_PRIMARY } else { COL_INK_SECONDARY };
    let mut xpen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(ic_col, (1.6 * scale).max(1.2), UnitPixel, &mut xpen) == 0 && !xpen.is_null() {
        GdipSetPenStartCap(xpen, LineCapRound);
        GdipSetPenEndCap(xpen, LineCapRound);
        let pad = sx(7.5);
        GdipDrawLine(g, xpen, cl_x + pad, cl_y + pad, cl_x + cl_w - pad, cl_y + cl_h - pad);
        GdipDrawLine(g, xpen, cl_x + cl_w - pad, cl_y + pad, cl_x + pad, cl_y + cl_h - pad);
        GdipDeletePen(xpen);
    }

    // 5-second countdown progress bar inset along the bottom edge
    let bar_x = cx + sx(12.0);
    let bar_w = cw - sx(24.0);
    let bar_h = sx(3.0);
    let bar_y = cy + ch - sx(9.0);
    fill_round(g, bar_x, bar_y, bar_w, bar_h, bar_h * 0.5, COL_WELL_DEEP);
    let frac = progress.clamp(0.0, 1.0);
    let fill_w = (bar_w * frac).max(if frac > 0.0 { bar_h } else { 0.0 });
    if fill_w > 0.0 {
        fill_round(g, bar_x, bar_y, fill_w, bar_h, bar_h * 0.5, COL_OK_BORDER);
    }
}

unsafe fn render_base_card(
    win_w: i32,
    win_h: i32,
    title: &str,
    subtitle: &str,
    scale: f32,
    hover_close: bool,
) -> Vec<u8> {
    let mut raw = vec![0u8; (win_w * win_h * 4) as usize];
    let mut bmp: *mut GpBitmap = ptr::null_mut();
    if GdipCreateBitmapFromScan0(
        win_w,
        win_h,
        win_w * 4,
        PixelFormat32bppARGB,
        raw.as_mut_ptr(),
        &mut bmp,
    ) == 0
        && !bmp.is_null()
    {
        let mut g: *mut GpGraphics = ptr::null_mut();
        if GdipGetImageGraphicsContext(bmp, &mut g) == 0 && !g.is_null() {
            GdipSetSmoothingMode(g, SmoothingModeHighQuality);
            GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);
            GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
            paint_toast_surface_at(
                g,
                ToastDrawSpec {
                    ox: 0.0,
                    oy: 0.0,
                    title,
                    subtitle,
                    progress: 0.0,
                    hover_close,
                    scale,
                },
            );
            GdipDeleteGraphics(g);
        }
        GdipDisposeImage(bmp);
    }
    let mut premul = vec![0u8; raw.len()];
    premultiply_bgra_into(&raw, premul.as_mut_ptr());
    premul
}

fn bar_fill_width(scale: f32, progress: f32) -> f32 {
    let bar_w = (CARD_W - 24.0) * scale;
    let bar_h = 3.0 * scale;
    let frac = progress.clamp(0.0, 1.0);
    if frac > 0.0 {
        (bar_w * frac).max(bar_h)
    } else {
        0.0
    }
}

unsafe fn blit_toast_progress(st: &ToastState, progress: f32) {
    if st.bits.is_null() {
        return;
    }
    let base = if st.hover_close { &st.base_hover } else { &st.base_normal };
    let dst = std::slice::from_raw_parts_mut(st.bits, base.len());
    dst.copy_from_slice(base);

    let fill_w = bar_fill_width(st.scale, progress);
    if fill_w <= 0.0 {
        return;
    }
    let bx = (SHADOW_PAD + 12.0) * st.scale;
    let bar_h = 3.0 * st.scale;
    let by = (SHADOW_PAD + CARD_H - 9.0) * st.scale;
    let r = bar_h * 0.5;
    let cy = by + r;
    let x0 = bx + r;
    let x1 = (bx + fill_w - r).max(x0);

    let min_x = (bx.floor() as i32 - 1).max(0);
    let max_x = ((bx + fill_w).ceil() as i32 + 1).min(st.win_w - 1);
    let min_y = (by.floor() as i32 - 1).max(0);
    let max_y = ((by + bar_h).ceil() as i32 + 1).min(st.win_h - 1);

    let src_b = (COL_OK_BORDER & 0xFF) as f32;
    let src_g = ((COL_OK_BORDER >> 8) & 0xFF) as f32;
    let src_r = ((COL_OK_BORDER >> 16) & 0xFF) as f32;
    let stride = (st.win_w * 4) as usize;

    for py in min_y..=max_y {
        let dy = (py as f32 + 0.5) - cy;
        let dy2 = dy * dy;
        let row = py as usize * stride;
        for px in min_x..=max_x {
            let sx = px as f32 + 0.5;
            let dx = sx - sx.clamp(x0, x1);
            let dist = (dx * dx + dy2).sqrt() - r;
            let cov = (0.5 - dist).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let off = row + px as usize * 4;
            let inv = 1.0 - cov;
            dst[off] = (src_b * cov + dst[off] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            dst[off + 1] = (src_g * cov + dst[off + 1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            dst[off + 2] = (src_r * cov + dst[off + 2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            dst[off + 3] = (255.0 * cov + dst[off + 3] as f32 * inv).round().clamp(0.0, 255.0) as u8;
        }
    }
}

unsafe fn push_layered(st: &ToastState, anim: ToastAnim) -> bool {
    let pt_dst = POINT {
        x: st.anchor_x,
        y: st.anchor_y + (anim.slide_px * st.scale).round() as i32,
    };
    let size = SIZE {
        cx: st.win_w,
        cy: st.win_h,
    };
    let pt_src = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER,
        BlendFlags: 0,
        SourceConstantAlpha: anim.alpha,
        AlphaFormat: AC_SRC_ALPHA,
    };
    UpdateLayeredWindow(
        st.hwnd,
        0,
        &pt_dst,
        &size,
        st.mem_dc,
        &pt_src,
        0,
        &blend,
        ULW_ALPHA,
    ) != 0
}

unsafe fn tick_toast(hwnd: HWND) {
    let (done, destroy_hwnd) = TOAST.with(|cell| {
        let Ok(mut b) = cell.try_borrow_mut() else { return (false, 0) };
        let Some(st) = b.as_mut() else { return (false, 0) };
        if let Some(ticker) = st.ticker.as_ref() {
            ticker.ack();
        }
        let started = *st.started.get_or_insert_with(Instant::now);
        let elapsed = started.elapsed().as_millis() as u64;
        let anim = toast_anim_state(elapsed, st.closing_at_ms);
        if st.closing_at_ms.is_some() || elapsed >= AUTO_CLOSE_MS {
            st.close_ticks = st.close_ticks.saturating_add(1);
        } else if elapsed < ENTER_MS {
            st.open_ticks = st.open_ticks.saturating_add(1);
        }
        if anim.done {
            st.ticker = None;
            return (true, st.hwnd);
        }
        if let Some(a) = st.anchor {
            if let Some((nx, ny)) = anchor_screen_pos(a, st.scale) {
                st.anchor_x = nx;
                st.anchor_y = ny;
            }
        }
        let bar_q = (bar_fill_width(st.scale, anim.progress) * 4.0).round() as i32;
        let buf_changed = bar_q != st.last_bar_q || st.hover_close != st.last_hover;
        if buf_changed {
            st.last_bar_q = bar_q;
            st.last_hover = st.hover_close;
            blit_toast_progress(st, anim.progress);
        }
        let slide_i = (anim.slide_px * st.scale).round() as i32;
        let pos = (st.anchor_x, st.anchor_y);
        if buf_changed || anim.alpha != st.last_alpha || slide_i != st.last_slide_px || pos != st.last_pos {
            st.last_alpha = anim.alpha;
            st.last_slide_px = slide_i;
            st.last_pos = pos;
            let _ = push_layered(st, anim);
        }
        (false, 0)
    });
    if done {
        if destroy_hwnd != 0 {
            DestroyWindow(destroy_hwnd);
        } else {
            DestroyWindow(hwnd);
        }
    }
}

fn close_hit(x: f32, y: f32, scale: f32) -> bool {
    let cx = CLOSE_BOX.0 * scale;
    let cy = CLOSE_BOX.1 * scale;
    let cw = CLOSE_BOX.2 * scale;
    let ch = CLOSE_BOX.3 * scale;
    x >= cx && x <= cx + cw && y >= cy && y <= cy + ch
}

pub fn show_update_toast(
    hinst: HINSTANCE,
    owner_hwnd: HWND,
    from_ver: &str,
    to_ver: &str,
    anchor: Option<ToastAnchor>,
) -> bool {
    unsafe {
        let prev = TOAST.with(|cell| {
            cell.try_borrow().ok().and_then(|b| b.as_ref().map(|s| s.hwnd))
        });
        if let Some(old_hwnd) = prev {
            if old_hwnd != 0 {
                DestroyWindow(old_hwnd);
            }
        }

        let active_anchor = anchor.filter(|a| a.owner != 0 && IsWindow(a.owner) != 0);
        let dpi = active_anchor
            .map(|a| GetDpiForWindow(a.owner))
            .filter(|&d| d > 0)
            .unwrap_or_else(|| GetDpiForSystem())
            .max(96);
        let scale = dpi as f32 / 96.0;
        let win_w = (WIN_W * scale).round() as i32;
        let win_h = (WIN_H * scale).round() as i32;

        let (anchored, anchor_x, anchor_y) = if let Some(a) = active_anchor {
            if let Some((ax, ay)) = anchor_screen_pos(a, scale) {
                (Some(a), ax, ay)
            } else {
                (None, 0, 0)
            }
        } else {
            (None, 0, 0)
        };

        let (anchor_x, anchor_y) = if anchored.is_some() {
            (anchor_x, anchor_y)
        } else {
            let mut work = RECT::default();
            let got_work = SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                (&mut work as *mut RECT) as *mut c_void,
                0,
            ) != 0;
            let margin = (MARGIN_EDGE * scale).round() as i32;
            let pad = (SHADOW_PAD * scale).round() as i32;
            let ax = if got_work {
                work.right - win_w - margin + pad
            } else {
                GetSystemMetrics(SM_CXVIRTUALSCREEN) - win_w - margin
            };
            let ay = if got_work {
                work.bottom - win_h - margin + pad
            } else {
                GetSystemMetrics(SM_CYVIRTUALSCREEN) - win_h - margin
            };
            (ax, ay)
        };

        // Owned popups stay above their owner without floating over other apps;
        // only fall back to TOPMOST when unanchored at screen bottom-right.
        let mut ex_style = WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE;
        if anchored.is_none() {
            ex_style |= WS_EX_TOPMOST;
        }
        let parent_owner = anchored.map(|a| a.owner).unwrap_or(owner_hwnd);

        let cname = wide(TOAST_CLASS);
        let title_w = wide("Cishot Updated");
        let hwnd = CreateWindowExW(
            ex_style,
            cname.as_ptr(),
            title_w.as_ptr(),
            WS_POPUP,
            anchor_x,
            anchor_y,
            win_w,
            win_h,
            parent_owner,
            0,
            hinst,
            ptr::null_mut(),
        );
        if hwnd == 0 {
            return false;
        }

        let screen_dc = GetDC(0);
        let mem_dc = CreateCompatibleDC(screen_dc);
        let mut bmi = BITMAPINFO::default();
        bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = win_w;
        bmi.bmiHeader.biHeight = -win_h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut bits: *mut c_void = ptr::null_mut();
        let bmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
        if screen_dc != 0 {
            ReleaseDC(0, screen_dc);
        }
        if bmp == 0 || mem_dc == 0 || bits.is_null() {
            if bmp != 0 { DeleteObject(bmp); }
            if mem_dc != 0 { DeleteDC(mem_dc); }
            DestroyWindow(hwnd);
            return false;
        }
        let old_bmp = SelectObject(mem_dc, bmp);

        let title_str = "Update successful";
        let subtitle_str = format!("Updated from v{} to v{}", from_ver, to_ver);
        let base_normal = render_base_card(win_w, win_h, title_str, &subtitle_str, scale, false);
        let base_hover = render_base_card(win_w, win_h, title_str, &subtitle_str, scale, true);
        let anim0 = toast_anim_state(0, None);
        let mut st = ToastState {
            hwnd,
            scale,
            anchor: anchored,
            anchor_x,
            anchor_y,
            win_w,
            win_h,
            started: None,
            closing_at_ms: None,
            open_ticks: 0,
            close_ticks: 0,
            hover_close: false,
            tracking_leave: false,
            last_bar_q: (bar_fill_width(scale, anim0.progress) * 4.0).round() as i32,
            last_hover: false,
            last_alpha: anim0.alpha,
            last_slide_px: (anim0.slide_px * scale).round() as i32,
            last_pos: (anchor_x, anchor_y),
            mem_dc,
            bmp,
            old_bmp,
            bits: bits as *mut u8,
            base_normal,
            base_hover,
            ticker: None,
        };
        blit_toast_progress(&st, anim0.progress);
        let ulw_ok = push_layered(&st, anim0);
        if ulw_ok {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            st.ticker = Some(VsyncTicker::start(hwnd, WM_APP_TOAST_TICK));
        }

        TOAST.with(|cell| {
            if let Ok(mut b) = cell.try_borrow_mut() {
                *b = Some(st);
            }
        });

        if !ulw_ok {
            DestroyWindow(hwnd);
            return false;
        }
        true
    }
}

unsafe extern "system" fn toast_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_APP_TOAST_TICK => {
            tick_toast(hwnd);
            0
        }
        WM_SETCURSOR => {
            if (lparam & 0xFFFF) != 1 {
                return DefWindowProcW(hwnd, msg, wparam, lparam);
            }
            let pointer = TOAST.with(|cell| {
                cell.try_borrow()
                    .ok()
                    .and_then(|b| b.as_ref().map(|st| st.hover_close))
                    .unwrap_or(false)
            });
            SetCursor(LoadCursorW(0, if pointer { IDC_HAND } else { IDC_ARROW }));
            1
        }
        WM_MOUSEMOVE => {
            let x = (lparam & 0xFFFF) as u16 as i16 as f32;
            let y = ((lparam >> 16) & 0xFFFF) as u16 as i16 as f32;
            let changed = TOAST.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return false };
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
                let next = close_hit(x, y, st.scale);
                if next != st.hover_close {
                    st.hover_close = next;
                    true
                } else {
                    false
                }
            });
            if changed {
                tick_toast(hwnd);
            }
            0
        }
        WM_MOUSELEAVE => {
            let changed = TOAST.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return false };
                let Some(st) = b.as_mut() else { return false };
                st.tracking_leave = false;
                if st.hover_close {
                    st.hover_close = false;
                    true
                } else {
                    false
                }
            });
            if changed {
                tick_toast(hwnd);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lparam & 0xFFFF) as u16 as i16 as f32;
            let y = ((lparam >> 16) & 0xFFFF) as u16 as i16 as f32;
            let should_close = TOAST.with(|cell| {
                let Ok(mut b) = cell.try_borrow_mut() else { return false };
                let Some(st) = b.as_mut() else { return false };
                if close_hit(x, y, st.scale) && st.closing_at_ms.is_none() {
                    let started = *st.started.get_or_insert_with(Instant::now);
                    st.closing_at_ms = Some(started.elapsed().as_millis() as u64);
                    return true;
                }
                false
            });
            if should_close {
                tick_toast(hwnd);
            }
            0
        }
        WM_DESTROY => {
            let taken = TOAST.with(|cell| cell.try_borrow_mut().ok().and_then(|mut b| b.take()));
            if let Some(st) = taken {
                if st.mem_dc != 0 {
                    if st.old_bmp != 0 {
                        SelectObject(st.mem_dc, st.old_bmp);
                    }
                    if st.bmp != 0 {
                        DeleteObject(st.bmp);
                    }
                    DeleteDC(st.mem_dc);
                }
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Exercises the live layered toast window and message pump for `--selftest`.
pub(crate) fn verify_live_toast(hinst: HINSTANCE, owner_hwnd: HWND, from_ver: &str, to_ver: &str) -> Result<String, String> {
    if !show_update_toast(hinst, owner_hwnd, from_ver, to_ver, None) {
        return Err("show_update_toast returned false".into());
    }
    let open_deadline = Instant::now() + std::time::Duration::from_millis(180);
    unsafe {
        let mut msg = MSG::default();
        while Instant::now() < open_deadline {
            while PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            Sleep(2);
        }
        let info = TOAST.with(|cell| {
            cell.try_borrow_mut().ok().and_then(|mut b| {
                b.as_mut().map(|st| {
                    let started = *st.started.get_or_insert_with(Instant::now);
                    let elapsed = started.elapsed().as_millis() as u64;
                    let anim = toast_anim_state(elapsed, st.closing_at_ms);
                    let ulw_ok = push_layered(st, anim);
                    let visible = IsWindowVisible(st.hwnd) != 0;
                    st.closing_at_ms = Some(elapsed);
                    (st.hwnd, visible, anim.alpha, st.open_ticks, ulw_ok)
                })
            })
        });
        let Some((toast_hwnd, visible, alpha, open_ticks, ulw_ok)) = info else {
            return Err("toast state missing after live open pump".into());
        };

        let close_deadline = Instant::now() + std::time::Duration::from_millis(EXIT_MS + 300);
        let mut close_ticks = 0u32;
        let mut closed = false;
        while Instant::now() < close_deadline {
            while PeekMessageW(&mut msg, 0, 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let alive = TOAST.with(|cell| {
                cell.try_borrow().ok().and_then(|b| b.as_ref().map(|st| st.close_ticks))
            });
            if let Some(ct) = alive {
                close_ticks = ct;
            } else {
                closed = true;
                break;
            }
            Sleep(2);
        }
        if !closed {
            DestroyWindow(toast_hwnd);
        }
        if !visible || !ulw_ok || alpha == 0 || open_ticks < 4 || !closed || close_ticks < 4 {
            return Err(format!(
                "live toast check failed: visible={} ulw_ok={} alpha={} open_ticks={} closed={} close_ticks={}",
                visible, ulw_ok, alpha, open_ticks, closed, close_ticks
            ));
        }
        Ok(format!(
            "visible={} ulw_ok={} alpha={} open_ticks={} close_ticks={} closed={}",
            visible, ulw_ok, alpha, open_ticks, close_ticks, closed
        ))
    }
}

/// Renders the update toast over a neutral backdrop at 1.25x DPI for `--selftest`.
pub(crate) fn render_toast_preview(path: &str, from_ver: &str, to_ver: &str) -> Result<(), String> {
    let scale = 1.25f32;
    let pw = (WIN_W * scale).round() as i32;
    let ph = (WIN_H * scale).round() as i32;
    let mut bgra = vec![0u8; (pw * ph * 4) as usize];
    for p in bgra.as_chunks_mut::<4>().0 {
        p[0] = 0x16;
        p[1] = 0x12;
        p[2] = 0x10;
        p[3] = 0xFF;
    }
    unsafe {
        let mut bmp: *mut GpBitmap = ptr::null_mut();
        if GdipCreateBitmapFromScan0(pw, ph, pw * 4, PixelFormat32bppARGB, bgra.as_mut_ptr(), &mut bmp) != 0
            || bmp.is_null()
        {
            return Err("GdipCreateBitmapFromScan0 failed for toast preview".into());
        }
        let mut g: *mut GpGraphics = ptr::null_mut();
        if GdipGetImageGraphicsContext(bmp, &mut g) == 0 && !g.is_null() {
            GdipSetSmoothingMode(g, SmoothingModeHighQuality);
            GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);
            GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
            let sub = format!("Updated from v{} to v{}", from_ver, to_ver);
            paint_toast_surface_at(
                g,
                ToastDrawSpec {
                    ox: 0.0,
                    oy: 0.0,
                    title: "Update successful",
                    subtitle: &sub,
                    progress: 0.72,
                    hover_close: false,
                    scale,
                },
            );
            GdipDeleteGraphics(g);
        }
        GdipDisposeImage(bmp);
    }
    save_bgra_to_file_with_quality(&bgra, pw, ph, path, 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_anim_covers_enter_hold_auto_close_and_manual_close() {
        let start = toast_anim_state(0, None);
        assert_eq!(start.alpha, 0);
        assert!((start.progress - 1.0).abs() < 0.001);
        assert!(!start.done);

        let mid_hold = toast_anim_state(2500, None);
        assert_eq!(mid_hold.alpha, 255);
        assert_eq!(mid_hold.slide_px, 0.0);
        assert!((mid_hold.progress - 0.5).abs() < 0.01);
        assert!(!mid_hold.done);

        let close_early = toast_anim_state(1000 + EXIT_MS / 5, Some(1000));
        assert!(close_early.alpha > 240, "exit should ease in gently, got {}", close_early.alpha);
        assert!(close_early.slide_px < 1.0);

        let fading = toast_anim_state(AUTO_CLOSE_MS + EXIT_MS / 2, None);
        assert!(fading.alpha > 0 && fading.alpha < 255);
        assert!(fading.slide_px > 0.0);
        assert!(!fading.done);

        let finished = toast_anim_state(AUTO_CLOSE_MS + EXIT_MS, None);
        assert_eq!(finished.alpha, 0);
        assert!(finished.done);

        let manual = toast_anim_state(1000 + EXIT_MS, Some(1000));
        assert_eq!(manual.alpha, 0);
        assert!(manual.done);
    }

    #[test]
    fn toast_anchor_aligns_card_over_right_bottom_update_slot() {
        let (x1, y1) = toast_window_pos_for_client((100, 200), 516.0, 688.0, 1.0);
        assert_eq!(x1, 100 + 194);
        assert_eq!(y1, 200 + 608);

        let (x2, y2) = toast_window_pos_for_client((100, 200), 516.0, 688.0, 1.25);
        assert_eq!(x2, 100 + 243);
        assert_eq!(y2, 200 + 760);
    }
}
