use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use crate::capture::{
    create_geist_font, create_typographic_format, fill_round, stroke_round, DesktopCapture,
};
use crate::overlay::SnapshotPayload;
use crate::win32::*;

const PICKER_CLASS: &str = "Cishot.ScrollPicker";
const BAR_CLASS: &str = "Cishot.ScrollBar";
const FRAME_CLASS: &str = "Cishot.ScrollFrame";

const TIMER_BAR_ANIM: usize = 1;
const MIN_TARGET_W: i32 = 120;
const MIN_TARGET_H: i32 = 120;
const MIN_CUSTOM_W: i32 = 64;
const MIN_CUSTOM_H: i32 = 64;

// Safety caps (lossless 1:1 BGRA)
const MAX_SCROLL_HEIGHT: i32 = 32_000;
const MAX_SCROLL_BYTES: usize = 384 * 1024 * 1024;
const MAX_FRAMES: usize = 240;
const MAX_STALE_STEPS: u32 = 4;
const MAX_NO_MATCH_STEPS: u32 = 4;
const SAMPLE_COLS: usize = 64;

// Obsidian Dark tokens matching DESIGN.md / options.rs / strip.rs
const COL_SURFACE: u32 = 0xEE_14141A;
const COL_SURFACE_SOLID: u32 = 0xFF_1E1E26;
const COL_KEYCAP: u32 = 0xFF_31313E;
const COL_BORDER: u32 = 0xFF_383847;
const COL_BORDER_KEYCAP: u32 = 0xFF_5B5B6E;
const COL_INK_PRIMARY: u32 = 0xFF_F5F5F7;
const COL_INK_SECONDARY: u32 = 0xFF_B6B6C2;
const COL_INK_MUTED: u32 = 0xFF_9494A3;
const COL_ACCENT: u32 = 0xFF_3B82F6;
const COL_ACCENT_SOFT: u32 = 0xFF_93C5FD;
const COL_PRIMARY_BTN: u32 = 0xFF_F4F4F6;
const COL_PRIMARY_BTN_HOVER: u32 = 0xFF_FFFFFF;
const COL_PRIMARY_BTN_INK: u32 = 0xFF_111114;

// Stop bar logical dimensions
const BAR_W: f32 = 496.0;
const BAR_H: f32 = 68.0;
const BAR_PAD: f32 = 8.0;
const BAR_BTN_X: f32 = 342.0;
const BAR_BTN_W: f32 = 92.0;
const BAR_BTN_H: f32 = 34.0;

static SCROLL_ACTIVE: AtomicBool = AtomicBool::new(false);
static SCROLL_STOP: AtomicBool = AtomicBool::new(false);
static SCROLL_MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
static SCROLL_LIVE_H: AtomicI32 = AtomicI32::new(0);
static SCROLL_LIVE_FRAMES: AtomicU32 = AtomicU32::new(0);
static LAST_CAPPED: AtomicBool = AtomicBool::new(false);
static BAR_HWND: AtomicIsize = AtomicIsize::new(0);
static FRAME_HWND: AtomicIsize = AtomicIsize::new(0);
static BAR_AFFINITY_OK: AtomicBool = AtomicBool::new(false);
static FRAME_AFFINITY_OK: AtomicBool = AtomicBool::new(false);
static FINISHED_PAYLOAD: Mutex<Option<Result<SnapshotPayload, String>>> = Mutex::new(None);
static BAR_RECT: Mutex<Option<RECT>> = Mutex::new(None);
static FRAME_RECT: Mutex<Option<RECT>> = Mutex::new(None);

struct TimerPeriodGuard;

impl TimerPeriodGuard {
    fn new() -> Self {
        unsafe {
            timeBeginPeriod(1);
        }
        Self
    }
}

impl Drop for TimerPeriodGuard {
    fn drop(&mut self) {
        unsafe {
            timeEndPeriod(1);
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct ScrollTarget {
    hwnd: HWND,
    rect: RECT,
    is_web_viewport: bool,
}

#[derive(Clone, Debug)]
pub struct Frame {
    pub width: i32,
    pub height: i32,
    pub bgra: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OverlapResult {
    SamePage,
    Shifted { dy: i32, overlap: i32, mae: f32 },
    NoMatch,
}

pub struct ScrollStitcher {
    pub width: i32,
    pub frame_h: i32,
    pub top_sticky: i32,
    pub bot_sticky: i32,
    sticky_locked: bool,
    pub master: Vec<u8>,
    pub master_h: i32,
    pub frames: usize,
    prev_frame: Frame,
    bot_band: Vec<u8>,
    pub capped: bool,
}

impl ScrollStitcher {
    pub fn new(first: Frame) -> Self {
        let width = first.width;
        let frame_h = first.height;
        let master = first.bgra.clone();
        Self {
            width,
            frame_h,
            top_sticky: 0,
            bot_sticky: 0,
            sticky_locked: false,
            master,
            master_h: frame_h,
            frames: 1,
            prev_frame: first,
            bot_band: Vec::new(),
            capped: false,
        }
    }

    pub fn current_height(&self) -> i32 {
        self.master_h + self.bot_sticky
    }

    pub fn push_frame(&mut self, curr: Frame) -> OverlapResult {
        if curr.width != self.width || curr.height != self.frame_h || self.frame_h <= 0 {
            return OverlapResult::NoMatch;
        }
        // Detect sticky top/bottom chrome once we have motion between frame 0 and frame 1.
        let mut newly_locked_sticky = false;
        let (cand_top, cand_bot) = if !self.sticky_locked {
            detect_sticky_bands(&self.prev_frame, &curr)
        } else {
            (self.top_sticky, self.bot_sticky)
        };

        let ov = find_vertical_overlap(&self.prev_frame, &curr, cand_top, cand_bot);
        match ov {
            OverlapResult::SamePage => OverlapResult::SamePage,
            OverlapResult::NoMatch => OverlapResult::NoMatch,
            OverlapResult::Shifted { dy, overlap, mae } => {
                if !self.sticky_locked {
                    self.top_sticky = cand_top;
                    self.bot_sticky = cand_bot;
                    self.sticky_locked = true;
                    newly_locked_sticky = true;
                }
                let row_bytes = (self.width as usize) * 4;
                if newly_locked_sticky && self.bot_sticky > 0 {
                    // Trim bottom sticky footer off frame 0 so it only appears once at the end.
                    let trim_rows = self.bot_sticky.min(self.master_h);
                    self.master_h -= trim_rows;
                    self.master.truncate((self.master_h as usize) * row_bytes);
                }

                let interior_end = self.frame_h - self.bot_sticky;
                let append_start = (self.top_sticky + overlap).min(interior_end);
                let append_rows = (interior_end - append_start).max(0);
                if append_rows > 0 {
                    let allowed_by_h = (MAX_SCROLL_HEIGHT - self.bot_sticky - self.master_h).max(0);
                    let max_rows_mem = (MAX_SCROLL_BYTES / row_bytes.max(1)) as i32;
                    let allowed_by_mem = (max_rows_mem - self.bot_sticky - self.master_h).max(0);
                    let take_rows = append_rows.min(allowed_by_h).min(allowed_by_mem);
                    if take_rows < append_rows {
                        self.capped = true;
                    }
                    if take_rows > 0 {
                        let start_byte = (append_start as usize) * row_bytes;
                        let len_bytes = (take_rows as usize) * row_bytes;
                        self.master
                            .extend_from_slice(&curr.bgra[start_byte..start_byte + len_bytes]);
                        self.master_h += take_rows;
                    }
                }
                if self.bot_sticky > 0 {
                    let bs = ((self.frame_h - self.bot_sticky) as usize) * row_bytes;
                    let be = (self.frame_h as usize) * row_bytes;
                    self.bot_band.clear();
                    self.bot_band.extend_from_slice(&curr.bgra[bs..be]);
                }
                self.prev_frame = curr;
                self.frames += 1;
                OverlapResult::Shifted { dy, overlap, mae }
            }
        }
    }

    pub fn finish(mut self) -> (Vec<u8>, i32, i32) {
        if self.bot_sticky > 0 && !self.bot_band.is_empty() {
            self.master.extend_from_slice(&self.bot_band);
            self.master_h += self.bot_sticky;
        }
        for px in self.master.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        (self.master, self.width, self.master_h.max(1))
    }
}

fn sample_bounds(width: i32) -> (i32, i32) {
    // Exclude thin border / right-side scrollbar gutter so thumb movement never confuses matching.
    let margin_l = (width / 20).clamp(4, 24).min(width / 4);
    let margin_r = (width / 16).clamp(18, 28).min(width / 3);
    let x0 = margin_l;
    let x1 = (width - margin_r).max(x0 + 1);
    (x0, x1)
}

fn sample_cols(x0: i32, x1: i32) -> Vec<i32> {
    let span = (x1 - x0).max(1);
    let count = SAMPLE_COLS.min(span as usize).max(1);
    if count == 1 {
        return vec![x0];
    }
    (0..count)
        .map(|i| x0 + ((i as i64) * ((span - 1) as i64) / ((count - 1) as i64)) as i32)
        .collect()
}

fn row_is_textured(bgra: &[u8], width: i32, y: i32, cols: &[i32]) -> bool {
    if cols.len() < 2 {
        return false;
    }
    let row_off = (y as usize) * (width as usize) * 4;
    let mut prev_luma = 0i32;
    let mut diff_sum = 0i32;
    let mut max_step = 0i32;
    for (i, &x) in cols.iter().enumerate() {
        let p = row_off + (x as usize) * 4;
        let luma = (bgra[p] as i32 + bgra[p + 1] as i32 * 2 + bgra[p + 2] as i32) >> 2;
        if i > 0 {
            let d = (luma - prev_luma).abs();
            diff_sum += d;
            if d > max_step {
                max_step = d;
            }
        }
        prev_luma = luma;
    }
    let avg = diff_sum / ((cols.len() - 1) as i32).max(1);
    avg >= 3 || max_step >= 18
}

fn row_matches_fraction(a: &[u8], b: &[u8], width: i32, y: i32, cols: &[i32], tol: i32) -> f32 {
    let row_off = (y as usize) * (width as usize) * 4;
    let mut matched = 0usize;
    for &x in cols {
        let p = row_off + (x as usize) * 4;
        let db = (a[p] as i32 - b[p] as i32).abs();
        let dg = (a[p + 1] as i32 - b[p + 1] as i32).abs();
        let dr = (a[p + 2] as i32 - b[p + 2] as i32).abs();
        if db <= tol && dg <= tol && dr <= tol {
            matched += 1;
        }
    }
    matched as f32 / cols.len().max(1) as f32
}

pub fn detect_sticky_bands(prev: &Frame, curr: &Frame) -> (i32, i32) {
    if prev.width != curr.width || prev.height != curr.height || prev.height < 64 {
        return (0, 0);
    }
    let (x0, x1) = sample_bounds(prev.width);
    let cols = sample_cols(x0, x1);
    let max_top = (prev.height / 3).min(260);
    let max_bot = (prev.height / 3).min(200);

    // Only count rows up to the last textured static row so flat page margins are never stripped.
    let mut last_top_textured = -1i32;
    let mut top_match_run = 0i32;
    for y in 0..max_top {
        if row_matches_fraction(&prev.bgra, &curr.bgra, prev.width, y, &cols, 5) >= 0.96 {
            top_match_run = y + 1;
            if row_is_textured(&prev.bgra, prev.width, y, &cols) {
                last_top_textured = y;
            }
        } else {
            break;
        }
    }
    let top_sticky = if last_top_textured >= 0 {
        (last_top_textured + 1).min(top_match_run)
    } else {
        0
    };

    let mut first_bot_textured = -1i32;
    let mut bot_match_run = 0i32;
    for off in 0..max_bot {
        let y = prev.height - 1 - off;
        if y <= top_sticky {
            break;
        }
        if row_matches_fraction(&prev.bgra, &curr.bgra, prev.width, y, &cols, 5) >= 0.96 {
            bot_match_run = off + 1;
            if row_is_textured(&prev.bgra, prev.width, y, &cols) {
                first_bot_textured = off;
            }
        } else {
            break;
        }
    }
    let bot_sticky = if first_bot_textured >= 0 {
        (first_bot_textured + 1).min(bot_match_run)
    } else {
        0
    };

    // If almost the entire frame is static, don't misclassify it as sticky chrome.
    if top_sticky + bot_sticky >= (prev.height * 2) / 3 {
        return (0, 0);
    }
    (top_sticky, bot_sticky)
}

fn band_mae(
    prev: &Frame,
    curr: &Frame,
    prev_y0: i32,
    curr_y0: i32,
    overlap: i32,
    cols: &[i32],
    row_step: i32,
) -> (f32, usize) {
    let w = prev.width as usize;
    let mut total_err = 0u64;
    let mut count = 0u64;
    let mut textured_rows = 0usize;
    let mut y = 0i32;
    while y < overlap {
        let py = prev_y0 + y;
        let cy = curr_y0 + y;
        let poff = (py as usize) * w * 4;
        let coff = (cy as usize) * w * 4;
        let mut prev_l = 0i32;
        let mut row_var = 0i32;
        for (i, &x) in cols.iter().enumerate() {
            let pp = poff + (x as usize) * 4;
            let cp = coff + (x as usize) * 4;
            let db = (prev.bgra[pp] as i32 - curr.bgra[cp] as i32).abs();
            let dg = (prev.bgra[pp + 1] as i32 - curr.bgra[cp + 1] as i32).abs();
            let dr = (prev.bgra[pp + 2] as i32 - curr.bgra[cp + 2] as i32).abs();
            total_err += (db + dg + dr) as u64;
            count += 3;
            let l = (prev.bgra[pp] as i32 + prev.bgra[pp + 1] as i32 * 2 + prev.bgra[pp + 2] as i32) >> 2;
            if i > 0 {
                row_var += (l - prev_l).abs();
            }
            prev_l = l;
        }
        if row_var >= ((cols.len() as i32 - 1).max(1)) * 3 {
            textured_rows += 1;
        }
        y += row_step;
    }
    if count == 0 {
        return (f32::INFINITY, 0);
    }
    (total_err as f32 / count as f32, textured_rows)
}

pub fn find_vertical_overlap(
    prev: &Frame,
    curr: &Frame,
    top_sticky: i32,
    bot_sticky: i32,
) -> OverlapResult {
    if prev.width != curr.width || prev.height != curr.height {
        return OverlapResult::NoMatch;
    }
    let interior_h = prev.height - top_sticky - bot_sticky;
    if interior_h < 40 {
        return OverlapResult::NoMatch;
    }
    let (x0, x1) = sample_bounds(prev.width);
    let cols = sample_cols(x0, x1);

    // 1. Check whether the scrollable interior barely changed (reached bottom / no scroll).
    let (same_mae, _) = band_mae(prev, curr, top_sticky, top_sticky, interior_h, &cols, 3);
    if same_mae <= 1.5 {
        return OverlapResult::SamePage;
    }

    let min_overlap = (interior_h / 7).clamp(28, 120).min(interior_h - 4);
    let max_dy = interior_h - min_overlap;
    let min_dy = 8.min(max_dy);
    if max_dy < min_dy {
        return OverlapResult::NoMatch;
    }

    let coarse_row_step = if interior_h > 420 { 3 } else { 2 };
    let mut best_dy = -1i32;
    let mut best_score = f32::INFINITY;
    let mut best_mae = f32::INFINITY;

    let mut dy = min_dy;
    while dy <= max_dy {
        let overlap = interior_h - dy;
        let (mae, textured) = band_mae(
            prev,
            curr,
            top_sticky + dy,
            top_sticky,
            overlap,
            &cols,
            coarse_row_step,
        );
        // Penalize untextured flat matches so huge blank bands never beat real content alignment.
        let tex_bonus = if textured >= 3 { 0.0 } else { 10.0 };
        let score = mae + tex_bonus;
        if score < best_score {
            best_score = score;
            best_dy = dy;
            best_mae = mae;
        }
        dy += 2;
    }

    if best_dy < 0 || best_mae > 18.0 {
        return OverlapResult::NoMatch;
    }

    // 2. Refine around best_dy at 1px precision.
    let lo = (best_dy - 4).max(min_dy);
    let hi = (best_dy + 4).min(max_dy);
    let mut fine_dy = best_dy;
    let mut fine_score = f32::INFINITY;
    let mut fine_mae = f32::INFINITY;
    for cand_dy in lo..=hi {
        let overlap = interior_h - cand_dy;
        let (mae, textured) = band_mae(prev, curr, top_sticky + cand_dy, top_sticky, overlap, &cols, 1);
        let tex_bonus = if textured >= 4 { 0.0 } else { 10.0 };
        let score = mae + tex_bonus;
        if score < fine_score {
            fine_score = score;
            fine_dy = cand_dy;
            fine_mae = mae;
        }
    }

    if fine_mae <= 7.5 {
        OverlapResult::Shifted {
            dy: fine_dy,
            overlap: interior_h - fine_dy,
            mae: fine_mae,
        }
    } else {
        OverlapResult::NoMatch
    }
}

pub fn is_scroll_active() -> bool {
    SCROLL_ACTIVE.load(Ordering::Acquire)
}

pub fn request_stop() {
    SCROLL_STOP.store(true, Ordering::Release);
}

pub fn take_finished_payload() -> Option<Result<SnapshotPayload, String>> {
    FINISHED_PAYLOAD.lock().ok().and_then(|mut g| g.take())
}

pub fn last_capture_capped() -> bool {
    LAST_CAPPED.load(Ordering::Acquire)
}

pub fn live_status() -> (i32, u32) {
    (
        SCROLL_LIVE_H.load(Ordering::Relaxed),
        SCROLL_LIVE_FRAMES.load(Ordering::Relaxed),
    )
}

// ---------------------------------------------------------------------------
// Win32 target & browser viewport detection (excludes browser tab/URL bar)
// ---------------------------------------------------------------------------

unsafe fn window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

unsafe fn visible_window_rect(hwnd: HWND) -> RECT {
    let mut r = RECT::default();
    let hr = DwmGetWindowAttribute(
        hwnd,
        DWMWA_EXTENDED_FRAME_BOUNDS,
        (&mut r as *mut RECT) as *mut c_void,
        std::mem::size_of::<RECT>() as u32,
    );
    if hr != 0 || r.right <= r.left || r.bottom <= r.top {
        GetWindowRect(hwnd, &mut r);
    }
    r
}

fn intersect_rect(a: RECT, b: RECT) -> Option<RECT> {
    let l = a.left.max(b.left);
    let t = a.top.max(b.top);
    let r = a.right.min(b.right);
    let bt = a.bottom.min(b.bottom);
    (r > l && bt > t).then_some(RECT::new(l, t, r, bt))
}

struct ChildSearch {
    frame_rect: RECT,
    best_rect: Option<RECT>,
    best_area: i64,
}

unsafe extern "system" fn enum_child_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let cls = window_class_name(hwnd);
    let is_web_content = cls == "Chrome_RenderWidgetHostHWND"
        || cls == "Internet Explorer_Server"
        || cls == "MozillaCompositorWindowClass";
    if !is_web_content {
        return 1;
    }
    let mut r = RECT::default();
    if GetWindowRect(hwnd, &mut r) == 0 {
        return 1;
    }
    let ctx = &mut *(lparam as *mut ChildSearch);
    if let Some(clipped) = intersect_rect(r, ctx.frame_rect) {
        let w = clipped.width();
        let h = clipped.height();
        if w >= MIN_TARGET_W && h >= MIN_TARGET_H {
            let area = (w as i64) * (h as i64);
            if area > ctx.best_area {
                ctx.best_area = area;
                ctx.best_rect = Some(clipped);
            }
        }
    }
    1
}

unsafe fn detect_viewport_rect(hwnd: HWND, frame_rect: RECT, vscreen: RECT) -> (RECT, bool) {
    let mut search = ChildSearch {
        frame_rect,
        best_rect: None,
        best_area: 0,
    };
    EnumChildWindows(hwnd, enum_child_proc, (&mut search as *mut ChildSearch) as LPARAM);
    if let Some(web_rc) = search.best_rect.and_then(|r| intersect_rect(r, vscreen)) {
        return (web_rc, true);
    }

    let mut cr = RECT::default();
    if GetClientRect(hwnd, &mut cr) != 0 && cr.right > cr.left && cr.bottom > cr.top {
        let mut tl = POINT { x: cr.left, y: cr.top };
        let mut br = POINT { x: cr.right, y: cr.bottom };
        ClientToScreen(hwnd, &mut tl);
        ClientToScreen(hwnd, &mut br);
        let client_screen = RECT::new(tl.x, tl.y, br.x, br.y);
        if let Some(clipped) = intersect_rect(client_screen, frame_rect)
            .and_then(|r| intersect_rect(r, vscreen))
        {
            if clipped.width() >= MIN_TARGET_W && clipped.height() >= MIN_TARGET_H {
                return (clipped, false);
            }
        }
    }
    let fallback = intersect_rect(frame_rect, vscreen).unwrap_or(frame_rect);
    (fallback, false)
}

struct TopEnumCtx {
    self_pid: u32,
    vscreen: RECT,
    targets: Vec<ScrollTarget>,
}

unsafe extern "system" fn enum_top_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
        return 1;
    }
    let ctx = &mut *(lparam as *mut TopEnumCtx);
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == ctx.self_pid {
        return 1;
    }
    let mut cloaked: u32 = 0;
    if DwmGetWindowAttribute(
        hwnd,
        DWMWA_CLOAKED,
        (&mut cloaked as *mut u32) as *mut c_void,
        std::mem::size_of::<u32>() as u32,
    ) == 0
        && cloaked != 0
    {
        return 1;
    }
    let cls = window_class_name(hwnd);
    if cls == "Shell_TrayWnd" || cls == "Shell_SecondaryTrayWnd" || cls == "Progman" || cls == "WorkerW" {
        return 1;
    }
    let frame = visible_window_rect(hwnd);
    let Some(clipped) = intersect_rect(frame, ctx.vscreen) else { return 1 };
    if clipped.width() < MIN_TARGET_W || clipped.height() < MIN_TARGET_H {
        return 1;
    }
    let (rect, is_web_viewport) = detect_viewport_rect(hwnd, clipped, ctx.vscreen);
    if rect.width() >= MIN_TARGET_W && rect.height() >= MIN_TARGET_H {
        ctx.targets.push(ScrollTarget { hwnd, rect, is_web_viewport });
    }
    1
}

fn enumerate_capture_targets() -> Vec<ScrollTarget> {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        let mut ctx = TopEnumCtx {
            self_pid: std::process::id(),
            vscreen: RECT::new(vx, vy, vx + vw, vy + vh),
            targets: Vec::new(),
        };
        EnumWindows(enum_top_proc, (&mut ctx as *mut TopEnumCtx) as LPARAM);
        ctx.targets
    }
}

fn capture_rect_bgra(r: RECT) -> Result<Frame, String> {
    let w = r.width();
    let h = r.height();
    if w <= 0 || h <= 0 {
        return Err("Invalid capture region".into());
    }
    // Primary exclusion uses SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE);
    // only hide/restore if affinity failed on an older Windows build and the overlay overlaps r.
    let mut hidden: Vec<HWND> = Vec::new();
    let mut maybe_hide = |aff_ok: &AtomicBool, hwnd_atom: &AtomicIsize, rc_lock: &Mutex<Option<RECT>>| {
        if !aff_ok.load(Ordering::Acquire) {
            let hwnd = hwnd_atom.load(Ordering::Acquire) as HWND;
            if hwnd != 0 {
                if let Some(wr) = rc_lock.lock().ok().and_then(|g| *g) {
                    if intersect_rect(wr, r).is_some() {
                        unsafe {
                            ShowWindow(hwnd, SW_HIDE);
                        }
                        hidden.push(hwnd);
                    }
                }
            }
        }
    };
    maybe_hide(&BAR_AFFINITY_OK, &BAR_HWND, &BAR_RECT);
    maybe_hide(&FRAME_AFFINITY_OK, &FRAME_HWND, &FRAME_RECT);
    if !hidden.is_empty() {
        std::thread::sleep(Duration::from_millis(4));
    }

    let res = unsafe {
        (|| {
            let screen_dc = GetDC(0);
            if screen_dc == 0 {
                return Err("GetDC(0) failed".into());
            }
            let mem_dc = CreateCompatibleDC(screen_dc);
            if mem_dc == 0 {
                ReleaseDC(0, screen_dc);
                return Err("CreateCompatibleDC failed".into());
            }
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w;
            bmi.bmiHeader.biHeight = -h;
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;
            let mut bits: *mut c_void = ptr::null_mut();
            let hbmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
            if hbmp == 0 || bits.is_null() {
                DeleteDC(mem_dc);
                ReleaseDC(0, screen_dc);
                return Err("CreateDIBSection failed".into());
            }
            let old = SelectObject(mem_dc, hbmp);
            let ok = BitBlt(mem_dc, 0, 0, w, h, screen_dc, r.left, r.top, SRCCOPY);
            SelectObject(mem_dc, old);
            let out = if ok != 0 {
                let bytes = (w as usize) * (h as usize) * 4;
                let src = std::slice::from_raw_parts(bits as *const u8, bytes);
                let mut bgra = vec![0u8; bytes];
                bgra.copy_from_slice(src);
                Ok(Frame { width: w, height: h, bgra })
            } else {
                Err("BitBlt failed during scroll capture".into())
            };
            DeleteObject(hbmp);
            DeleteDC(mem_dc);
            ReleaseDC(0, screen_dc);
            out
        })()
    };

    if !hidden.is_empty() && SCROLL_ACTIVE.load(Ordering::Acquire) {
        unsafe {
            for hwnd in hidden {
                if IsWindow(hwnd) != 0 {
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
            }
        }
    }
    res
}

unsafe fn send_wheel_delta(delta: i32) {
    let inp = INPUT {
        type_: INPUT_MOUSE,
        mi: MOUSEINPUT {
            dx: 0,
            dy: 0,
            mouseData: delta as u32,
            dwFlags: MOUSEEVENTF_WHEEL,
            time: 0,
            dwExtraInfo: 0,
        },
    };
    let _ = SendInput(1, &inp, std::mem::size_of::<INPUT>() as i32);
}

fn wait_for_esc_release(max_ms: u64) {
    let t0 = Instant::now();
    unsafe {
        while (GetAsyncKeyState(VK_ESCAPE as i32) as u16 & 0x8000) != 0
            && t0.elapsed().as_millis() < max_ms as u128
        {
            std::thread::sleep(Duration::from_millis(12));
        }
    }
}

fn poll_stop_or_esc() -> bool {
    if SCROLL_STOP.load(Ordering::Acquire) {
        return true;
    }
    unsafe {
        if (GetAsyncKeyState(VK_ESCAPE as i32) as u16 & 0x8000) != 0 {
            SCROLL_STOP.store(true, Ordering::Release);
            return true;
        }
    }
    false
}

fn sleep_check_stop(ms: u64) -> bool {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        if poll_stop_or_esc() {
            return true;
        }
        let rem = end.saturating_duration_since(Instant::now());
        std::thread::sleep(rem.min(Duration::from_millis(16)));
    }
    poll_stop_or_esc()
}

fn cursor_in_stop_bar() -> bool {
    let Some(bar_rc) = BAR_RECT.lock().ok().and_then(|g| *g) else {
        return false;
    };
    let mut pt = POINT::default();
    unsafe {
        if GetCursorPos(&mut pt) == 0 {
            return false;
        }
    }
    pt.x >= bar_rc.left && pt.x <= bar_rc.right && pt.y >= bar_rc.top && pt.y <= bar_rc.bottom
}

fn run_scroll_worker(target_hwnd: HWND, rect: RECT, scale: f32) {
    let main_hwnd = SCROLL_MAIN_HWND.load(Ordering::Acquire) as HWND;
    LAST_CAPPED.store(false, Ordering::Release);
    let res: Result<SnapshotPayload, String> = (|| {
        wait_for_esc_release(500);
        if poll_stop_or_esc() {
            return Err("Cancelled".into());
        }
        unsafe {
            if target_hwnd != 0 && IsWindow(target_hwnd) != 0 {
                let _ = SetForegroundWindow(target_hwnd);
            }
        }
        let scroll_pt = POINT {
            x: rect.left + rect.width() / 2,
            y: rect.top + rect.height() / 2,
        };
        unsafe {
            let _ = SetCursorPos(scroll_pt.x, scroll_pt.y);
        }
        if sleep_check_stop(120) {
            return Err("Cancelled".into());
        }

        let first = capture_rect_bgra(rect)?;
        let mut stitcher = ScrollStitcher::new(first);
        SCROLL_LIVE_H.store(stitcher.current_height(), Ordering::Relaxed);
        SCROLL_LIVE_FRAMES.store(1, Ordering::Relaxed);
        unsafe {
            if main_hwnd != 0 {
                PostMessageW(main_hwnd, WM_APP_SCROLL_STATUS, stitcher.current_height() as usize, 1);
            }
        }

        let initial_interval = ((rect.height() as f32 * 0.36) / 0.833)
            .round()
            .clamp(180.0, 620.0) as i32;
        let stale_steps = Arc::new(AtomicU32::new(0));
        let no_match_steps = Arc::new(AtomicU32::new(0));
        let wheel_step = Arc::new(AtomicI32::new(12));
        let capture_interval_units = Arc::new(AtomicI32::new(initial_interval));
        let stitch_done_capped = Arc::new(AtomicBool::new(false));

        let (tx, rx) = mpsc::sync_channel::<Frame>(6);
        let stitch_stale = Arc::clone(&stale_steps);
        let stitch_nomatch = Arc::clone(&no_match_steps);
        let stitch_wheel = Arc::clone(&wheel_step);
        let stitch_interval = Arc::clone(&capture_interval_units);
        let stitch_capped = Arc::clone(&stitch_done_capped);

        let stitch_handle = std::thread::Builder::new()
            .name("cishot-stitch".into())
            .spawn(move || {
                while let Ok(frame) = rx.recv() {
                    if stitcher.frames >= MAX_FRAMES || stitcher.capped {
                        if stitcher.capped {
                            stitch_capped.store(true, Ordering::Release);
                        }
                        continue;
                    }
                    match stitcher.push_frame(frame) {
                        OverlapResult::SamePage => {
                            stitch_stale.fetch_add(1, Ordering::AcqRel);
                        }
                        OverlapResult::NoMatch => {
                            stitch_nomatch.fetch_add(1, Ordering::AcqRel);
                            let cur_step = stitch_wheel.load(Ordering::Acquire);
                            stitch_wheel.store((cur_step - 3).max(6), Ordering::Release);
                            let cur_iv = stitch_interval.load(Ordering::Acquire);
                            stitch_interval.store((cur_iv / 2).max(140), Ordering::Release);
                        }
                        OverlapResult::Shifted { dy, .. } => {
                            stitch_stale.store(0, Ordering::Release);
                            stitch_nomatch.store(0, Ordering::Release);
                            let interior = (stitcher.frame_h - stitcher.top_sticky - stitcher.bot_sticky)
                                .max(120);
                            if dy > 16 {
                                let cur_iv = stitch_interval.load(Ordering::Acquire);
                                let target_dy = (interior as f32) * 0.35;
                                let ratio = (target_dy / dy as f32).clamp(0.75, 1.35);
                                let next_iv = ((cur_iv as f32) * ratio)
                                    .round()
                                    .clamp(140.0, 620.0) as i32;
                                stitch_interval.store(next_iv, Ordering::Release);
                            }
                            let cur_step = stitch_wheel.load(Ordering::Acquire);
                            if dy > (interior * 55) / 100 {
                                stitch_wheel.store((cur_step - 2).max(6), Ordering::Release);
                            } else if dy < (interior * 12) / 100 {
                                stitch_wheel.store((cur_step + 1).min(20), Ordering::Release);
                            }
                            let h = stitcher.current_height();
                            let f = stitcher.frames as u32;
                            SCROLL_LIVE_H.store(h, Ordering::Relaxed);
                            SCROLL_LIVE_FRAMES.store(f, Ordering::Relaxed);
                            unsafe {
                                if main_hwnd != 0 {
                                    PostMessageW(
                                        main_hwnd,
                                        WM_APP_SCROLL_STATUS,
                                        h as usize,
                                        f as isize,
                                    );
                                }
                            }
                        }
                    }
                    if stitcher.capped {
                        stitch_capped.store(true, Ordering::Release);
                    }
                }
                let capped = stitcher.capped;
                let (bgra, width, height) = stitcher.finish();
                (bgra, width, height, capped)
            })
            .map_err(|e| format!("Failed to start stitch worker: {e}"))?;

        let _timer_guard = TimerPeriodGuard::new();
        let tick_dur = Duration::from_millis(16);
        let mut next_tick = Instant::now();
        let mut tick_idx: u32 = 0;
        let mut accum_units: i32 = 0;

        loop {
            if poll_stop_or_esc() {
                break;
            }
            if stale_steps.load(Ordering::Acquire) >= MAX_STALE_STEPS
                || no_match_steps.load(Ordering::Acquire) >= MAX_NO_MATCH_STEPS
                || (SCROLL_LIVE_FRAMES.load(Ordering::Relaxed) as usize) >= MAX_FRAMES
                || stitch_done_capped.load(Ordering::Acquire)
            {
                break;
            }

            // Pause scrolling while hovering Stop so the button stays easy to click.
            if !cursor_in_stop_bar() {
                let mut cur = POINT::default();
                unsafe {
                    if GetCursorPos(&mut cur) != 0
                        && (cur.x < rect.left
                            || cur.x >= rect.right
                            || cur.y < rect.top
                            || cur.y >= rect.bottom)
                    {
                        let _ = SetCursorPos(scroll_pt.x, scroll_pt.y);
                    }
                }

                let target_step = wheel_step.load(Ordering::Acquire).clamp(6, 20);
                // Smooth ease-in ramp over the first ~14 ticks (4 -> target_step).
                let step = if tick_idx < 14 {
                    let t = (tick_idx as f32) / 14.0;
                    let eased = t * t * (3.0 - 2.0 * t);
                    (4.0 + (target_step - 4) as f32 * eased).round() as i32
                } else {
                    target_step
                };
                tick_idx = tick_idx.saturating_add(1);

                unsafe {
                    send_wheel_delta(-step);
                }
                accum_units += step;

                let iv = capture_interval_units.load(Ordering::Acquire).max(140);
                if accum_units >= iv {
                    match capture_rect_bgra(rect) {
                        Ok(frame) => match tx.try_send(frame) {
                            Ok(()) => {
                                accum_units = 0;
                            }
                            Err(mpsc::TrySendError::Full(_)) => {
                                accum_units = iv / 2;
                            }
                            Err(mpsc::TrySendError::Disconnected(_)) => {
                                break;
                            }
                        },
                        Err(_) => {
                            break;
                        }
                    }
                }
            }

            next_tick += tick_dur;
            let now = Instant::now();
            if next_tick > now {
                std::thread::sleep(next_tick - now);
            } else if now.duration_since(next_tick) > Duration::from_millis(48) {
                // Avoid firing catch-up wheel bursts after a slow capture.
                next_tick = now;
            }
        }

        // Wait once at the end so final smooth-scroll rows settle crisply before finishing.
        if !stitch_done_capped.load(Ordering::Acquire)
            && (SCROLL_LIVE_FRAMES.load(Ordering::Relaxed) as usize) < MAX_FRAMES
        {
            let _ = sleep_check_stop(90);
            if let Ok(final_frame) = capture_rect_bgra(rect) {
                let _ = tx.send(final_frame);
            }
        }
        drop(tx);

        let (bgra, width, height, capped) = stitch_handle
            .join()
            .map_err(|_| "Stitch worker panicked".to_string())?;
        LAST_CAPPED.store(capped, Ordering::Release);
        Ok(SnapshotPayload {
            bgra,
            width,
            height,
            scale,
            comment_count: 0,
            anchor_pt: POINT { x: rect.left, y: rect.top },
        })
    })();

    if let Ok(mut slot) = FINISHED_PAYLOAD.lock() {
        *slot = Some(res);
    }
    unsafe {
        if main_hwnd != 0 {
            PostMessageW(main_hwnd, WM_APP_SCROLL_DONE, 0, 0);
        }
    }
}

// ---------------------------------------------------------------------------
// Floating Control Bar (Stop + Esc + live animation) & outer highlight frame
// ---------------------------------------------------------------------------

struct BarState {
    hwnd: HWND,
    frame_hwnd: HWND,
    scale: f32,
    pw: i32,
    ph: i32,
    hover_stop: bool,
    tracking_leave: bool,
    tick: u32,
    height_px: i32,
    frames: u32,
}

thread_local! {
    static BAR_STATE: RefCell<Option<BarState>> = const { RefCell::new(None) };
    static PICKER_STATE: RefCell<Option<PickerState>> = const { RefCell::new(None) };
    static SCROLL_CALLBACK_DONE: Cell<Option<fn()>> = const { Cell::new(None) };
}

fn compute_bar_pos(work: RECT, pw: i32, ph: i32, scale: f32) -> (i32, i32) {
    let margin_x = (12.0 * scale).round() as i32;
    let bottom_gap = (16.0 * scale).round() as i32;
    let bx = (work.left + (work.width() - pw) / 2)
        .clamp(work.left + margin_x, (work.right - pw - margin_x).max(work.left + margin_x));
    let by = (work.bottom - ph - bottom_gap)
        .clamp(work.top + 8, (work.bottom - ph - 8).max(work.top + 8));
    (bx, by)
}

fn bar_content_center_y() -> f32 {
    let ch = BAR_H - BAR_PAD * 2.0;
    BAR_PAD + (ch - 6.0) * 0.5
}

fn bar_stop_rect_logical() -> (f32, f32, f32, f32) {
    (BAR_BTN_X, bar_content_center_y() - BAR_BTN_H * 0.5, BAR_BTN_W, BAR_BTN_H)
}

unsafe fn paint_scroll_bar_surface(
    g: *mut GpGraphics,
    scale: f32,
    height_px: i32,
    frames: u32,
    hover_stop: bool,
    phase: f32,
) {
    GdipSetSmoothingMode(g, SmoothingModeHighQuality);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);
    GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);

    let w = BAR_W * scale;
    let h = BAR_H * scale;
    let pad = BAR_PAD * scale;
    let cw = w - pad * 2.0;
    let ch = h - pad * 2.0;
    let r = (12.0 * scale).max(6.0);

    fill_round(g, pad - 1.0, pad + 2.5 * scale, cw + 2.0, ch, r + 1.0, 0x52_000000);
    fill_round(g, pad, pad, cw, ch, r, COL_SURFACE_SOLID);
    stroke_round(g, RectF::new(pad, pad, cw, ch), r, COL_BORDER, (1.0 * scale).max(1.0));

    // Animated bottom shimmer track
    let track_x = pad + 14.0 * scale;
    let track_y = pad + ch - 6.0 * scale;
    let track_w = cw - 28.0 * scale;
    let track_h = (3.0 * scale).max(2.5);
    fill_round(g, track_x, track_y, track_w, track_h, track_h * 0.5, 0xFF_23232F);
    let seg_w = track_w * 0.28;
    let seg_x = track_x + (track_w - seg_w) * (0.5 + 0.5 * (phase * std::f32::consts::TAU).sin());
    fill_round(g, seg_x, track_y, seg_w, track_h, track_h * 0.5, COL_ACCENT);

    // Pulsing recording dot
    let pulse = 0.5 + 0.5 * (phase * std::f32::consts::TAU * 1.5).sin();
    let dot_r = (4.0 + pulse * 1.1) * scale;
    let dot_cx = pad + 19.0 * scale;
    let dot_cy = bar_content_center_y() * scale;
    fill_round(
        g,
        dot_cx - dot_r * 1.65,
        dot_cy - dot_r * 1.65,
        dot_r * 3.3,
        dot_r * 3.3,
        dot_r * 1.65,
        ((0x32 + (pulse * 0x42 as f32) as u32) << 24) | 0x3B82F6,
    );
    fill_round(g, dot_cx - dot_r, dot_cy - dot_r, dot_r * 2.0, dot_r * 2.0, dot_r, COL_ACCENT_SOFT);

    let (fam_status, font_status) = create_geist_font(13.5 * scale, true);
    let (fam_btn, font_btn) = create_geist_font(12.5 * scale, true);
    let (fam_key, font_key) = create_geist_font(11.5 * scale, false);
    let fmt_near = create_typographic_format();
    let fmt_center = create_typographic_format();
    if !fmt_near.is_null() {
        let _ = GdipSetStringFormatLineAlign(fmt_near, StringAlignmentCenter);
    }
    if !fmt_center.is_null() {
        let _ = GdipSetStringFormatAlign(fmt_center, StringAlignmentCenter);
        let _ = GdipSetStringFormatLineAlign(fmt_center, StringAlignmentCenter);
    }
    let mut br_pri: *mut GpBrush = ptr::null_mut();
    let mut br_mut: *mut GpBrush = ptr::null_mut();
    let mut br_ink: *mut GpBrush = ptr::null_mut();
    let _ = GdipCreateSolidFill(COL_INK_PRIMARY, &mut br_pri);
    let _ = GdipCreateSolidFill(COL_INK_MUTED, &mut br_mut);
    let _ = GdipCreateSolidFill(COL_PRIMARY_BTN_INK, &mut br_ink);

    let label = if height_px > 0 {
        format!(
            "Long screenshot…  {} px · {} {}",
            height_px,
            frames,
            if frames == 1 { "frame" } else { "frames" }
        )
    } else {
        "Starting long screenshot…".to_string()
    };
    if !font_status.is_null() && !fmt_near.is_null() && !br_pri.is_null() {
        let wl = wide(&label);
        let lx = pad + 34.0 * scale;
        let lw = (BAR_BTN_X * scale - lx - 10.0 * scale).max(64.0 * scale);
        let rc = RectF::new(lx, pad, lw, ch - 6.0 * scale);
        GdipDrawString(g, wl.as_ptr(), wl.len() as i32 - 1, font_status, &rc, fmt_near, br_pri);
    }

    // Stop button (white pill with red square stop glyph + bold "Stop")
    let (bx, by, bw, bh) = bar_stop_rect_logical();
    let btn_rc = RectF::new(bx * scale, by * scale, bw * scale, bh * scale);
    fill_round(
        g,
        btn_rc.x,
        btn_rc.y,
        btn_rc.width,
        btn_rc.height,
        (7.0 * scale).max(4.0),
        if hover_stop { COL_PRIMARY_BTN_HOVER } else { COL_PRIMARY_BTN },
    );
    let stop_lbl = wide("Stop");
    let mut text_w = 29.0 * scale;
    if !font_btn.is_null() && !fmt_near.is_null() {
        let mut bbox = RectF::new(0.0, 0.0, 0.0, 0.0);
        let layout = RectF::new(0.0, 0.0, btn_rc.width, btn_rc.height);
        if GdipMeasureString(
            g,
            stop_lbl.as_ptr(),
            stop_lbl.len() as i32 - 1,
            font_btn,
            &layout,
            fmt_near,
            &mut bbox,
            ptr::null_mut(),
            ptr::null_mut(),
        ) == 0
            && bbox.width > 0.0
        {
            text_w = bbox.width;
        }
    }
    let sq_sz = 8.5 * scale;
    let sq_gap = 7.0 * scale;
    let sq_x = btn_rc.x + (btn_rc.width - (sq_sz + sq_gap + text_w)) * 0.5;
    let sq_y = btn_rc.y + (btn_rc.height - sq_sz) * 0.5;
    fill_round(g, sq_x, sq_y, sq_sz, sq_sz, (2.0 * scale).max(1.0), 0xFF_EF4444);
    if !font_btn.is_null() && !fmt_near.is_null() && !br_ink.is_null() {
        let text_rc = RectF::new(sq_x + sq_sz + sq_gap, btn_rc.y, text_w + 4.0 * scale, btn_rc.height);
        GdipDrawString(
            g,
            stop_lbl.as_ptr(),
            stop_lbl.len() as i32 - 1,
            font_btn,
            &text_rc,
            fmt_near,
            br_ink,
        );
    }

    // Esc keycap hint (38×26 logical)
    let ex = (BAR_BTN_X + BAR_BTN_W + 8.0) * scale;
    let eh = 26.0 * scale;
    let ey = (bar_content_center_y() - 13.0) * scale;
    let ew = 38.0 * scale;
    fill_round(g, ex, ey, ew, eh, (5.0 * scale).max(3.0), COL_KEYCAP);
    stroke_round(
        g,
        RectF::new(ex, ey, ew, eh),
        (5.0 * scale).max(3.0),
        COL_BORDER_KEYCAP,
        (1.0 * scale).max(1.0),
    );
    if !font_key.is_null() && !fmt_center.is_null() && !br_mut.is_null() {
        let wl = wide("Esc");
        GdipDrawString(
            g,
            wl.as_ptr(),
            wl.len() as i32 - 1,
            font_key,
            &RectF::new(ex, ey, ew, eh),
            fmt_center,
            br_mut,
        );
    }

    if !br_ink.is_null() { GdipDeleteBrush(br_ink); }
    if !br_mut.is_null() { GdipDeleteBrush(br_mut); }
    if !br_pri.is_null() { GdipDeleteBrush(br_pri); }
    if !fmt_center.is_null() { GdipDeleteStringFormat(fmt_center); }
    if !fmt_near.is_null() { GdipDeleteStringFormat(fmt_near); }
    if !font_key.is_null() { GdipDeleteFont(font_key); }
    if !font_btn.is_null() { GdipDeleteFont(font_btn); }
    if !font_status.is_null() { GdipDeleteFont(font_status); }
    if !fam_key.is_null() { GdipDeleteFontFamily(fam_key); }
    if !fam_btn.is_null() { GdipDeleteFontFamily(fam_btn); }
    if !fam_status.is_null() { GdipDeleteFontFamily(fam_status); }
}

unsafe fn update_bar_visual(st: &BarState) {
    let mut bgra = vec![0u8; (st.pw * st.ph * 4) as usize];
    let mut bmp: *mut GpBitmap = ptr::null_mut();
    if GdipCreateBitmapFromScan0(st.pw, st.ph, st.pw * 4, PixelFormat32bppARGB, bgra.as_mut_ptr(), &mut bmp) != 0
        || bmp.is_null()
    {
        return;
    }
    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipGetImageGraphicsContext(bmp, &mut g) == 0 && !g.is_null() {
        let phase = (st.tick as f32) * 0.018;
        paint_scroll_bar_surface(g, st.scale, st.height_px, st.frames, st.hover_stop, phase);
        GdipDeleteGraphics(g);
    }
    GdipDisposeImage(bmp);

    let screen_dc = GetDC(0);
    let mem_dc = CreateCompatibleDC(screen_dc);
    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = st.pw;
    bmi.bmiHeader.biHeight = -st.ph;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut c_void = ptr::null_mut();
    let hbmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
    if hbmp != 0 && !bits.is_null() {
        ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
        let old = SelectObject(mem_dc, hbmp);
        let sz = SIZE { cx: st.pw, cy: st.ph };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA,
        };
        let _ = UpdateLayeredWindow(st.hwnd, screen_dc, ptr::null(), &sz, mem_dc, &src_pt, 0, &blend, ULW_ALPHA);
        SelectObject(mem_dc, old);
        DeleteObject(hbmp);
    }
    DeleteDC(mem_dc);
    ReleaseDC(0, screen_dc);
}

unsafe fn show_outer_frame(hinst: HINSTANCE, rect: RECT) -> HWND {
    let pad = 4i32;
    let fx = rect.left - pad;
    let fy = rect.top - pad;
    let fw = rect.width() + pad * 2;
    let fh = rect.height() + pad * 2;
    let cname = wide(FRAME_CLASS);
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE,
        cname.as_ptr(),
        ptr::null(),
        WS_POPUP,
        fx,
        fy,
        fw,
        fh,
        0,
        0,
        hinst,
        ptr::null_mut(),
    );
    if hwnd == 0 {
        return 0;
    }
    let aff_ok = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0;
    FRAME_HWND.store(hwnd, Ordering::Release);
    FRAME_AFFINITY_OK.store(aff_ok, Ordering::Release);
    if let Ok(mut g) = FRAME_RECT.lock() {
        *g = Some(RECT::new(fx, fy, fx + fw, fy + fh));
    }
    let mut bgra = vec![0u8; (fw * fh * 4) as usize];
    let mut bmp: *mut GpBitmap = ptr::null_mut();
    if GdipCreateBitmapFromScan0(fw, fh, fw * 4, PixelFormat32bppARGB, bgra.as_mut_ptr(), &mut bmp) == 0
        && !bmp.is_null()
    {
        let mut g: *mut GpGraphics = ptr::null_mut();
        if GdipGetImageGraphicsContext(bmp, &mut g) == 0 && !g.is_null() {
            GdipSetSmoothingMode(g, SmoothingModeHighQuality);
            stroke_round(
                g,
                RectF::new(1.0, 1.0, fw as f32 - 2.0, fh as f32 - 2.0),
                4.0,
                0xE6_3B82F6,
                2.0,
            );
            GdipDeleteGraphics(g);
        }
        GdipDisposeImage(bmp);
    }
    let screen_dc = GetDC(0);
    let mem_dc = CreateCompatibleDC(screen_dc);
    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = fw;
    bmi.bmiHeader.biHeight = -fh;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut c_void = ptr::null_mut();
    let hbmp = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
    if hbmp != 0 && !bits.is_null() {
        ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());
        let old = SelectObject(mem_dc, hbmp);
        let dst_pt = POINT { x: fx, y: fy };
        let sz = SIZE { cx: fw, cy: fh };
        let src_pt = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA,
        };
        let _ = UpdateLayeredWindow(hwnd, screen_dc, &dst_pt, &sz, mem_dc, &src_pt, 0, &blend, ULW_ALPHA);
        SelectObject(mem_dc, old);
        DeleteObject(hbmp);
    }
    DeleteDC(mem_dc);
    ReleaseDC(0, screen_dc);
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    hwnd
}

unsafe fn show_control_bar(hinst: HINSTANCE, target_rect: RECT, initial_scale: f32) -> f32 {
    let mut scale = initial_scale;
    let mut pw = (BAR_W * scale).round() as i32;
    let mut ph = (BAR_H * scale).round() as i32;

    let pt_center = POINT {
        x: target_rect.left + target_rect.width() / 2,
        y: target_rect.top + target_rect.height() / 2,
    };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT::default(),
        rcWork: RECT::default(),
        dwFlags: 0,
    };
    let mon = MonitorFromPoint(pt_center, MONITOR_DEFAULTTONEAREST);
    let work = if GetMonitorInfoW(mon, &mut mi) != 0 {
        mi.rcWork
    } else {
        target_rect
    };

    let (mut bx, mut by) = compute_bar_pos(work, pw, ph, scale);

    let frame_hwnd = show_outer_frame(hinst, target_rect);
    let cname = wide(BAR_CLASS);
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
        cname.as_ptr(),
        ptr::null(),
        WS_POPUP,
        bx,
        by,
        pw,
        ph,
        0,
        0,
        hinst,
        ptr::null_mut(),
    );
    if hwnd == 0 {
        if frame_hwnd != 0 {
            FRAME_HWND.store(0, Ordering::Release);
            FRAME_AFFINITY_OK.store(false, Ordering::Release);
            if let Ok(mut g) = FRAME_RECT.lock() {
                *g = None;
            }
            DestroyWindow(frame_hwnd);
        }
        return scale;
    }
    let aff_ok = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) != 0;
    BAR_HWND.store(hwnd, Ordering::Release);
    BAR_AFFINITY_OK.store(aff_ok, Ordering::Release);

    // Resolve actual monitor DPI after placement so mixed-DPI monitors render and save accurately.
    let actual_dpi = GetDpiForWindow(hwnd).max(96);
    let actual_scale = (actual_dpi as f32) / 96.0;
    if (actual_scale - scale).abs() > 0.001 {
        scale = actual_scale;
        pw = (BAR_W * scale).round() as i32;
        ph = (BAR_H * scale).round() as i32;
        let pos = compute_bar_pos(work, pw, ph, scale);
        bx = pos.0;
        by = pos.1;
        SetWindowPos(hwnd, HWND_TOPMOST, bx, by, pw, ph, SWP_NOACTIVATE);
    }

    if let Ok(mut g) = BAR_RECT.lock() {
        *g = Some(RECT::new(bx, by, bx + pw, by + ph));
    }
    let st = BarState {
        hwnd,
        frame_hwnd,
        scale,
        pw,
        ph,
        hover_stop: false,
        tracking_leave: false,
        tick: 0,
        height_px: target_rect.height(),
        frames: 1,
    };
    update_bar_visual(&st);
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    SetTimer(hwnd, TIMER_BAR_ANIM, 16, ptr::null());
    BAR_STATE.with(|s| *s.borrow_mut() = Some(st));
    scale
}

pub fn update_status_bar(height_px: i32, frames: u32) {
    BAR_STATE.with(|s| {
        if let Ok(mut b) = s.try_borrow_mut() {
            if let Some(st) = b.as_mut() {
                st.height_px = height_px;
                st.frames = frames;
                unsafe { update_bar_visual(st); }
            }
        }
    });
}

pub fn finish_session_ui() {
    SCROLL_ACTIVE.store(false, Ordering::Release);
    SCROLL_STOP.store(false, Ordering::Release);
    BAR_HWND.store(0, Ordering::Release);
    FRAME_HWND.store(0, Ordering::Release);
    BAR_AFFINITY_OK.store(false, Ordering::Release);
    FRAME_AFFINITY_OK.store(false, Ordering::Release);
    if let Ok(mut g) = BAR_RECT.lock() {
        *g = None;
    }
    if let Ok(mut g) = FRAME_RECT.lock() {
        *g = None;
    }
    let taken = BAR_STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut b| b.take()));
    if let Some(st) = taken {
        unsafe {
            KillTimer(st.hwnd, TIMER_BAR_ANIM);
            DestroyWindow(st.hwnd);
            if st.frame_hwnd != 0 {
                DestroyWindow(st.frame_hwnd);
            }
        }
    }
}

unsafe extern "system" fn bar_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wparam == TIMER_BAR_ANIM => {
            if !SCROLL_ACTIVE.load(Ordering::Acquire) || IsWindow(hwnd) == 0 {
                return 0;
            }
            BAR_STATE.with(|s| {
                if let Ok(mut b) = s.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        if st.hwnd != hwnd {
                            return;
                        }
                        st.tick = st.tick.wrapping_add(1);
                        let (lh, lf) = live_status();
                        if lh > 0 {
                            st.height_px = lh;
                            st.frames = lf;
                        }
                        update_bar_visual(st);
                    }
                }
            });
            0
        }
        WM_SETCURSOR => {
            let hand = BAR_STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|b| b.as_ref().filter(|st| st.hwnd == hwnd).map(|st| st.hover_stop))
                    .unwrap_or(false)
            });
            SetCursor(LoadCursorW(0, if hand { IDC_HAND } else { IDC_ARROW }));
            1
        }
        WM_MOUSEMOVE => {
            let x = (lparam & 0xFFFF) as i16 as f32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as f32;
            BAR_STATE.with(|s| {
                if let Ok(mut b) = s.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        if st.hwnd != hwnd || !SCROLL_ACTIVE.load(Ordering::Acquire) {
                            return;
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
                        let (bx, by, bw, bh) = bar_stop_rect_logical();
                        let lx = x / st.scale;
                        let ly = y / st.scale;
                        let hov = lx >= bx && lx <= bx + bw && ly >= by && ly <= by + bh;
                        if hov != st.hover_stop {
                            st.hover_stop = hov;
                            update_bar_visual(st);
                        }
                    }
                }
            });
            0
        }
        WM_MOUSELEAVE => {
            BAR_STATE.with(|s| {
                if let Ok(mut b) = s.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        if st.hwnd != hwnd {
                            return;
                        }
                        st.tracking_leave = false;
                        if st.hover_stop && SCROLL_ACTIVE.load(Ordering::Acquire) {
                            st.hover_stop = false;
                            update_bar_visual(st);
                        }
                    }
                }
            });
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lparam & 0xFFFF) as i16 as f32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as f32;
            let hit_stop = BAR_STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|b| {
                        let st = b.as_ref().filter(|st| st.hwnd == hwnd)?;
                        let (bx, by, bw, bh) = bar_stop_rect_logical();
                        let lx = x / st.scale;
                        let ly = y / st.scale;
                        Some(lx >= bx && lx <= bx + bw && ly >= by && ly <= by + bh)
                    })
                    .unwrap_or(false)
            });
            if hit_stop {
                request_stop();
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

// ---------------------------------------------------------------------------
// Picker Overlay (click highlighted web page/window OR drag custom area)
// ---------------------------------------------------------------------------

struct PickerState {
    hwnd: HWND,
    hinst: HINSTANCE,
    capture: DesktopCapture,
    targets: Vec<ScrollTarget>,
    hover_idx: Option<usize>,
    dragging: bool,
    drag_start: (i32, i32),
    drag_cur: (i32, i32),
    bb_dc: HDC,
    bb_bmp: HBITMAP,
    bb_old: HGDIOBJ,
    src_dc: HDC,
    src_old: HGDIOBJ,
    scale: f32,
}

fn find_target_at(targets: &[ScrollTarget], screen_x: i32, screen_y: i32) -> Option<usize> {
    targets.iter().position(|t| {
        screen_x >= t.rect.left
            && screen_x < t.rect.right
            && screen_y >= t.rect.top
            && screen_y < t.rect.bottom
    })
}

fn norm_rect(a: (i32, i32), b: (i32, i32)) -> RECT {
    RECT::new(a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1))
}

unsafe fn paint_picker(st: &PickerState, hdc: HDC) {
    let vw = st.capture.width;
    let vh = st.capture.height;
    let vx = st.capture.vx;
    let vy = st.capture.vy;

    BitBlt(st.bb_dc, 0, 0, vw, vh, st.src_dc, 0, 0, SRCCOPY);

    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipCreateFromHDC(st.bb_dc, &mut g) == 0 && !g.is_null() {
        GdipSetSmoothingMode(g, SmoothingModeHighQuality);
        GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);

        let sel_info: Option<(RECT, &str)> = if st.dragging {
            let local = norm_rect(st.drag_start, st.drag_cur);
            if local.width() >= 8 && local.height() >= 8 {
                Some((local, "Custom area"))
            } else {
                None
            }
        } else {
            st.hover_idx.map(|i| {
                let t = st.targets[i];
                let local = RECT::new(t.rect.left - vx, t.rect.top - vy, t.rect.right - vx, t.rect.bottom - vy);
                let tag = if t.is_web_viewport { "Web page" } else { "Window" };
                (local, tag)
            })
        };

        let mut scrim: *mut GpBrush = ptr::null_mut();
        let _ = GdipCreateSolidFill(0x78_0B0B0F, &mut scrim);
        if !scrim.is_null() {
            if let Some((sr, _)) = sel_info {
                let l = sr.left.clamp(0, vw) as f32;
                let t = sr.top.clamp(0, vh) as f32;
                let r = sr.right.clamp(0, vw) as f32;
                let b = sr.bottom.clamp(0, vh) as f32;
                if t > 0.0 { GdipFillRectangle(g, scrim, 0.0, 0.0, vw as f32, t); }
                if b < vh as f32 { GdipFillRectangle(g, scrim, 0.0, b, vw as f32, vh as f32 - b); }
                if l > 0.0 { GdipFillRectangle(g, scrim, 0.0, t, l, b - t); }
                if r < vw as f32 { GdipFillRectangle(g, scrim, r, t, vw as f32 - r, b - t); }
            } else {
                GdipFillRectangle(g, scrim, 0.0, 0.0, vw as f32, vh as f32);
            }
            GdipDeleteBrush(scrim);
        }

        let (fam_bold, font_bold) = create_geist_font(12.5 * st.scale, true);
        let fmt_center = create_typographic_format();
        if !fmt_center.is_null() {
            let _ = GdipSetStringFormatAlign(fmt_center, StringAlignmentCenter);
            let _ = GdipSetStringFormatLineAlign(fmt_center, StringAlignmentCenter);
        }
        let mut br_pri: *mut GpBrush = ptr::null_mut();
        let mut br_sub: *mut GpBrush = ptr::null_mut();
        let _ = GdipCreateSolidFill(COL_INK_PRIMARY, &mut br_pri);
        let _ = GdipCreateSolidFill(COL_INK_SECONDARY, &mut br_sub);

        if let Some((sr, tag)) = sel_info {
            let rc = RectF::new(
                sr.left as f32,
                sr.top as f32,
                sr.width() as f32,
                sr.height() as f32,
            );
            stroke_round(g, rc, 2.0, COL_ACCENT, (2.5 * st.scale).max(2.0));

            let badge = format!("{} × {}  ·  {}", sr.width(), sr.height(), tag);
            let bw = (badge.chars().count() as f32 * 7.6 + 22.0) * st.scale;
            let bh = 26.0 * st.scale;
            let bx = (sr.left as f32 + 10.0 * st.scale).clamp(8.0, (vw as f32 - bw - 8.0).max(8.0));
            let by = if sr.top as f32 - bh - 8.0 >= 8.0 {
                sr.top as f32 - bh - 8.0
            } else {
                sr.top as f32 + 10.0 * st.scale
            };
            fill_round(g, bx, by, bw, bh, 6.0 * st.scale, COL_SURFACE);
            stroke_round(g, RectF::new(bx, by, bw, bh), 6.0 * st.scale, COL_BORDER, 1.0);
            if !font_bold.is_null() && !fmt_center.is_null() && !br_pri.is_null() {
                let wl = wide(&badge);
                GdipDrawString(
                    g,
                    wl.as_ptr(),
                    wl.len() as i32 - 1,
                    font_bold,
                    &RectF::new(bx, by, bw, bh),
                    fmt_center,
                    br_pri,
                );
            }
        }

        // Top-center instruction pill
        let msg = "Click a web page or window  ·  Drag to select area  ·  Esc cancels";
        let mw = 470.0 * st.scale;
        let mh = 34.0 * st.scale;
        let mon_pt = POINT { x: 0, y: 0 };
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT::default(),
            rcWork: RECT::default(),
            dwFlags: 0,
        };
        let mon_rect = if GetMonitorInfoW(MonitorFromPoint(mon_pt, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
            RECT::new(mi.rcMonitor.left - vx, mi.rcMonitor.top - vy, mi.rcMonitor.right - vx, mi.rcMonitor.bottom - vy)
        } else {
            RECT::new(0, 0, vw, vh)
        };
        let mx = (mon_rect.left as f32 + (mon_rect.width() as f32 - mw) * 0.5).max(8.0);
        let my = (mon_rect.top as f32 + 20.0 * st.scale).max(8.0);
        fill_round(g, mx, my, mw, mh, 9.0 * st.scale, COL_SURFACE_SOLID);
        stroke_round(g, RectF::new(mx, my, mw, mh), 9.0 * st.scale, COL_BORDER, 1.0);
        if !font_bold.is_null() && !fmt_center.is_null() && !br_sub.is_null() {
            let wl = wide(msg);
            GdipDrawString(
                g,
                wl.as_ptr(),
                wl.len() as i32 - 1,
                font_bold,
                &RectF::new(mx, my, mw, mh),
                fmt_center,
                br_sub,
            );
        }

        if !br_sub.is_null() { GdipDeleteBrush(br_sub); }
        if !br_pri.is_null() { GdipDeleteBrush(br_pri); }
        if !fmt_center.is_null() { GdipDeleteStringFormat(fmt_center); }
        if !font_bold.is_null() { GdipDeleteFont(font_bold); }
        if !fam_bold.is_null() { GdipDeleteFontFamily(fam_bold); }
        GdipDeleteGraphics(g);
    }

    BitBlt(hdc, 0, 0, vw, vh, st.bb_dc, 0, 0, SRCCOPY);
}

unsafe fn close_picker() -> Option<(HINSTANCE, f32)> {
    let taken = PICKER_STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut b| b.take()));
    let st = taken?;
    if st.src_dc != 0 {
        if st.src_old != 0 { SelectObject(st.src_dc, st.src_old); }
        DeleteDC(st.src_dc);
    }
    if st.bb_dc != 0 {
        if st.bb_old != 0 { SelectObject(st.bb_dc, st.bb_old); }
        if st.bb_bmp != 0 { DeleteObject(st.bb_bmp); }
        DeleteDC(st.bb_dc);
    }
    ShowWindow(st.hwnd, SW_HIDE);
    DestroyWindow(st.hwnd);
    Some((st.hinst, st.scale))
}

unsafe fn cancel_picker() {
    let _ = close_picker();
    SCROLL_ACTIVE.store(false, Ordering::Release);
    SCROLL_STOP.store(false, Ordering::Release);
    if let Some(cb) = SCROLL_CALLBACK_DONE.with(|c| c.take()) {
        cb();
    }
}

unsafe fn confirm_selection(target_hwnd: HWND, rect: RECT) {
    let Some((hinst, initial_scale)) = close_picker() else { return };
    SCROLL_STOP.store(false, Ordering::Release);
    LAST_CAPPED.store(false, Ordering::Release);
    SCROLL_LIVE_H.store(rect.height(), Ordering::Relaxed);
    SCROLL_LIVE_FRAMES.store(1, Ordering::Relaxed);
    let scale = show_control_bar(hinst, rect, initial_scale);
    let _ = std::thread::Builder::new()
        .name("cishot-scroll".into())
        .spawn(move || {
            run_scroll_worker(target_hwnd, rect, scale);
        });
}

unsafe extern "system" fn picker_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = std::mem::zeroed::<PAINTSTRUCT>();
            let hdc = BeginPaint(hwnd, &mut ps);
            PICKER_STATE.with(|s| {
                if let Ok(b) = s.try_borrow() {
                    if let Some(st) = b.as_ref() {
                        paint_picker(st, hdc);
                    }
                }
            });
            EndPaint(hwnd, &ps);
            0
        }
        WM_SETCURSOR => {
            let dragging = PICKER_STATE.with(|s| {
                s.try_borrow().ok().and_then(|b| b.as_ref().map(|st| st.dragging)).unwrap_or(false)
            });
            SetCursor(LoadCursorW(0, if dragging { IDC_CROSS } else { IDC_HAND }));
            1
        }
        WM_MOUSEMOVE => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let changed = PICKER_STATE.with(|s| {
                let Ok(mut b) = s.try_borrow_mut() else { return false };
                let Some(st) = b.as_mut() else { return false };
                if st.dragging {
                    st.drag_cur = (x, y);
                    return true;
                }
                let next = find_target_at(&st.targets, x + st.capture.vx, y + st.capture.vy);
                if next != st.hover_idx {
                    st.hover_idx = next;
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
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            PICKER_STATE.with(|s| {
                if let Ok(mut b) = s.try_borrow_mut() {
                    if let Some(st) = b.as_mut() {
                        st.dragging = true;
                        st.drag_start = (x, y);
                        st.drag_cur = (x, y);
                        SetCapture(hwnd);
                    }
                }
            });
            0
        }
        WM_LBUTTONUP => {
            let x = (lparam & 0xFFFF) as i16 as i32;
            let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
            let picked = PICKER_STATE.with(|s| {
                let Ok(mut b) = s.try_borrow_mut() else { return None };
                let st = b.as_mut()?;
                if !st.dragging {
                    return None;
                }
                st.dragging = false;
                let local = norm_rect(st.drag_start, (x, y));
                if local.width() >= MIN_CUSTOM_W && local.height() >= MIN_CUSTOM_H {
                    let screen = RECT::new(
                        local.left + st.capture.vx,
                        local.top + st.capture.vy,
                        local.right + st.capture.vx,
                        local.bottom + st.capture.vy,
                    );
                    let cx = screen.left + screen.width() / 2;
                    let cy = screen.top + screen.height() / 2;
                    let th = find_target_at(&st.targets, cx, cy).map(|i| st.targets[i].hwnd).unwrap_or(0);
                    Some((th, screen))
                } else {
                    let sx = x + st.capture.vx;
                    let sy = y + st.capture.vy;
                    find_target_at(&st.targets, sx, sy).map(|i| (st.targets[i].hwnd, st.targets[i].rect))
                }
            });
            ReleaseCapture();
            if let Some((th, rc)) = picked {
                confirm_selection(th, rc);
            } else {
                cancel_picker();
            }
            0
        }
        WM_RBUTTONUP => {
            cancel_picker();
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if wparam == VK_ESCAPE {
                cancel_picker();
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn register_scroll_classes(hinst: HINSTANCE) {
    unsafe {
        let picker_cls = wide(PICKER_CLASS);
        let wc_picker = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: picker_proc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: 0,
            hCursor: LoadCursorW(0, IDC_HAND),
            hbrBackground: 0,
            lpszMenuName: ptr::null(),
            lpszClassName: picker_cls.as_ptr(),
            hIconSm: 0,
        };
        RegisterClassExW(&wc_picker);

        let bar_cls = wide(BAR_CLASS);
        let wc_bar = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: bar_proc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: 0,
            hCursor: LoadCursorW(0, IDC_ARROW),
            hbrBackground: 0,
            lpszMenuName: ptr::null(),
            lpszClassName: bar_cls.as_ptr(),
            hIconSm: 0,
        };
        RegisterClassExW(&wc_bar);

        let frame_cls = wide(FRAME_CLASS);
        let wc_frame = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: DefWindowProcW,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: 0,
            hCursor: 0,
            hbrBackground: 0,
            lpszMenuName: ptr::null(),
            lpszClassName: frame_cls.as_ptr(),
            hIconSm: 0,
        };
        RegisterClassExW(&wc_frame);
    }
}

pub unsafe fn start_scroll_picker(hinst: HINSTANCE, main_hwnd: HWND, on_cancelled: fn()) {
    if is_scroll_active() {
        return;
    }
    let targets = enumerate_capture_targets();
    let capture = match DesktopCapture::capture_virtual_screen(false) {
        Ok(c) => c,
        Err(_) => {
            on_cancelled();
            return;
        }
    };
    SCROLL_ACTIVE.store(true, Ordering::Release);
    SCROLL_STOP.store(false, Ordering::Release);
    SCROLL_MAIN_HWND.store(main_hwnd, Ordering::Release);
    SCROLL_CALLBACK_DONE.with(|c| c.set(Some(on_cancelled)));

    let (vx, vy, vw, vh) = (capture.vx, capture.vy, capture.width, capture.height);
    let cname = wide(PICKER_CLASS);
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        cname.as_ptr(),
        ptr::null(),
        WS_POPUP,
        vx,
        vy,
        vw,
        vh,
        0,
        0,
        hinst,
        ptr::null_mut(),
    );
    if hwnd == 0 {
        SCROLL_ACTIVE.store(false, Ordering::Release);
        SCROLL_CALLBACK_DONE.with(|c| c.take());
        on_cancelled();
        return;
    }
    let wdc = GetDC(hwnd);
    let src_dc = CreateCompatibleDC(wdc);
    let src_old = SelectObject(src_dc, capture.hbmp_full);
    let bb_dc = CreateCompatibleDC(wdc);
    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = vw;
    bmi.bmiHeader.biHeight = -vh;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    let mut bits: *mut c_void = ptr::null_mut();
    let bb_bmp = CreateDIBSection(bb_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0);
    let bb_old = SelectObject(bb_dc, bb_bmp);
    ReleaseDC(hwnd, wdc);

    let dpi = GetDpiForWindow(hwnd).max(96);
    let scale = (dpi as f32) / 96.0;
    let mut cur = POINT::default();
    let hover_idx = if GetCursorPos(&mut cur) != 0 {
        find_target_at(&targets, cur.x, cur.y)
    } else {
        None
    };

    PICKER_STATE.with(|s| {
        *s.borrow_mut() = Some(PickerState {
            hwnd,
            hinst,
            capture,
            targets,
            hover_idx,
            dragging: false,
            drag_start: (0, 0),
            drag_cur: (0, 0),
            bb_dc,
            bb_bmp,
            bb_old,
            src_dc,
            src_old,
            scale,
        });
    });

    ShowWindow(hwnd, SW_SHOW);
    SetWindowPos(hwnd, HWND_TOPMOST, vx, vy, vw, vh, SWP_SHOWWINDOW);
    SetForegroundWindow(hwnd);
    SetFocus(hwnd);
    UpdateWindow(hwnd);
}

pub(crate) fn render_scroll_bar_preview(path: &str) -> Result<(), String> {
    let scale = 1.5f32;
    let pw = (BAR_W * scale).round() as i32;
    let ph = (BAR_H * scale).round() as i32;
    let mut bgra = vec![0xFFu8; (pw * ph * 4) as usize];
    for px in bgra.as_chunks_mut::<4>().0 {
        px[0] = 0x16;
        px[1] = 0x12;
        px[2] = 0x12;
        px[3] = 255;
    }
    unsafe {
        let mut bmp: *mut GpBitmap = ptr::null_mut();
        if GdipCreateBitmapFromScan0(pw, ph, pw * 4, PixelFormat32bppARGB, bgra.as_mut_ptr(), &mut bmp) != 0
            || bmp.is_null()
        {
            return Err("Could not allocate scroll bar preview bitmap".into());
        }
        let mut g: *mut GpGraphics = ptr::null_mut();
        if GdipGetImageGraphicsContext(bmp, &mut g) == 0 && !g.is_null() {
            paint_scroll_bar_surface(g, scale, 4820, 6, false, 0.28);
            GdipDeleteGraphics(g);
        }
        GdipDisposeImage(bmp);
    }
    crate::capture::save_bgra_to_file_with_quality(&bgra, pw, ph, path, 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_synthetic_page(w: i32, h: i32, header_h: i32, footer_h: i32) -> Frame {
        let mut bgra = vec![0xFFu8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let p = ((y * w + x) * 4) as usize;
                let (r, g, b) = if y < header_h {
                    let stripe = if (x / 12) % 2 == 0 { 220 } else { 40 };
                    (30, 80, stripe)
                } else if y >= h - footer_h {
                    let stripe = if (x / 10) % 2 == 0 { 200 } else { 55 };
                    (stripe, 60, 40)
                } else {
                    let r = ((y * 17 + x * 3) % 251) as u8;
                    let g = ((y * 31 + x * 5) % 241) as u8;
                    let b = ((y * 13 + x * 7) % 233) as u8;
                    (r, g, b)
                };
                bgra[p] = b;
                bgra[p + 1] = g;
                bgra[p + 2] = r;
                bgra[p + 3] = 255;
            }
        }
        Frame { width: w, height: h, bgra }
    }

    fn slice_viewport(page: &Frame, scroll_y: i32, view_h: i32, header_h: i32, footer_h: i32) -> Frame {
        let w = page.width;
        let row_bytes = (w as usize) * 4;
        let mut bgra = vec![0u8; (w * view_h * 4) as usize];
        if header_h > 0 {
            bgra[..header_h as usize * row_bytes].copy_from_slice(&page.bgra[..header_h as usize * row_bytes]);
        }
        let int_h = view_h - header_h - footer_h;
        for dy in 0..int_h {
            let src_y = header_h + scroll_y + dy;
            let dst_y = header_h + dy;
            let s = src_y as usize * row_bytes;
            let d = dst_y as usize * row_bytes;
            bgra[d..d + row_bytes].copy_from_slice(&page.bgra[s..s + row_bytes]);
        }
        if footer_h > 0 {
            let fs = (page.height - footer_h) as usize * row_bytes;
            let fd = (view_h - footer_h) as usize * row_bytes;
            bgra[fd..fd + footer_h as usize * row_bytes]
                .copy_from_slice(&page.bgra[fs..fs + footer_h as usize * row_bytes]);
        }
        Frame { width: w, height: view_h, bgra }
    }

    #[test]
    fn input_struct_matches_win64_layout() {
        assert_eq!(std::mem::size_of::<MOUSEINPUT>(), 32);
        assert_eq!(std::mem::size_of::<INPUT>(), 40);
    }

    #[test]
    fn stitcher_strips_sticky_header_and_footer_and_preserves_exact_pixels() {
        let (w, total_h, view_h, hdr, ftr) = (240, 1100, 420, 48, 36);
        let page = make_synthetic_page(w, total_h, hdr, ftr);
        let f0 = slice_viewport(&page, 0, view_h, hdr, ftr);
        let f1 = slice_viewport(&page, 180, view_h, hdr, ftr);
        let f2 = slice_viewport(&page, 380, view_h, hdr, ftr);
        let f3 = slice_viewport(&page, 560, view_h, hdr, ftr);
        let f4 = slice_viewport(&page, total_h - view_h, view_h, hdr, ftr);
        let f4_dup = f4.clone();

        let (top, bot) = detect_sticky_bands(&f0, &f1);
        assert_eq!((top, bot), (hdr, ftr));

        let mut st = ScrollStitcher::new(f0);
        assert!(matches!(st.push_frame(f1), OverlapResult::Shifted { dy: 180, .. }));
        assert!(matches!(st.push_frame(f2), OverlapResult::Shifted { dy: 200, .. }));
        assert!(matches!(st.push_frame(f3), OverlapResult::Shifted { dy: 180, .. }));
        assert!(matches!(st.push_frame(f4), OverlapResult::Shifted { dy: 120, .. }));
        assert_eq!(st.push_frame(f4_dup), OverlapResult::SamePage);

        let (out, ow, oh) = st.finish();
        assert_eq!((ow, oh), (w, total_h));
        assert_eq!(out, page.bgra);
    }

    #[test]
    fn flat_margin_is_not_stripped_as_sticky_and_scrollbar_is_ignored() {
        let (w, total_h, view_h) = (260, 900, 380);
        let mut page = make_synthetic_page(w, total_h, 0, 0);
        // Flat dark top/bottom band (should NOT be treated as sticky chrome)
        for y in 0..40 {
            for x in 0..w {
                let p = ((y * w + x) * 4) as usize;
                page.bgra[p..p + 4].copy_from_slice(&[20, 20, 24, 255]);
            }
        }
        let f0 = slice_viewport(&page, 0, view_h, 0, 0);
        let mut f1 = slice_viewport(&page, 160, view_h, 0, 0);
        // Paint a flat top band on f1 too (simulating uniform whitespace on both frames)
        for y in 0..40 {
            for x in 0..w {
                let p = ((y * w + x) * 4) as usize;
                f1.bgra[p..p + 4].copy_from_slice(&[20, 20, 24, 255]);
            }
        }
        assert_eq!(detect_sticky_bands(&f0, &f1), (0, 0));

        // Now paint a moving scrollbar thumb on the far right gutter (last 14px)
        let f2 = slice_viewport(&page, 0, view_h, 0, 0);
        let mut f3 = slice_viewport(&page, 180, view_h, 0, 0);
        for y in 120..220 {
            for x in (w - 14)..w {
                let p = ((y * w + x) * 4) as usize;
                f3.bgra[p..p + 4].copy_from_slice(&[240, 240, 245, 255]);
            }
        }
        assert!(matches!(
            find_vertical_overlap(&f2, &f3, 0, 0),
            OverlapResult::Shifted { dy: 180, .. }
        ));
    }

    #[test]
    fn bar_pos_sits_bottom_center_above_taskbar() {
        let pw = 496;
        let ph = 68;
        let work_1080p = RECT::new(0, 0, 1920, 1032);
        assert_eq!(compute_bar_pos(work_1080p, pw, ph, 1.0), (712, 948));

        let scale = 1.25;
        let pw2 = (BAR_W * scale).round() as i32;
        let ph2 = (BAR_H * scale).round() as i32;
        let secondary = RECT::new(1920, 120, 3840, 1152);
        assert_eq!(
            compute_bar_pos(secondary, pw2, ph2, scale),
            (1920 + (1920 - pw2) / 2, 1152 - ph2 - (16.0 * scale).round() as i32)
        );
    }
}
