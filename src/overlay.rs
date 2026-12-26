use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr;
use std::time::{Duration, Instant};

use crate::capture::{
    contrast_text_color, create_geist_font, create_typographic_format, draw_text_pill,
    estimate_text_pill_bounds, fill_round, instruction_badge_rect, layout_instruction_bubbles,
    lerp_color, measure_text_pill_rect, next_instruction_num, outward_int_rect,
    render_annotations_with_context, save_bgra_to_file_with_quality, stroke_round,
    stroke_round_dashed, text_pill_padding, Annotation, BlurMode, DesktopCapture, PixelSource,
    RenderContext, TextEdit, INSTRUCTION_MAX_NUM, INSTRUCTION_TAIL_MIN,
};
use crate::clipboard::copy_bgra_reliable;
use crate::config::{
    hotkey_parts, SaveFormat, ToolbarAction, ToolbarShortcuts, DEFAULT_INSTRUCTION_SIZE,
    DEFAULT_MARKER_SIZE, DEFAULT_TEXT_SIZE, MAX_INSTRUCTION_SIZE, MAX_MARKER_SIZE,
    MAX_STROKE_SIZE, MAX_TEXT_SIZE, MIN_INSTRUCTION_SIZE, MIN_MARKER_SIZE, MIN_STROKE_SIZE,
    MIN_TEXT_SIZE,
};
use crate::win32::*;

pub struct SnapshotPayload {
    pub bgra: Vec<u8>,
    pub width: i32,
    pub height: i32,
    pub scale: f32,
    pub comment_count: usize,
    pub anchor_pt: POINT,
}

pub struct CaptureOptions {
    pub capture_cursor: bool,
    pub initial_sel: Option<RECT>,
    pub save_format: SaveFormat,
    pub jpeg_quality: u8,
    pub save_dir: String,
    pub draw_color: u32,
    pub text_size: u32,
    pub stroke_size: u32,
    pub marker_size: u32,
    pub instruction_size: u32,
    pub set_count: usize,
    pub multi_mode: bool,
    pub toolbar_shortcuts: ToolbarShortcuts,
    pub on_selection_saved: fn(RECT),
    pub on_color_changed: fn(u32),
    pub on_text_size_changed: fn(u32),
    pub on_stroke_size_changed: fn(u32),
    pub on_marker_size_changed: fn(u32),
    pub on_instruction_size_changed: fn(u32),
    pub on_add_to_set: fn(SnapshotPayload),
    pub on_overlay_closed: fn(),
}

const OVERLAY_CLASS: &str = "Cishot.Overlay";
const TIMER_FRAME: usize = 1;
const FRAME_MS: u32 = 16; // ~60 FPS pacing
const TEXT_SIZE_STEP: i32 = 4;
const STROKE_SIZE_STEP: i32 = 2;
const MARKER_SIZE_STEP: i32 = 4;
const INSTRUCTION_SIZE_STEP: i32 = 4;

const BAR_PAD: i32 = 5;
const TOOLBAR_SIDE_HIT_PAD: i32 = 12;
const ACT_BTN_SIZE: i32 = 42;
const ACT_BTN_GAP: i32 = 4;
const EDIT_BTN_SIZE: i32 = 40;
const EDIT_BTN_GAP: i32 = 3;
const SIZE_READOUT_W: i32 = 48;

const PALETTE: &[u32] = &[
    0xFFFF_3B30, // Red
    0xFFFF_CC00, // Yellow
    0xFF34_C759, // Green
    0xFF32_ADE6, // Cyan
    0xFF00_7AFF, // Blue
    0xFFAF_52DE, // Magenta
    0xFFFF_FFFF, // White
    0xFF1C_1C1E, // Black
];

const PALETTE_NAMES: &[&str] = &[
    "Red", "Yellow", "Green", "Cyan", "Blue", "Magenta", "White", "Black",
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TooltipSide {
    Below,
    Side,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct TooltipSpec {
    pub(crate) label: &'static str,
    pub(crate) keys: Vec<String>,
    pub(crate) swatch: Option<u32>,
}

fn button_kind_for_action(action: ToolbarAction) -> ButtonKind {
    match action {
        ToolbarAction::Copy => ButtonKind::Copy,
        ToolbarAction::Save => ButtonKind::Save,
        ToolbarAction::AddToSet => ButtonKind::AddToSet,
        ToolbarAction::Close => ButtonKind::Close,
        ToolbarAction::Pen => ButtonKind::Tool(Tool::Pen),
        ToolbarAction::Blur => ButtonKind::Tool(Tool::Blur),
        ToolbarAction::Instruction => ButtonKind::Tool(Tool::Instruction),
        ToolbarAction::Line => ButtonKind::Tool(Tool::Line),
        ToolbarAction::Arrow => ButtonKind::Tool(Tool::Arrow),
        ToolbarAction::Rect => ButtonKind::Tool(Tool::Rect),
        ToolbarAction::Marker => ButtonKind::Tool(Tool::Marker),
        ToolbarAction::Text => ButtonKind::Tool(Tool::Text),
        ToolbarAction::Color => ButtonKind::Color,
        ToolbarAction::Undo => ButtonKind::Undo,
        ToolbarAction::TextDec => ButtonKind::TextDec,
        ToolbarAction::TextInc => ButtonKind::TextInc,
        ToolbarAction::BlurMosaic => ButtonKind::BlurMosaic,
        ToolbarAction::BlurSolid => ButtonKind::BlurSolid,
    }
}

fn toolbar_action_for_button(kind: ButtonKind) -> Option<ToolbarAction> {
    match kind {
        ButtonKind::Copy => Some(ToolbarAction::Copy),
        ButtonKind::Save => Some(ToolbarAction::Save),
        ButtonKind::AddToSet => Some(ToolbarAction::AddToSet),
        ButtonKind::Close => Some(ToolbarAction::Close),
        ButtonKind::Tool(Tool::Pen) => Some(ToolbarAction::Pen),
        ButtonKind::Tool(Tool::Blur) => Some(ToolbarAction::Blur),
        ButtonKind::Tool(Tool::Instruction) => Some(ToolbarAction::Instruction),
        ButtonKind::Tool(Tool::Line) => Some(ToolbarAction::Line),
        ButtonKind::Tool(Tool::Arrow) => Some(ToolbarAction::Arrow),
        ButtonKind::Tool(Tool::Rect) => Some(ToolbarAction::Rect),
        ButtonKind::Tool(Tool::Marker) => Some(ToolbarAction::Marker),
        ButtonKind::Tool(Tool::Text) => Some(ToolbarAction::Text),
        ButtonKind::Color => Some(ToolbarAction::Color),
        ButtonKind::Undo => Some(ToolbarAction::Undo),
        ButtonKind::TextDec => Some(ToolbarAction::TextDec),
        ButtonKind::TextInc => Some(ToolbarAction::TextInc),
        ButtonKind::BlurMosaic => Some(ToolbarAction::BlurMosaic),
        ButtonKind::BlurSolid => Some(ToolbarAction::BlurSolid),
        ButtonKind::TextReadout | ButtonKind::Tool(Tool::Select) => None,
    }
}

const TT_HEIGHT: i32 = 42;
const TT_PAD_X: i32 = 15;
const TT_GAP_KEYS: i32 = 11;
const TT_KEY_GAP: i32 = 5;
const TT_KEY_H: i32 = 26;
const TT_KEY_PAD_X: i32 = 8;
const TT_KEY_MIN_W: i32 = 26;
const TT_SWATCH_SIZE: i32 = 16;
const TT_SWATCH_GAP: i32 = 9;
const TT_RADIUS: f32 = 9.0;
const TT_KEY_RADIUS: f32 = 6.0;
const TT_LABEL_FONT_PX: f32 = 17.0;
const TT_KEY_FONT_PX: f32 = 14.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Select,
    Pen,
    Blur,
    Instruction,
    Line,
    Arrow,
    Rect,
    Marker,
    Text,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DragMode {
    None,
    Selecting,
    Moving,
    ResizeNW,
    ResizeN,
    ResizeNE,
    ResizeE,
    ResizeSE,
    ResizeS,
    ResizeSW,
    ResizeW,
    Drawing,
    MovingText,
    MovingInstruction,
    MovingInstructionTail,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BarGroup {
    Action,
    Edit,
    Size,
    BlurMode,
}

#[derive(Clone, Copy)]
struct ToolbarButton {
    rect: RECT,
    kind: ButtonKind,
    group: BarGroup,
}

#[derive(Clone, Copy)]
pub(crate) struct TooltipFonts {
    pub label: *mut GpFont,
    pub key: *mut GpFont,
    pub fmt: *mut GpStringFormat,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ButtonKind {
    Tool(Tool),
    Color,
    Undo,
    Copy,
    Save,
    AddToSet,
    Close,
    TextDec,
    TextReadout,
    TextInc,
    BlurMosaic,
    BlurSolid,
}

struct OverlayState {
    hwnd: HWND,
    owner_hwnd: HWND,
    capture: DesktopCapture,
    sel: Option<RECT>,
    drag: DragMode,
    drag_start: (i32, i32),
    sel_origin: RECT,
    tool: Tool,
    custom_color: u32,
    color_picker_open: bool,
    color_picker_anim: f32,
    color_hover: Option<usize>,
    annotations: Vec<Annotation>,
    ann_anim: Vec<f32>,
    active_ann: Option<Annotation>,
    buttons: Vec<ToolbarButton>,
    hover_btn: Option<usize>,
    hover_anim: [f32; 20],
    tooltip_spec: Option<TooltipSpec>,
    tooltip_rect: RECT,
    tooltip_anim: f32,
    ui_reveal: f32,
    dash_offset: f32,
    last_frame: Instant,
    last_paint: Instant,
    text_size: u32,
    stroke_size: u32,
    marker_size: u32,
    instruction_size: u32,
    text_active: bool,
    text_edit_idx: Option<usize>,
    text_edit_color: u32,
    text_edit_size: u32,
    text_pos: (f32, f32),
    text_buf: String,
    text_cursor: usize,
    text_blink: f32,
    pending_surrogate: Option<u16>,
    blur_mode: BlurMode,
    instruction_edit_idx: Option<usize>,
    instruction_edit_orig: String,
    hover_instruction: Option<usize>,
    hover_instruction_tail: Option<usize>,
    drag_instruction_idx: Option<usize>,
    drag_instruction_origin: (f32, f32),
    drag_instruction_tail_origin: Option<(f32, f32)>,
    hover_text: Option<usize>,
    drag_text_idx: Option<usize>,
    drag_text_origin: (f32, f32),
    drag_text_size: (f32, f32),
    pill_fam: *mut GpFontFamily,
    pill_font: *mut GpFont,
    pill_fmt: *mut GpStringFormat,
    tooltip_fam: *mut GpFontFamily,
    tooltip_font: *mut GpFont,
    tooltip_key_font: *mut GpFont,
    tooltip_fmt: *mut GpStringFormat,
    bb_dc: HDC,
    bb_bmp: HBITMAP,
    bb_old: HGDIOBJ,
    src_dc: HDC,
    src_old: HGDIOBJ,
    dirty_pending: bool,
    dirty_rect: Option<RECT>,
    prev_ui_rect: Option<RECT>,
    save_format: SaveFormat,
    _jpeg_quality: u8,
    save_dir: String,
    set_count: usize,
    multi_mode: bool,
    toolbar_shortcuts: ToolbarShortcuts,
    on_selection_saved: fn(RECT),
    on_color_changed: fn(u32),
    on_text_size_changed: fn(u32),
    on_stroke_size_changed: fn(u32),
    on_marker_size_changed: fn(u32),
    on_instruction_size_changed: fn(u32),
    on_add_to_set: fn(SnapshotPayload),
    on_overlay_closed: fn(),
    on_notify: fn(String, String, u32),
    closing: bool,
}

thread_local! {
    static STATE: RefCell<Option<OverlayState>> = const { RefCell::new(None) };
    static OVERLAY_OPEN: Cell<bool> = const { Cell::new(false) };
}

pub fn register_overlay_class(hinst: HINSTANCE) {
    unsafe {
        let cname = wide(OVERLAY_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: overlay_proc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: 0,
            hCursor: LoadCursorW(0, IDC_CROSS),
            hbrBackground: 0,
            lpszMenuName: ptr::null(),
            lpszClassName: cname.as_ptr(),
            hIconSm: 0,
        };
        RegisterClassExW(&wc);
    }
}

pub fn is_overlay_open() -> bool {
    OVERLAY_OPEN.with(|f| f.get())
}

pub fn start_capture_overlay(
    hinst: HINSTANCE,
    owner_hwnd: HWND,
    opts: CaptureOptions,
    on_notify: fn(String, String, u32),
) {
    unsafe {
        if is_overlay_open() {
            return;
        }
        let capture = match DesktopCapture::capture_virtual_screen(opts.capture_cursor) {
            Ok(c) => c,
            Err(e) => {
                on_notify("Cishot error".into(), e, NIIF_ERROR);
                return;
            }
        };

        let vx = capture.vx;
        let vy = capture.vy;
        let vw = capture.width;
        let vh = capture.height;

        let cname = wide(OVERLAY_CLASS);
        let title = wide("Cishot");
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            cname.as_ptr(),
            title.as_ptr(),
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
            on_notify("Cishot error".into(), "CreateWindowExW failed".into(), NIIF_ERROR);
            return;
        }

        // Allocate persistent double buffer & reusable source DC covering virtual screen
        let wdc = GetDC(hwnd);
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
        let src_dc = CreateCompatibleDC(bb_dc);
        let src_old = SelectObject(src_dc, capture.hbmp_dim);
        ReleaseDC(hwnd, wdc);

        let (pill_fam, pill_font) = create_geist_font(13.5, true);
        let mut pill_fmt: *mut GpStringFormat = ptr::null_mut();
        if GdipCreateStringFormat(0, 0, &mut pill_fmt) == 0 && !pill_fmt.is_null() {
            GdipSetStringFormatAlign(pill_fmt, StringAlignmentCenter);
            GdipSetStringFormatLineAlign(pill_fmt, StringAlignmentCenter);
        }
        let (tooltip_fam, tooltip_font) = create_geist_font(TT_LABEL_FONT_PX, true);
        let mut tooltip_key_font: *mut GpFont = ptr::null_mut();
        if !tooltip_fam.is_null()
            && GdipCreateFont(tooltip_fam, TT_KEY_FONT_PX, FontStyleBold, UnitPixel, &mut tooltip_key_font) != 0
        {
            tooltip_key_font = ptr::null_mut();
        }
        let tooltip_fmt = create_typographic_format();
        if !tooltip_fmt.is_null() {
            GdipSetStringFormatAlign(tooltip_fmt, StringAlignmentCenter);
            GdipSetStringFormatLineAlign(tooltip_fmt, StringAlignmentCenter);
        }

        let clamped_sel = opts.initial_sel.and_then(|r| {
            let n = r.normalized();
            let clamped = RECT::new(
                n.left.clamp(0, vw),
                n.top.clamp(0, vh),
                n.right.clamp(0, vw),
                n.bottom.clamp(0, vh),
            );
            if clamped.width() >= 4 && clamped.height() >= 4 {
                Some(clamped)
            } else {
                None
            }
        });

        let now = Instant::now();

        STATE.with(|s| {
            *s.borrow_mut() = Some(OverlayState {
                hwnd,
                owner_hwnd,
                capture,
                sel: clamped_sel,
                drag: DragMode::None,
                drag_start: (0, 0),
                sel_origin: RECT::default(),
                tool: Tool::Select,
                custom_color: opts.draw_color,
                color_picker_open: false,
                color_picker_anim: 0.0,
                color_hover: None,
                annotations: Vec::new(),
                ann_anim: Vec::new(),
                active_ann: None,
                buttons: Vec::new(),
                hover_btn: None,
                hover_anim: [0.0; 20],
                tooltip_spec: None,
                tooltip_rect: RECT::default(),
                tooltip_anim: 0.0,
                ui_reveal: 0.0,
                dash_offset: 0.0,
                last_frame: now,
                last_paint: now,
                text_size: opts.text_size.clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE),
                stroke_size: opts.stroke_size.clamp(MIN_STROKE_SIZE, MAX_STROKE_SIZE),
                marker_size: opts.marker_size.clamp(MIN_MARKER_SIZE, MAX_MARKER_SIZE),
                instruction_size: opts
                    .instruction_size
                    .clamp(MIN_INSTRUCTION_SIZE, MAX_INSTRUCTION_SIZE),
                text_active: false,
                text_edit_idx: None,
                text_edit_color: 0,
                text_edit_size: opts.text_size.clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE),
                text_pos: (0.0, 0.0),
                text_buf: String::new(),
                text_cursor: 0,
                text_blink: 0.0,
                pending_surrogate: None,
                blur_mode: BlurMode::Mosaic,
                instruction_edit_idx: None,
                instruction_edit_orig: String::new(),
                hover_instruction: None,
                hover_instruction_tail: None,
                drag_instruction_idx: None,
                drag_instruction_origin: (0.0, 0.0),
                drag_instruction_tail_origin: None,
                hover_text: None,
                drag_text_idx: None,
                drag_text_origin: (0.0, 0.0),
                drag_text_size: (0.0, 0.0),
                pill_fam,
                pill_font,
                pill_fmt,
                tooltip_fam,
                tooltip_font,
                tooltip_key_font,
                tooltip_fmt,
                bb_dc,
                bb_bmp,
                bb_old,
                src_dc,
                src_old,
                dirty_pending: false,
                dirty_rect: None,
                prev_ui_rect: None,
                save_format: opts.save_format,
                _jpeg_quality: opts.jpeg_quality,
                save_dir: opts.save_dir,
                set_count: opts.set_count,
                multi_mode: opts.multi_mode,
                toolbar_shortcuts: opts.toolbar_shortcuts,
                on_selection_saved: opts.on_selection_saved,
                on_color_changed: opts.on_color_changed,
                on_text_size_changed: opts.on_text_size_changed,
                on_stroke_size_changed: opts.on_stroke_size_changed,
                on_marker_size_changed: opts.on_marker_size_changed,
                on_instruction_size_changed: opts.on_instruction_size_changed,
                on_add_to_set: opts.on_add_to_set,
                on_overlay_closed: opts.on_overlay_closed,
                on_notify,
                closing: false,
            });
        });
        OVERLAY_OPEN.with(|f| f.set(true));

        let _ = timeBeginPeriod(1);
        SetTimer(hwnd, TIMER_FRAME, FRAME_MS, ptr::null());
        ShowWindow(hwnd, SW_SHOW);
        SetWindowPos(hwnd, HWND_TOPMOST, vx, vy, vw, vh, SWP_SHOWWINDOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
        UpdateWindow(hwnd);
    }
}

unsafe fn close_overlay() {
    OVERLAY_OPEN.with(|f| f.set(false));
    let taken = STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut b| b.take()));
    if let Some(mut st) = taken {
        st.closing = true;
        KillTimer(st.hwnd, TIMER_FRAME);
        let _ = timeEndPeriod(1);
        st.text_active = false;
        st.text_edit_idx = None;
        st.text_buf.clear();
        if !st.pill_fmt.is_null() {
            GdipDeleteStringFormat(st.pill_fmt);
        }
        if !st.pill_font.is_null() {
            GdipDeleteFont(st.pill_font);
        }
        if !st.pill_fam.is_null() {
            GdipDeleteFontFamily(st.pill_fam);
        }
        if !st.tooltip_fmt.is_null() {
            GdipDeleteStringFormat(st.tooltip_fmt);
        }
        if !st.tooltip_key_font.is_null() {
            GdipDeleteFont(st.tooltip_key_font);
        }
        if !st.tooltip_font.is_null() {
            GdipDeleteFont(st.tooltip_font);
        }
        if !st.tooltip_fam.is_null() {
            GdipDeleteFontFamily(st.tooltip_fam);
        }
        if st.src_dc != 0 {
            if st.src_old != 0 {
                SelectObject(st.src_dc, st.src_old);
            }
            DeleteDC(st.src_dc);
        }
        if st.bb_dc != 0 {
            if st.bb_old != 0 {
                SelectObject(st.bb_dc, st.bb_old);
            }
            if st.bb_bmp != 0 {
                DeleteObject(st.bb_bmp);
            }
            DeleteDC(st.bb_dc);
        }
        let on_closed = st.on_overlay_closed;
        ShowWindow(st.hwnd, SW_HIDE);
        DestroyWindow(st.hwnd);
        on_closed();
    }
}

fn union_rect(a: RECT, b: RECT) -> RECT {
    RECT::new(
        a.left.min(b.left),
        a.top.min(b.top),
        a.right.max(b.right),
        a.bottom.max(b.bottom),
    )
}

fn clamp_rect(r: RECT, vw: i32, vh: i32) -> RECT {
    RECT::new(
        r.left.clamp(0, vw),
        r.top.clamp(0, vh),
        r.right.clamp(0, vw),
        r.bottom.clamp(0, vh),
    )
}

fn inflate_rect(r: RECT, pad: i32) -> RECT {
    RECT::new(r.left - pad, r.top - pad, r.right + pad, r.bottom + pad)
}

fn annotation_bounds(ann: &Annotation) -> Option<RECT> {
    match ann {
        Annotation::Pen { points, width, .. } | Annotation::Marker { points, width, .. } => {
            let &(fx, fy) = points.first()?;
            let (mut min_x, mut max_x, mut min_y, mut max_y) = (fx, fx, fy, fy);
            for &(px, py) in points.iter().skip(1) {
                if px < min_x { min_x = px; }
                if px > max_x { max_x = px; }
                if py < min_y { min_y = py; }
                if py > max_y { max_y = py; }
            }
            let pad = (width + 16.0).ceil() as i32;
            Some(RECT::new(
                min_x.floor() as i32 - pad,
                min_y.floor() as i32 - pad,
                max_x.ceil() as i32 + pad,
                max_y.ceil() as i32 + pad,
            ))
        }
        Annotation::Line { start, end, width, .. }
        | Annotation::Arrow { start, end, width, .. }
        | Annotation::Rect { start, end, width, .. } => {
            let pad = (width * 2.8 + 24.0).ceil() as i32; // arrowhead + glow + settle pulse
            Some(RECT::new(
                start.0.min(end.0).floor() as i32 - pad,
                start.1.min(end.1).floor() as i32 - pad,
                start.0.max(end.0).ceil() as i32 + pad,
                start.1.max(end.1).ceil() as i32 + pad,
            ))
        }
        Annotation::Blur { start, end, .. } => {
            let (x0, y0, x1, y1) = outward_int_rect(*start, *end);
            Some(inflate_rect(RECT::new(x0, y0, x1, y1), 8))
        }
        Annotation::Instruction { num, pos, tail, comment, size, .. } => {
            let k = (*size / 30.0).max(1.0);
            let b = instruction_badge_rect(*pos, *num, *size);
            let mut r = inflate_rect(
                RECT::new(
                    b.0.floor() as i32,
                    b.1.floor() as i32,
                    (b.0 + b.2).ceil() as i32,
                    (b.1 + b.3).ceil() as i32,
                ),
                (16.0 * k).ceil() as i32,
            );
            if let Some(t) = tail {
                let tr = RECT::new(t.0.floor() as i32, t.1.floor() as i32, t.0.ceil() as i32, t.1.ceil() as i32);
                r = union_rect(r, inflate_rect(tr, (24.0 * k).ceil() as i32));
            }
            if !comment.trim().is_empty() {
                let mx = (360.0 * k).ceil() as i32;
                let my = (170.0 * k).ceil() as i32;
                r = union_rect(
                    r,
                    RECT::new(
                        pos.0.floor() as i32 - mx,
                        pos.1.floor() as i32 - my,
                        pos.0.ceil() as i32 + mx,
                        pos.1.ceil() as i32 + my,
                    ),
                );
            }
            Some(r)
        }
        Annotation::Text { pos, text, size, .. } => {
            Some(estimate_text_pill_bounds(*pos, text, *size, false))
        }
    }
}

fn ui_bounds(st: &OverlayState) -> Option<RECT> {
    let sel = st.sel?.normalized();
    let mut b = inflate_rect(sel, 42);
    // Leave generous room for top badge
    b.top -= 34;
    for btn in &st.buttons {
        b = union_rect(b, inflate_rect(btn.rect, 12));
    }
    if st.color_picker_open || st.color_picker_anim > 0.01 {
        if let Some((cp_rect, _)) = color_picker_rects(st) {
            b = union_rect(b, inflate_rect(cp_rect, 10));
        }
    }
    for ann in &st.annotations {
        if let Some(ab) = annotation_bounds(ann) {
            b = union_rect(b, ab);
        }
    }
    if let Some(ref ann) = st.active_ann {
        if let Some(ab) = annotation_bounds(ann) {
            b = union_rect(b, ab);
        }
    }
    if st.text_active {
        let tb = estimate_text_pill_bounds(st.text_pos, &st.text_buf, active_text_size(st) as f32, true);
        b = union_rect(b, tb);
    }
    if let Some(ci) = st.instruction_edit_idx {
        if let Some(rc) = instruction_input_rect(st, ci) {
            b = union_rect(b, inflate_rect(rc, 16));
        }
    }
    if st.tooltip_spec.is_some() && st.tooltip_anim > 0.01 {
        b = union_rect(b, inflate_rect(st.tooltip_rect, 14));
    }
    Some(clamp_rect(b, st.capture.width, st.capture.height))
}

fn tooltip_spec_for_button(
    kind: ButtonKind,
    cur_color: u32,
    shortcuts: &ToolbarShortcuts,
) -> Option<TooltipSpec> {
    let keys = toolbar_action_for_button(kind)
        .and_then(|a| shortcuts.get(a))
        .map(|hk| hotkey_parts(hk.mods, hk.vk))
        .unwrap_or_default();
    let label = match kind {
        ButtonKind::Copy => "Copy",
        ButtonKind::Save => "Save",
        ButtonKind::AddToSet => "Add to set · multi",
        ButtonKind::Close => "Close",
        ButtonKind::Tool(Tool::Pen) => "Pen",
        ButtonKind::Tool(Tool::Blur) => "Blur",
        ButtonKind::Tool(Tool::Instruction) => "Instruction",
        ButtonKind::Tool(Tool::Line) => "Line",
        ButtonKind::Tool(Tool::Arrow) => "Arrow",
        ButtonKind::Tool(Tool::Rect) => "Rectangle",
        ButtonKind::Tool(Tool::Marker) => "Marker",
        ButtonKind::Tool(Tool::Text) => "Text",
        ButtonKind::Color => return Some(TooltipSpec { label: "Color", keys, swatch: Some(cur_color) }),
        ButtonKind::Undo => "Undo",
        ButtonKind::TextDec => "Decrease size",
        ButtonKind::TextInc => "Increase size",
        ButtonKind::BlurMosaic => "Mosaic blur",
        ButtonKind::BlurSolid => "Solid fill",
        ButtonKind::TextReadout | ButtonKind::Tool(Tool::Select) => return None,
    };
    Some(TooltipSpec { label, keys, swatch: None })
}

fn tooltip_side_for_button(kind: ButtonKind) -> TooltipSide {
    match kind {
        ButtonKind::Copy
        | ButtonKind::Save
        | ButtonKind::AddToSet
        | ButtonKind::Close
        | ButtonKind::TextDec
        | ButtonKind::TextInc
        | ButtonKind::BlurMosaic
        | ButtonKind::BlurSolid => TooltipSide::Below,
        _ => TooltipSide::Side,
    }
}

fn compute_tooltip_rect(
    anchor: RECT,
    side: TooltipSide,
    size: (i32, i32),
    sel: RECT,
    mon: RECT,
    avoid: Option<RECT>,
    panel_gap: i32,
) -> RECT {
    let (tw, th) = size;
    let margin = 4;
    match side {
        TooltipSide::Below => {
            let cx = (anchor.left + anchor.right) / 2;
            let mut x = cx - tw / 2;
            if x < mon.left + margin {
                x = mon.left + margin;
            }
            if x + tw > mon.right - margin {
                x = (mon.right - margin - tw).max(mon.left + margin);
            }
            let mut y = anchor.bottom + panel_gap;
            let cand = RECT::new(x, y, x + tw, y + th);
            let blocked_below = y + th > mon.bottom - margin
                || avoid.map(|av| rects_overlap(cand, av)).unwrap_or(false);
            if blocked_below {
                y = (anchor.top - panel_gap - th).max(mon.top + margin);
            }
            RECT::new(x, y, x + tw, y + th)
        }
        TooltipSide::Side => {
            let bar_on_left = anchor.left < sel.left;
            let mut x = if bar_on_left {
                anchor.left - panel_gap - tw
            } else {
                anchor.right + panel_gap
            };
            if bar_on_left && x < mon.left + margin {
                x = anchor.right + panel_gap;
            } else if !bar_on_left && x + tw > mon.right - margin {
                x = anchor.left - panel_gap - tw;
            }
            x = x.clamp(mon.left + margin, (mon.right - margin - tw).max(mon.left + margin));
            let cy = (anchor.top + anchor.bottom) / 2;
            let y = (cy - th / 2).clamp(mon.top + margin, (mon.bottom - margin - th).max(mon.top + margin));
            RECT::new(x, y, x + tw, y + th)
        }
    }
}

unsafe fn measure_str_w(
    g: *mut GpGraphics,
    font: *mut GpFont,
    fmt: *mut GpStringFormat,
    text: &str,
    hint: i32,
) -> i32 {
    if !g.is_null() && !font.is_null() && !fmt.is_null() {
        GdipSetTextRenderingHint(g, hint);
        let wl: Vec<u16> = text.encode_utf16().collect();
        let layout = RectF { x: 0.0, y: 0.0, width: 1000.0, height: 100.0 };
        let mut bbox = RectF { x: 0.0, y: 0.0, width: 0.0, height: 0.0 };
        let mut fitted = 0i32;
        let mut lines = 0i32;
        let ok = GdipMeasureString(
            g,
            wl.as_ptr(),
            wl.len() as i32,
            font,
            &layout,
            fmt,
            &mut bbox,
            &mut fitted,
            &mut lines,
        );
        if ok == 0 && bbox.width > 0.0 {
            return bbox.width.ceil() as i32;
        }
    }
    (text.chars().count() as i32 * 9).max(8)
}

pub(crate) unsafe fn measure_tooltip_on_graphics(
    g: *mut GpGraphics,
    label_font: *mut GpFont,
    key_font: *mut GpFont,
    fmt: *mut GpStringFormat,
    spec: &TooltipSpec,
    hint: i32,
) -> (i32, i32) {
    let mut w = TT_PAD_X * 2;
    if spec.swatch.is_some() {
        w += TT_SWATCH_SIZE + TT_SWATCH_GAP;
    }
    let lw = measure_str_w(g, label_font, fmt, spec.label, hint) + 2;
    w += lw;
    if !spec.keys.is_empty() {
        w += TT_GAP_KEYS;
        for (i, k) in spec.keys.iter().enumerate() {
            if i > 0 {
                w += TT_KEY_GAP;
            }
            let kw = (measure_str_w(g, key_font, fmt, k, hint) + TT_KEY_PAD_X * 2).max(TT_KEY_MIN_W);
            w += kw;
        }
    }
    (w.max(64), TT_HEIGHT)
}

unsafe fn measure_tooltip_size(
    dc: HDC,
    label_font: *mut GpFont,
    key_font: *mut GpFont,
    fmt: *mut GpStringFormat,
    spec: &TooltipSpec,
) -> (i32, i32) {
    let mut g: *mut GpGraphics = ptr::null_mut();
    if !label_font.is_null() && !fmt.is_null() && dc != 0 && GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() {
        let sz = measure_tooltip_on_graphics(g, label_font, key_font, fmt, spec, TextRenderingHintAntiAliasGridFit);
        GdipDeleteGraphics(g);
        return sz;
    }
    measure_tooltip_on_graphics(ptr::null_mut(), label_font, key_font, fmt, spec, TextRenderingHintAntiAliasGridFit)
}

fn clear_tooltip(st: &mut OverlayState) {
    st.hover_btn = None;
    st.color_hover = None;
    st.tooltip_spec = None;
    st.tooltip_anim = 0.0;
}

unsafe fn update_tooltip(st: &mut OverlayState) {
    let Some(sel_raw) = st.sel else {
        st.tooltip_spec = None;
        st.tooltip_anim = 0.0;
        return;
    };
    if st.drag != DragMode::None {
        st.tooltip_spec = None;
        st.tooltip_anim = 0.0;
        return;
    }
    let sel = sel_raw.normalized();
    let mon = active_monitor_bounds(st, sel);

    let target: Option<(TooltipSpec, RECT, TooltipSide, Option<RECT>, i32)> =
        if let Some(ci) = st.color_hover {
            if st.color_picker_open {
                color_picker_rects(st).and_then(|(cp_rect, swatches)| {
                    let sw = *swatches.get(ci)?;
                    let name = *PALETTE_NAMES.get(ci)?;
                    let swatch = *PALETTE.get(ci)?;
                    let anchor = RECT::new(sw.left, cp_rect.top, sw.right, cp_rect.bottom);
                    Some((
                        TooltipSpec { label: name, keys: Vec::new(), swatch: Some(swatch) },
                        anchor,
                        TooltipSide::Below,
                        None,
                        8,
                    ))
                })
            } else {
                None
            }
        } else if let Some(bi) = st.hover_btn {
            st.buttons.get(bi).and_then(|btn| {
                let spec = tooltip_spec_for_button(btn.kind, current_color(st), &st.toolbar_shortcuts)?;
                let side = tooltip_side_for_button(btn.kind);
                let avoid = if st.color_picker_open || st.color_picker_anim > 0.01 {
                    color_picker_rects(st).map(|(cp, _)| cp)
                } else {
                    None
                };
                Some((spec, btn.rect, side, avoid, BAR_PAD + 8))
            })
        } else {
            None
        };

    if let Some((spec, anchor, side, avoid, gap)) = target {
        let (tw, th) = measure_tooltip_size(
            st.bb_dc,
            st.tooltip_font,
            st.tooltip_key_font,
            st.tooltip_fmt,
            &spec,
        );
        st.tooltip_rect = compute_tooltip_rect(anchor, side, (tw, th), sel, mon, avoid, gap);
        st.tooltip_spec = Some(spec);
    }
}

fn active_monitor_bounds(st: &OverlayState, r: RECT) -> RECT {
    if st.hwnd == 0 {
        return RECT::new(0, 0, st.capture.width, st.capture.height);
    }
    let screen_pt = POINT {
        x: st.capture.vx + (r.left + r.right) / 2,
        y: st.capture.vy + r.bottom,
    };
    unsafe {
        let hmon = MonitorFromPoint(screen_pt, MONITOR_DEFAULTTONEAREST);
        if hmon != 0 {
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                rcMonitor: RECT::default(),
                rcWork: RECT::default(),
                dwFlags: 0,
            };
            if GetMonitorInfoW(hmon, &mut mi) != 0 {
                return RECT::new(
                    mi.rcMonitor.left - st.capture.vx,
                    mi.rcMonitor.top - st.capture.vy,
                    mi.rcMonitor.right - st.capture.vx,
                    mi.rcMonitor.bottom - st.capture.vy,
                );
            }
        }
    }
    RECT::new(0, 0, st.capture.width, st.capture.height)
}

fn action_bar_rect(r: RECT, mon: RECT) -> RECT {
    let act_w = BAR_PAD * 2 + 4 * ACT_BTN_SIZE + 3 * ACT_BTN_GAP;
    let act_h = ACT_BTN_SIZE + BAR_PAD * 2;
    let mut act_x = (r.right - act_w).max(mon.left + 4);
    if act_x + act_w > mon.right - 4 {
        act_x = (mon.right - act_w - 4).max(mon.left + 4);
    }
    let mut act_y = r.bottom + 8;
    if act_y + act_h > mon.bottom - 4 {
        act_y = (r.top - act_h - 8).max(mon.top + 4);
    }
    RECT::new(act_x, act_y, act_x + act_w, act_y + act_h)
}

fn active_text_color(st: &OverlayState) -> u32 {
    if st.text_active && st.text_edit_idx.is_some() {
        st.text_edit_color
    } else {
        current_color(st)
    }
}

fn active_text_size(st: &OverlayState) -> u32 {
    if st.text_active && st.text_edit_idx.is_some() {
        st.text_edit_size
    } else {
        st.text_size
    }
}

fn active_instruction_size(st: &OverlayState) -> u32 {
    if let Some(idx) = st.instruction_edit_idx {
        if let Some(Annotation::Instruction { size, .. }) = st.annotations.get(idx) {
            return (size.round() as u32).clamp(MIN_INSTRUCTION_SIZE, MAX_INSTRUCTION_SIZE);
        }
    }
    st.instruction_size
}

fn active_size_info(st: &OverlayState) -> Option<(u32, u32, u32, i32)> {
    if st.text_active || st.tool == Tool::Text {
        Some((active_text_size(st), MIN_TEXT_SIZE, MAX_TEXT_SIZE, TEXT_SIZE_STEP))
    } else if st.instruction_edit_idx.is_some() || st.tool == Tool::Instruction {
        Some((
            active_instruction_size(st),
            MIN_INSTRUCTION_SIZE,
            MAX_INSTRUCTION_SIZE,
            INSTRUCTION_SIZE_STEP,
        ))
    } else if st.tool == Tool::Marker {
        Some((st.marker_size, MIN_MARKER_SIZE, MAX_MARKER_SIZE, MARKER_SIZE_STEP))
    } else if matches!(st.tool, Tool::Pen | Tool::Line | Tool::Arrow | Tool::Rect) {
        Some((st.stroke_size, MIN_STROKE_SIZE, MAX_STROKE_SIZE, STROKE_SIZE_STEP))
    } else {
        None
    }
}

fn text_bar_visible(st: &OverlayState) -> bool {
    st.sel.is_some() && active_size_info(st).is_some()
}

fn blur_bar_visible(st: &OverlayState) -> bool {
    st.sel.is_some() && st.tool == Tool::Blur
}

fn aux_bar_rect(r: RECT, mon: RECT, w: i32) -> RECT {
    let act = action_bar_rect(r, mon);
    let h = BAR_PAD * 2 + ACT_BTN_SIZE;

    let mut x = act.left - w - 8;
    let mut y = act.top;
    if x < mon.left + 4 {
        x = (r.right - w).max(mon.left + 4);
        y = act.bottom + 8;
        if y + h > mon.bottom - 4 {
            y = (r.top - h - 8).max(mon.top + 4);
        }
    }
    RECT::new(x, y, x + w, y + h)
}

fn text_bar_rect(r: RECT, mon: RECT) -> RECT {
    let gap = 3;
    aux_bar_rect(r, mon, BAR_PAD * 2 + ACT_BTN_SIZE + gap + SIZE_READOUT_W + gap + ACT_BTN_SIZE)
}

fn blur_bar_rect(r: RECT, mon: RECT) -> RECT {
    let gap = 3;
    aux_bar_rect(r, mon, BAR_PAD * 2 + ACT_BTN_SIZE * 2 + gap)
}

fn rects_overlap(a: RECT, b: RECT) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

fn color_picker_rects(st: &OverlayState) -> Option<(RECT, Vec<RECT>)> {
    let r = st.sel?.normalized();
    let mon = active_monitor_bounds(st, r);
    let act = action_bar_rect(r, mon);
    let count = PALETTE.len() as i32;
    let swatch = 28;
    let gap = 7;
    let pad = 9;
    let w = pad * 2 + count * swatch + (count - 1) * gap;
    let h = pad * 2 + swatch;

    let mut x = (r.right - w).max(mon.left + 4);
    if x + w > mon.right - 4 {
        x = (mon.right - w - 4).max(mon.left + 4);
    }
    let mut y = act.bottom + 8;
    if text_bar_visible(st) {
        let tb = text_bar_rect(r, mon);
        if rects_overlap(RECT::new(x, y, x + w, y + h), tb) {
            y = tb.bottom + 8;
        }
    } else if blur_bar_visible(st) {
        let bb = blur_bar_rect(r, mon);
        if rects_overlap(RECT::new(x, y, x + w, y + h), bb) {
            y = bb.bottom + 8;
        }
    }
    if y + h > mon.bottom - 4 {
        y = (act.top - h - 8).max(mon.top + 4);
    }

    let mut swatches = Vec::with_capacity(PALETTE.len());
    for i in 0..PALETTE.len() {
        let sx = x + pad + (i as i32) * (swatch + gap);
        let sy = y + pad;
        swatches.push(RECT::new(sx, sy, sx + swatch, sy + swatch));
    }
    Some((RECT::new(x, y, x + w, y + h), swatches))
}

fn queue_dirty_full(st: &mut OverlayState) {
    let full = RECT::new(0, 0, st.capture.width, st.capture.height);
    st.dirty_rect = Some(full);
    st.dirty_pending = true;
}

fn queue_dirty_ui(st: &mut OverlayState) {
    compute_layout(st);
    let next = ui_bounds(st);
    let rect = match (st.prev_ui_rect, next) {
        (Some(a), Some(b)) => union_rect(a, b),
        (Some(a), None) => a,
        (None, Some(b)) => b,
        (None, None) => return,
    };
    let clamped = clamp_rect(rect, st.capture.width, st.capture.height);
    st.dirty_rect = Some(match st.dirty_rect {
        Some(prev) => union_rect(prev, clamped),
        None => clamped,
    });
    st.dirty_pending = true;
}

fn current_color(st: &OverlayState) -> u32 {
    st.custom_color
}

fn compute_layout(st: &mut OverlayState) {
    st.buttons.clear();
    let Some(sel_raw) = st.sel else { return };
    let r = sel_raw.normalized();
    if r.width() < 4 || r.height() < 4 {
        return;
    }

    let mon = active_monitor_bounds(st, r);

    let act_items = [ButtonKind::Copy, ButtonKind::Save, ButtonKind::AddToSet, ButtonKind::Close];
    let act = action_bar_rect(r, mon);
    for (i, kind) in act_items.iter().enumerate() {
        let bx = act.left + BAR_PAD + (i as i32) * (ACT_BTN_SIZE + ACT_BTN_GAP);
        let by = act.top + BAR_PAD;
        st.buttons.push(ToolbarButton {
            rect: RECT::new(bx, by, bx + ACT_BTN_SIZE, by + ACT_BTN_SIZE),
            kind: *kind,
            group: BarGroup::Action,
        });
    }

    let edit_items = [
        ButtonKind::Tool(Tool::Pen),
        ButtonKind::Tool(Tool::Blur),
        ButtonKind::Tool(Tool::Instruction),
        ButtonKind::Tool(Tool::Line),
        ButtonKind::Tool(Tool::Arrow),
        ButtonKind::Tool(Tool::Rect),
        ButtonKind::Tool(Tool::Marker),
        ButtonKind::Tool(Tool::Text),
        ButtonKind::Color,
        ButtonKind::Undo,
    ];
    let edit_w = EDIT_BTN_SIZE + BAR_PAD * 2;
    let edit_h = BAR_PAD * 2
        + (edit_items.len() as i32) * EDIT_BTN_SIZE
        + ((edit_items.len() as i32) - 1) * EDIT_BTN_GAP;
    let mut edit_x = r.right + 8;
    if edit_x + edit_w > mon.right - 4 {
        edit_x = (r.left - edit_w - 8).max(mon.left + 4);
    }
    let mut edit_y = r.bottom - edit_h;
    if edit_y < mon.top + 4 {
        edit_y = r.top.max(mon.top + 4);
    }
    if edit_y + edit_h > mon.bottom - 4 {
        edit_y = (mon.bottom - edit_h - 4).max(mon.top + 4);
    }
    for (i, kind) in edit_items.iter().enumerate() {
        let bx = edit_x + BAR_PAD;
        let by = edit_y + BAR_PAD + (i as i32) * (EDIT_BTN_SIZE + EDIT_BTN_GAP);
        st.buttons.push(ToolbarButton {
            rect: RECT::new(bx, by, bx + EDIT_BTN_SIZE, by + EDIT_BTN_SIZE),
            kind: *kind,
            group: BarGroup::Edit,
        });
    }

    if active_size_info(st).is_some() {
        let tb = text_bar_rect(r, mon);
        let gap = 3;
        let x0 = tb.left + BAR_PAD;
        let y0 = tb.top + BAR_PAD;
        st.buttons.push(ToolbarButton {
            rect: RECT::new(x0, y0, x0 + ACT_BTN_SIZE, y0 + ACT_BTN_SIZE),
            kind: ButtonKind::TextDec,
            group: BarGroup::Size,
        });
        let xr = x0 + ACT_BTN_SIZE + gap;
        st.buttons.push(ToolbarButton {
            rect: RECT::new(xr, y0, xr + SIZE_READOUT_W, y0 + ACT_BTN_SIZE),
            kind: ButtonKind::TextReadout,
            group: BarGroup::Size,
        });
        let xi = xr + SIZE_READOUT_W + gap;
        st.buttons.push(ToolbarButton {
            rect: RECT::new(xi, y0, xi + ACT_BTN_SIZE, y0 + ACT_BTN_SIZE),
            kind: ButtonKind::TextInc,
            group: BarGroup::Size,
        });
    } else if st.tool == Tool::Blur {
        let bb = blur_bar_rect(r, mon);
        let gap = 3;
        let x0 = bb.left + BAR_PAD;
        let y0 = bb.top + BAR_PAD;
        st.buttons.push(ToolbarButton {
            rect: RECT::new(x0, y0, x0 + ACT_BTN_SIZE, y0 + ACT_BTN_SIZE),
            kind: ButtonKind::BlurMosaic,
            group: BarGroup::BlurMode,
        });
        let xs = x0 + ACT_BTN_SIZE + gap;
        st.buttons.push(ToolbarButton {
            rect: RECT::new(xs, y0, xs + ACT_BTN_SIZE, y0 + ACT_BTN_SIZE),
            kind: ButtonKind::BlurSolid,
            group: BarGroup::BlurMode,
        });
    }
}

fn toolbar_panel_rect(buttons: &[ToolbarButton], group: BarGroup) -> Option<RECT> {
    let mut iter = buttons.iter().filter(|b| b.group == group);
    let first = iter.next()?;
    let (mut l, mut t, mut r, mut b) = (
        first.rect.left,
        first.rect.top,
        first.rect.right,
        first.rect.bottom,
    );
    for btn in iter {
        l = l.min(btn.rect.left);
        t = t.min(btn.rect.top);
        r = r.max(btn.rect.right);
        b = b.max(btn.rect.bottom);
    }
    Some(RECT::new(l - BAR_PAD, t - BAR_PAD, r + BAR_PAD, b + BAR_PAD))
}

fn point_dist_sq_to_rect(r: RECT, x: i32, y: i32) -> i64 {
    let cx = x.clamp(r.left, r.right) as i64;
    let cy = y.clamp(r.top, r.bottom) as i64;
    let dx = x as i64 - cx;
    let dy = y as i64 - cy;
    dx * dx + dy * dy
}

fn nearest_button_in_group(
    buttons: &[ToolbarButton],
    group: BarGroup,
    x: i32,
    y: i32,
) -> Option<usize> {
    buttons
        .iter()
        .enumerate()
        .filter(|(_, b)| b.group == group && b.kind != ButtonKind::TextReadout)
        .min_by_key(|(i, b)| (point_dist_sq_to_rect(b.rect, x, y), *i))
        .map(|(i, _)| i)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ToolbarHit {
    Button(usize),
    Consume,
}

fn hit_test_toolbar(
    buttons: &[ToolbarButton],
    sel: Option<RECT>,
    x: i32,
    y: i32,
) -> Option<ToolbarHit> {
    for (i, btn) in buttons.iter().enumerate() {
        if btn.rect.contains(x, y) {
            return Some(if btn.kind == ButtonKind::TextReadout {
                ToolbarHit::Consume
            } else {
                ToolbarHit::Button(i)
            });
        }
    }

    let groups = [BarGroup::Action, BarGroup::Edit, BarGroup::Size, BarGroup::BlurMode];
    for group in groups {
        if let Some(panel) = toolbar_panel_rect(buttons, group) {
            if panel.contains(x, y) {
                return nearest_button_in_group(buttons, group, x, y).map(ToolbarHit::Button);
            }
        }
    }

    if let Some(sel_raw) = sel {
        let r = sel_raw.normalized();
        if r.contains(x, y) || hit_test_resize(r, x, y) != DragMode::None {
            return None;
        }
    }
    groups
        .into_iter()
        .filter_map(|group| {
            let panel = toolbar_panel_rect(buttons, group)?;
            let halo = inflate_rect(panel, TOOLBAR_SIDE_HIT_PAD);
            halo.contains(x, y)
                .then(|| (point_dist_sq_to_rect(panel, x, y), group))
        })
        .min_by_key(|(d, _)| *d)
        .and_then(|(_, group)| nearest_button_in_group(buttons, group, x, y))
        .map(|i| {
            // Never trigger destructive Close from the outer side halo; consume safely instead.
            if buttons[i].kind == ButtonKind::Close {
                ToolbarHit::Consume
            } else {
                ToolbarHit::Button(i)
            }
        })
}

fn hit_test_resize(r: RECT, x: i32, y: i32) -> DragMode {
    let t = 7;
    let on_l = (x - r.left).abs() <= t && y >= r.top - t && y <= r.bottom + t;
    let on_r = (x - r.right).abs() <= t && y >= r.top - t && y <= r.bottom + t;
    let on_t = (y - r.top).abs() <= t && x >= r.left - t && x <= r.right + t;
    let on_b = (y - r.bottom).abs() <= t && x >= r.left - t && x <= r.right + t;

    match (on_l, on_r, on_t, on_b) {
        (true, _, true, _) => DragMode::ResizeNW,
        (_, true, true, _) => DragMode::ResizeNE,
        (true, _, _, true) => DragMode::ResizeSW,
        (_, true, _, true) => DragMode::ResizeSE,
        (true, _, _, _) => DragMode::ResizeW,
        (_, true, _, _) => DragMode::ResizeE,
        (_, _, true, _) => DragMode::ResizeN,
        (_, _, _, true) => DragMode::ResizeS,
        _ => DragMode::None,
    }
}

fn cursor_for_mode(mode: DragMode) -> *const u16 {
    match mode {
        DragMode::ResizeNW | DragMode::ResizeSE => IDC_SIZENWSE,
        DragMode::ResizeNE | DragMode::ResizeSW => IDC_SIZENESW,
        DragMode::ResizeE | DragMode::ResizeW => IDC_SIZEWE,
        DragMode::ResizeN | DragMode::ResizeS => IDC_SIZENS,
        DragMode::Moving
        | DragMode::MovingText
        | DragMode::MovingInstruction
        | DragMode::MovingInstructionTail => IDC_SIZEALL,
        _ => IDC_CROSS,
    }
}

fn can_move_text(tool: Tool) -> bool {
    matches!(tool, Tool::Select | Tool::Text)
}

fn can_move_instruction(tool: Tool) -> bool {
    matches!(tool, Tool::Select | Tool::Instruction)
}

fn is_editing_inline(st: &OverlayState) -> bool {
    st.text_active || st.instruction_edit_idx.is_some()
}

fn is_drawn_annotation_valid(ann: &Annotation) -> bool {
    match ann {
        Annotation::Blur { start, end, .. } => {
            (end.0 - start.0).abs() >= 3.0 && (end.1 - start.1).abs() >= 3.0
        }
        Annotation::Instruction { tail, .. } => tail.is_some(),
        _ => true,
    }
}

const INSTRUCTION_TAIL_HIT_R: f32 = 14.0;

#[derive(Clone, Copy, PartialEq, Debug)]
struct TailHandleStyle {
    radius: f32,
    fill_color: u32,
    halo_color: u32,
    halo_width: f32,
    ring_color: u32,
    ring_width: f32,
}

fn instruction_tail_handle_style(
    tool: Tool,
    hide_handles: bool,
    is_dragged: bool,
    is_hovered: bool,
) -> Option<TailHandleStyle> {
    if !can_move_instruction(tool) || hide_handles {
        return None;
    }
    if is_dragged {
        Some(TailHandleStyle {
            radius: 8.0,
            fill_color: 0x16_14141A,
            halo_color: 0xEE_111115,
            halo_width: 3.2,
            ring_color: 0xFF_FFFFFF,
            ring_width: 2.0,
        })
    } else if is_hovered {
        Some(TailHandleStyle {
            radius: 7.0,
            fill_color: 0x16_14141A,
            halo_color: 0xE0_111115,
            halo_width: 3.0,
            ring_color: 0xFA_FFFFFF,
            ring_width: 1.8,
        })
    } else {
        Some(TailHandleStyle {
            radius: 6.0,
            fill_color: 0x14_14141A,
            halo_color: 0xC8_111115,
            halo_width: 2.6,
            ring_color: 0xEC_FFFFFF,
            ring_width: 1.5,
        })
    }
}

fn instruction_tail_hit_radius(size: f32) -> f32 {
    (size * 0.42).max(INSTRUCTION_TAIL_HIT_R)
}

unsafe fn draw_instruction_tail_handle(
    g: *mut GpGraphics,
    tip: (f32, f32),
    size: f32,
    style: TailHandleStyle,
) {
    let k = (size.clamp(24.0, 72.0) / 30.0).sqrt().clamp(1.0, 1.35);
    let r = style.radius * k;
    let d = r * 2.0;
    let x = tip.0 - r;
    let y = tip.1 - r;
    let mut fbr: *mut GpBrush = ptr::null_mut();
    if GdipCreateSolidFill(style.fill_color, &mut fbr) == 0 && !fbr.is_null() {
        GdipFillEllipse(g, fbr, x, y, d, d);
        GdipDeleteBrush(fbr);
    }
    let mut halo: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(style.halo_color, style.halo_width, UnitPixel, &mut halo) == 0 && !halo.is_null() {
        GdipDrawEllipse(g, halo, x, y, d, d);
        GdipDeletePen(halo);
    }
    let mut ring: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(style.ring_color, style.ring_width, UnitPixel, &mut ring) == 0 && !ring.is_null() {
        GdipDrawEllipse(g, ring, x, y, d, d);
        GdipDeletePen(ring);
    }
}

fn hit_test_instruction_badge(annotations: &[Annotation], x: i32, y: i32) -> Option<usize> {
    let xf = x as f32;
    let yf = y as f32;
    for (i, ann) in annotations.iter().enumerate().rev() {
        let Annotation::Instruction { num, pos, size, .. } = ann else { continue };
        let b = instruction_badge_rect(*pos, *num, *size);
        if point_in_box(xf, yf, (b.0 - 4.0, b.1 - 4.0, b.2 + 8.0, b.3 + 8.0)) {
            return Some(i);
        }
    }
    None
}

fn hit_test_instruction_tail(annotations: &[Annotation], x: i32, y: i32) -> Option<usize> {
    let xf = x as f32;
    let yf = y as f32;
    for (i, ann) in annotations.iter().enumerate().rev() {
        let Annotation::Instruction { tail: Some(t), size, .. } = ann else { continue };
        if (xf - t.0).hypot(yf - t.1) <= instruction_tail_hit_radius(*size) {
            return Some(i);
        }
    }
    None
}

fn move_instruction_tail(
    annotations: &mut [Annotation],
    idx: usize,
    x: f32,
    y: f32,
    bounds: (i32, i32),
) -> bool {
    let Some(Annotation::Instruction { pos, tail, .. }) = annotations.get_mut(idx) else {
        return false;
    };
    let nx = x.clamp(0.0, bounds.0 as f32);
    let ny = y.clamp(0.0, bounds.1 as f32);
    let dist = (nx - pos.0).hypot(ny - pos.1);
    let next = if dist > INSTRUCTION_TAIL_MIN { Some((nx, ny)) } else { None };
    if *tail == next {
        return false;
    }
    *tail = next;
    true
}

unsafe fn hit_test_instruction_bubble(st: &OverlayState, x: i32, y: i32) -> Option<usize> {
    let crop = st
        .sel
        .map(|s| {
            let n = s.normalized();
            (n.left as f32, n.top as f32, n.width() as f32, n.height() as f32)
        })
        .unwrap_or((0.0, 0.0, st.capture.width as f32, st.capture.height as f32));
    let mut g: *mut GpGraphics = ptr::null_mut();
    let created = st.bb_dc != 0 && GdipCreateFromHDC(st.bb_dc, &mut g) == 0 && !g.is_null();
    let bubbles = layout_instruction_bubbles(if created { g } else { ptr::null_mut() }, &st.annotations, crop);
    if created {
        GdipDeleteGraphics(g);
    }
    bubbles
        .into_iter()
        .rev()
        .find(|(_, l)| point_in_box(x as f32, y as f32, l.box_rect))
        .map(|(idx, _)| idx)
}

fn move_instruction_annotation(
    annotations: &mut [Annotation],
    idx: usize,
    origin: (f32, f32),
    tail_origin: Option<(f32, f32)>,
    delta: (f32, f32),
    bounds: (i32, i32),
) -> bool {
    let Some(Annotation::Instruction { pos, tail, .. }) = annotations.get_mut(idx) else {
        return false;
    };
    let next = (
        (origin.0 + delta.0).clamp(0.0, bounds.0 as f32),
        (origin.1 + delta.1).clamp(0.0, bounds.1 as f32),
    );
    if *pos == next {
        return false;
    }
    let applied = (next.0 - origin.0, next.1 - origin.1);
    *pos = next;
    *tail = tail_origin.map(|t| (t.0 + applied.0, t.1 + applied.1));
    true
}

fn begin_instruction_drag(st: &mut OverlayState, idx: usize, x: i32, y: i32) -> bool {
    let Some(Annotation::Instruction { pos, tail, .. }) = st.annotations.get(idx) else {
        return false;
    };
    let (origin, tail_origin) = (*pos, *tail);
    clear_tooltip(st);
    st.drag = DragMode::MovingInstruction;
    st.drag_instruction_idx = Some(idx);
    st.drag_instruction_origin = origin;
    st.drag_instruction_tail_origin = tail_origin;
    st.drag_start = (x, y);
    st.hover_instruction = Some(idx);
    st.hover_instruction_tail = None;
    queue_dirty_ui(st);
    true
}

fn begin_instruction_tail_drag(st: &mut OverlayState, idx: usize, x: i32, y: i32) -> bool {
    if !matches!(st.annotations.get(idx), Some(Annotation::Instruction { tail: Some(_), .. })) {
        return false;
    }
    clear_tooltip(st);
    st.drag = DragMode::MovingInstructionTail;
    st.drag_instruction_idx = Some(idx);
    st.drag_start = (x, y);
    st.hover_instruction = None;
    st.hover_instruction_tail = Some(idx);
    queue_dirty_ui(st);
    true
}

fn instruction_input_rect(st: &OverlayState, idx: usize) -> Option<RECT> {
    let Annotation::Instruction { num, pos, size, .. } = st.annotations.get(idx)? else {
        return None;
    };
    let badge = instruction_badge_rect(*pos, *num, *size);
    let anchor = RECT::new(
        badge.0.floor() as i32,
        badge.1.floor() as i32,
        (badge.0 + badge.2).ceil() as i32,
        (badge.1 + badge.3).ceil() as i32,
    );
    let est_text_w = (st.text_buf.chars().count() as i32) * 8 + 16;
    let w = (54 + est_text_w).clamp(240, 380);
    let h = 38;
    let gap = 8;
    let margin = 4;
    let vw = st.capture.width;
    let vh = st.capture.height;
    let cy = (anchor.top + anchor.bottom) / 2;
    let cx = (anchor.left + anchor.right) / 2;

    let candidates = [
        (anchor.right + gap, cy - h / 2),
        (anchor.left - gap - w, cy - h / 2),
        (cx - w / 2, anchor.bottom + gap),
        (cx - w / 2, anchor.top - gap - h),
    ];
    for (x, y) in candidates {
        if x >= margin && y >= margin && x + w <= vw - margin && y + h <= vh - margin {
            return Some(RECT::new(x, y, x + w, y + h));
        }
    }
    let x = (anchor.right + gap).clamp(margin, (vw - margin - w).max(margin));
    let y = (cy - h / 2).clamp(margin, (vh - margin - h).max(margin));
    Some(RECT::new(x, y, x + w, y + h))
}

fn start_instruction_edit(st: &mut OverlayState, idx: usize) {
    commit_active_edit(st);
    let Some(Annotation::Instruction { comment, .. }) = st.annotations.get(idx) else {
        return;
    };
    st.instruction_edit_orig = comment.clone();
    st.text_buf = comment.clone();
    st.text_cursor = st.text_buf.len();
    st.text_blink = 0.0;
    st.pending_surrogate = None;
    st.instruction_edit_idx = Some(idx);
    st.hover_instruction = None;
    st.hover_instruction_tail = None;
    st.hover_text = None;
    queue_dirty_ui(st);
}

fn commit_active_edit(st: &mut OverlayState) {
    commit_text_edit(st);
    let Some(idx) = st.instruction_edit_idx.take() else { return };
    st.pending_surrogate = None;
    st.instruction_edit_orig.clear();
    let collapsed = st.text_buf.split_whitespace().collect::<Vec<_>>().join(" ");
    st.text_buf.clear();
    st.text_cursor = 0;
    if let Some(Annotation::Instruction { comment, .. }) = st.annotations.get_mut(idx) {
        *comment = collapsed;
    }
    queue_dirty_ui(st);
}

fn cancel_active_edit(st: &mut OverlayState) {
    cancel_text_edit(st);
    let Some(idx) = st.instruction_edit_idx.take() else { return };
    st.pending_surrogate = None;
    st.text_buf.clear();
    st.text_cursor = 0;
    let orig = std::mem::take(&mut st.instruction_edit_orig);
    if let Some(Annotation::Instruction { comment, .. }) = st.annotations.get_mut(idx) {
        *comment = orig;
    }
    queue_dirty_ui(st);
}

unsafe fn draw_instruction_input(g: *mut GpGraphics, st: &OverlayState, idx: usize) {
    let (Some(Annotation::Instruction { num, color, .. }), Some(rc)) =
        (st.annotations.get(idx), instruction_input_rect(st, idx))
    else {
        return;
    };
    let xf = rc.left as f32;
    let yf = rc.top as f32;
    let wf = rc.width() as f32;
    let hf = rc.height() as f32;
    fill_round(g, xf - 2.0, yf + 5.0, wf + 4.0, hf + 1.0, 11.0, with_alpha(0x00_000000, 0.08));
    fill_round(g, xf - 1.0, yf + 3.0, wf + 2.0, hf, 10.0, with_alpha(0x00_000000, 0.14));
    fill_round(g, xf, yf, wf, hf, 9.0, 0xFA_16161B);
    stroke_round(g, RectF::new(xf, yf, wf, hf), 9.0, 0xF2_3E3E4A, 1.0);
    let mut sheen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(0x1C_FFFFFF, 1.0, UnitPixel, &mut sheen) == 0 && !sheen.is_null() {
        GdipDrawLine(g, sheen, xf + 9.0, yf + 1.0, xf + wf - 9.0, yf + 1.0);
        GdipDeletePen(sheen);
    }

    let chip_h = 24.0f32;
    let label = num.to_string();
    let chip_w = if label.len() <= 2 { chip_h } else { chip_h + (label.len() as f32 - 2.0) * 7.0 };
    let chip_x = xf + 7.0;
    let chip_y = yf + (hf - chip_h) * 0.5;
    fill_round(g, chip_x, chip_y, chip_w, chip_h, chip_h * 0.5, *color);
    let (cfam, cfont) = create_geist_font(12.5, true);
    let cfmt = create_typographic_format();
    if !cfont.is_null() && !cfmt.is_null() {
        let _ = GdipSetStringFormatAlign(cfmt, StringAlignmentCenter);
        let _ = GdipSetStringFormatLineAlign(cfmt, StringAlignmentCenter);
        let wl: Vec<u16> = label.encode_utf16().collect();
        let crc = RectF::new(chip_x, chip_y + 0.5, chip_w, chip_h);
        let mut cbr: *mut GpBrush = ptr::null_mut();
        if GdipCreateSolidFill(contrast_text_color(*color), &mut cbr) == 0 && !cbr.is_null() {
            GdipDrawString(g, wl.as_ptr(), wl.len() as i32, cfont, &crc, cfmt, cbr);
            GdipDeleteBrush(cbr);
        }
    }
    if !cfmt.is_null() { GdipDeleteStringFormat(cfmt); }
    if !cfont.is_null() { GdipDeleteFont(cfont); }
    if !cfam.is_null() { GdipDeleteFontFamily(cfam); }

    let tx = chip_x + chip_w + 9.0;
    let tw = (xf + wf - 12.0 - tx).max(16.0);
    let (tfam, tfont) = create_geist_font(14.0, false);
    let tfmt = create_typographic_format();
    if !tfont.is_null() && !tfmt.is_null() {
        let _ = GdipSetStringFormatAlign(tfmt, StringAlignmentNear);
        let _ = GdipSetStringFormatLineAlign(tfmt, StringAlignmentCenter);
        let mut state = 0u32;
        let _ = GdipSaveGraphics(g, &mut state);
        let _ = GdipSetClipRectI(g, tx.floor() as i32, rc.top, tw.ceil() as i32, rc.height(), CombineModeIntersect);
        let clamped = st.text_cursor.min(st.text_buf.len());
        let prefix = &st.text_buf[..clamped];
        let caret_offset = if prefix.is_empty() {
            0.0
        } else {
            let wp: Vec<u16> = prefix.encode_utf16().collect();
            let layout = RectF::new(0.0, 0.0, 10000.0, 100.0);
            let mut bbox = RectF::new(0.0, 0.0, 0.0, 0.0);
            if GdipMeasureString(g, wp.as_ptr(), wp.len() as i32, tfont, &layout, tfmt, &mut bbox, ptr::null_mut(), ptr::null_mut()) == 0 {
                bbox.width.max(0.0)
            } else {
                0.0
            }
        };
        let scroll_x = if st.text_buf.is_empty() { 0.0 } else { (caret_offset - tw + 6.0).max(0.0) };
        let draw_str = if st.text_buf.is_empty() { "Instruction text" } else { st.text_buf.as_str() };
        let fg = if st.text_buf.is_empty() { 0xFF_8E8EA0 } else { 0xFF_FAFAFA };
        let wl: Vec<u16> = draw_str.encode_utf16().collect();
        let trc = RectF::new(tx - scroll_x, yf, 10000.0, hf);
        let mut tbr: *mut GpBrush = ptr::null_mut();
        if GdipCreateSolidFill(fg, &mut tbr) == 0 && !tbr.is_null() {
            GdipDrawString(g, wl.as_ptr(), wl.len() as i32, tfont, &trc, tfmt, tbr);
            GdipDeleteBrush(tbr);
        }
        if (st.text_blink % 1.0) < 0.55 {
            let cx = tx + caret_offset - scroll_x;
            fill_round(g, cx, yf + (hf - 18.0) * 0.5, 1.8, 18.0, 0.9, 0xFF_FAFAFA);
        }
        let _ = GdipRestoreGraphics(g, state);
    }
    if !tfmt.is_null() { GdipDeleteStringFormat(tfmt); }
    if !tfont.is_null() { GdipDeleteFont(tfont); }
    if !tfam.is_null() { GdipDeleteFontFamily(tfam); }
}

fn point_in_box(x: f32, y: f32, rect: (f32, f32, f32, f32)) -> bool {
    x >= rect.0 && x <= rect.0 + rect.2 && y >= rect.1 && y <= rect.1 + rect.3
}

fn clamp_text_pos(pos: (f32, f32), box_size: (f32, f32), vw: i32, vh: i32) -> (f32, f32) {
    let max_x = ((vw as f32) - box_size.0).max(0.0);
    let max_y = ((vh as f32) - box_size.1).max(0.0);
    (pos.0.clamp(0.0, max_x), pos.1.clamp(0.0, max_y))
}

fn move_text_annotation(
    annotations: &mut [Annotation],
    idx: usize,
    origin: (f32, f32),
    box_size: (f32, f32),
    delta: (f32, f32),
    bounds: (i32, i32),
) -> bool {
    let Some(Annotation::Text { pos, .. }) = annotations.get_mut(idx) else {
        return false;
    };
    let next = clamp_text_pos((origin.0 + delta.0, origin.1 + delta.1), box_size, bounds.0, bounds.1);
    if *pos == next {
        return false;
    }
    *pos = next;
    true
}

unsafe fn hit_test_text(st: &OverlayState, x: i32, y: i32) -> Option<(usize, (f32, f32, f32, f32))> {
    if !can_move_text(st.tool) {
        return None;
    }
    let mut g: *mut GpGraphics = ptr::null_mut();
    let mut tried_g = false;
    let mut hit = None;
    for (i, ann) in st.annotations.iter().enumerate().rev() {
        let Annotation::Text { pos, text, size, .. } = ann else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        let coarse = estimate_text_pill_bounds(*pos, text, *size, false);
        if !coarse.contains(x, y) {
            continue;
        }
        if !tried_g {
            tried_g = true;
            if st.bb_dc != 0 && GdipCreateFromHDC(st.bb_dc, &mut g) == 0 && !g.is_null() {
                GdipSetTextRenderingHint(g, TextRenderingHintClearTypeGridFit);
            } else {
                g = ptr::null_mut();
            }
        }
        let rect = if !g.is_null() {
            measure_text_pill_rect(g, *pos, text, *size)
        } else {
            (
                pos.0,
                pos.1,
                (coarse.right - coarse.left - 34).max(1) as f32,
                (coarse.bottom - coarse.top - 36).max(1) as f32,
            )
        };
        if point_in_box(x as f32, y as f32, rect) {
            hit = Some((i, rect));
            break;
        }
    }
    if !g.is_null() {
        GdipDeleteGraphics(g);
    }
    hit
}

fn begin_text_drag(st: &mut OverlayState, idx: usize, box_size: (f32, f32), x: i32, y: i32) -> bool {
    let Some(Annotation::Text { pos, .. }) = st.annotations.get(idx) else {
        return false;
    };
    let origin = *pos;
    clear_tooltip(st);
    st.drag = DragMode::MovingText;
    st.drag_text_idx = Some(idx);
    st.drag_text_origin = origin;
    st.drag_text_size = box_size;
    st.drag_start = (x, y);
    st.hover_text = Some(idx);
    queue_dirty_ui(st);
    true
}

unsafe fn refresh_hover_text_at_cursor(st: &mut OverlayState) {
    if st.text_active || st.drag != DragMode::None || !can_move_text(st.tool) {
        st.hover_text = None;
        return;
    }
    let mut pt = POINT::default();
    if GetCursorPos(&mut pt) == 0 {
        st.hover_text = None;
        return;
    }
    let x = pt.x - st.capture.vx;
    let y = pt.y - st.capture.vy;
    let over_btn = matches!(hit_test_toolbar(&st.buttons, st.sel, x, y), Some(ToolbarHit::Button(_)));
    let over_cp = st.color_picker_open
        && color_picker_rects(st).map(|(cp, _)| cp.contains(x, y)).unwrap_or(false);
    if over_btn || over_cp {
        st.hover_text = None;
        return;
    }
    st.hover_text = hit_test_text(st, x, y).map(|(i, _)| i);
}

fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 {
        i -= 1;
        if s.is_char_boundary(i) {
            return i;
        }
    }
    0
}

fn next_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    if i >= s.len() {
        return s.len();
    }
    i += 1;
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

fn commit_text_annotation(
    annotations: &mut Vec<Annotation>,
    ann_anim: &mut Vec<f32>,
    edit_idx: Option<usize>,
    pos: (f32, f32),
    raw_text: &str,
    color: u32,
    size: f32,
) {
    let text = raw_text.trim_end_matches('\n').trim().to_string();
    if let Some(idx) = edit_idx {
        if idx < annotations.len() {
            if text.is_empty() {
                annotations.remove(idx);
                if idx < ann_anim.len() {
                    ann_anim.remove(idx);
                }
            } else {
                annotations[idx] = Annotation::Text {
                    pos,
                    text,
                    color,
                    size,
                };
            }
        }
    } else if !text.is_empty() {
        annotations.push(Annotation::Text {
            pos,
            text,
            color,
            size,
        });
        ann_anim.push(0.0);
    }
}

fn start_text_edit(st: &mut OverlayState, x: i32, y: i32) {
    commit_active_edit(st);
    st.hover_text = None;
    st.text_active = true;
    st.text_edit_idx = None;
    st.text_pos = (x as f32, y as f32);
    st.text_buf.clear();
    st.text_cursor = 0;
    st.text_blink = 0.0;
    st.pending_surrogate = None;
    queue_dirty_ui(st);
}

fn adjusted_text_index_after_commit(
    edit_idx: Option<usize>,
    raw_buf: &str,
    target_idx: usize,
) -> Option<usize> {
    let trimmed_empty = raw_buf.trim_end_matches('\n').trim().is_empty();
    if let Some(prev) = edit_idx {
        if trimmed_empty {
            if prev == target_idx {
                return None;
            }
            if prev < target_idx {
                return Some(target_idx - 1);
            }
        }
    }
    Some(target_idx)
}

fn start_existing_text_edit(st: &mut OverlayState, idx: usize) {
    if st.text_active && st.text_edit_idx == Some(idx) {
        return;
    }
    let Some(Annotation::Text { pos, text, color, size }) = st.annotations.get(idx) else {
        return;
    };
    let (pos, text, color, size) = (*pos, text.clone(), *color, *size);
    if is_editing_inline(st) {
        let adj = adjusted_text_index_after_commit(st.text_edit_idx, &st.text_buf, idx);
        commit_active_edit(st);
        let Some(adj_idx) = adj else { return };
        if !matches!(st.annotations.get(adj_idx), Some(Annotation::Text { .. })) {
            return;
        }
        st.text_edit_idx = Some(adj_idx);
    } else {
        st.text_edit_idx = Some(idx);
    }
    st.hover_text = None;
    st.text_active = true;
    st.text_edit_color = color;
    st.text_edit_size = (size.round() as u32).clamp(MIN_TEXT_SIZE, MAX_TEXT_SIZE);
    st.text_pos = pos;
    st.text_cursor = text.len();
    st.text_buf = text;
    st.text_blink = 0.0;
    st.pending_surrogate = None;
    queue_dirty_ui(st);
}

fn commit_text_edit(st: &mut OverlayState) {
    if !st.text_active {
        return;
    }
    let edit_idx = st.text_edit_idx.take();
    let color = if edit_idx.is_some() { st.text_edit_color } else { current_color(st) };
    let size = if edit_idx.is_some() { st.text_edit_size } else { st.text_size };
    st.text_active = false;
    st.pending_surrogate = None;
    let raw = std::mem::take(&mut st.text_buf);
    st.text_cursor = 0;
    commit_text_annotation(
        &mut st.annotations,
        &mut st.ann_anim,
        edit_idx,
        st.text_pos,
        &raw,
        color,
        size as f32,
    );
    st.hover_text = None;
    queue_dirty_ui(st);
}

fn cancel_text_edit(st: &mut OverlayState) {
    if !st.text_active {
        return;
    }
    st.text_active = false;
    st.text_edit_idx = None;
    st.pending_surrogate = None;
    st.text_buf.clear();
    st.text_cursor = 0;
    queue_dirty_ui(st);
}

fn adjust_active_size(st: &mut OverlayState, dir: i32) {
    if dir == 0 {
        return;
    }
    if st.text_active && st.text_edit_idx.is_some() {
        let next = (st.text_edit_size as i32 + dir * TEXT_SIZE_STEP)
            .clamp(MIN_TEXT_SIZE as i32, MAX_TEXT_SIZE as i32) as u32;
        if next != st.text_edit_size {
            st.text_edit_size = next;
            st.text_blink = 0.0;
            queue_dirty_ui(st);
        }
    } else if st.text_active || st.tool == Tool::Text {
        let next = (st.text_size as i32 + dir * TEXT_SIZE_STEP)
            .clamp(MIN_TEXT_SIZE as i32, MAX_TEXT_SIZE as i32) as u32;
        if next != st.text_size {
            st.text_size = next;
            st.text_blink = 0.0;
            (st.on_text_size_changed)(next);
            queue_dirty_ui(st);
        }
    } else if let Some(idx) = st.instruction_edit_idx {
        if let Some(Annotation::Instruction { size, .. }) = st.annotations.get_mut(idx) {
            let cur = (size.round() as i32)
                .clamp(MIN_INSTRUCTION_SIZE as i32, MAX_INSTRUCTION_SIZE as i32);
            let next = (cur + dir * INSTRUCTION_SIZE_STEP)
                .clamp(MIN_INSTRUCTION_SIZE as i32, MAX_INSTRUCTION_SIZE as i32) as u32;
            if next as f32 != *size {
                *size = next as f32;
                st.instruction_size = next;
                (st.on_instruction_size_changed)(next);
                queue_dirty_ui(st);
            }
        }
    } else if st.tool == Tool::Instruction {
        let next = (st.instruction_size as i32 + dir * INSTRUCTION_SIZE_STEP)
            .clamp(MIN_INSTRUCTION_SIZE as i32, MAX_INSTRUCTION_SIZE as i32) as u32;
        if next != st.instruction_size {
            st.instruction_size = next;
            (st.on_instruction_size_changed)(next);
            queue_dirty_ui(st);
        }
    } else if st.tool == Tool::Marker {
        let next = (st.marker_size as i32 + dir * MARKER_SIZE_STEP)
            .clamp(MIN_MARKER_SIZE as i32, MAX_MARKER_SIZE as i32) as u32;
        if next != st.marker_size {
            st.marker_size = next;
            (st.on_marker_size_changed)(next);
            queue_dirty_ui(st);
        }
    } else if matches!(st.tool, Tool::Pen | Tool::Line | Tool::Arrow | Tool::Rect) {
        let next = (st.stroke_size as i32 + dir * STROKE_SIZE_STEP)
            .clamp(MIN_STROKE_SIZE as i32, MAX_STROKE_SIZE as i32) as u32;
        if next != st.stroke_size {
            st.stroke_size = next;
            (st.on_stroke_size_changed)(next);
            queue_dirty_ui(st);
        }
    }
}

unsafe fn read_clipboard_text(hwnd: HWND) -> Option<String> {
    if OpenClipboard(hwnd) == 0 {
        return None;
    }
    let mut out = None;
    let hmem = GetClipboardData(CF_UNICODETEXT);
    if hmem != 0 {
        let p = GlobalLock(hmem) as *const u16;
        if !p.is_null() {
            let max_u16 = GlobalSize(hmem) / 2;
            let mut len = 0usize;
            while len < max_u16 && *p.add(len) != 0 {
                len += 1;
            }
            let raw = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            let clean = raw.replace("\r\n", "\n").replace('\r', "\n");
            if !clean.is_empty() {
                out = Some(clean);
            }
            GlobalUnlock(hmem);
        }
    }
    CloseClipboard();
    out
}

unsafe fn do_copy() {
    STATE.with(|s| {
        if let Ok(mut borrow) = s.try_borrow_mut() {
            if let Some(st) = borrow.as_mut() {
                commit_active_edit(st);
            }
        }
    });
    let payload = STATE.with(|s| {
        let mut borrow = s.try_borrow_mut().ok()?;
        let st = borrow.as_mut()?;
        let r = st.sel?.normalized();
        if r.width() < 2 || r.height() < 2 {
            return None;
        }
        let composed = st.capture.compose_region(r, &st.annotations);
        Some((st.owner_hwnd, st.on_notify, st.on_selection_saved, r, composed))
    });

    let Some((owner, notify, on_sel_saved, sel_rect, composed)) = payload else { return };
    let (bgra, w, h) = match composed {
        Ok(v) => v,
        Err(e) => {
            notify("Cishot error".into(), e, NIIF_ERROR);
            return;
        }
    };

    match copy_bgra_reliable(owner, &bgra, w, h) {
        Ok(rep) => {
            let fmt = match (rep.wrote_dib, rep.wrote_png) {
                (true, true) => "DIB+PNG",
                (true, false) => "DIB",
                _ => "PNG",
            };
            let mut msg = if rep.attempts > 1 {
                format!("Copied {}x{} ({}, retry #{})", w, h, fmt, rep.attempts)
            } else {
                format!("Copied {}x{} ({})", w, h, fmt)
            };
            if rep.exceeds_win_history_limit() {
                msg.push_str(" · >4 MB, Win+V may skip");
            }
            on_sel_saved(sel_rect);
            close_overlay();
            notify("Cishot".into(), msg, NIIF_INFO);
        }
        Err(e) => {
            notify("Cishot copy failed".into(), e, NIIF_ERROR);
        }
    }
}

unsafe fn do_add_to_set() {
    STATE.with(|s| {
        if let Ok(mut borrow) = s.try_borrow_mut() {
            if let Some(st) = borrow.as_mut() {
                commit_active_edit(st);
            }
        }
    });
    let payload = STATE.with(|s| {
        let mut borrow = s.try_borrow_mut().ok()?;
        let st = borrow.as_mut()?;
        let r = st.sel?.normalized();
        if r.width() < 2 || r.height() < 2 {
            return None;
        }
        let comment_count = st
            .annotations
            .iter()
            .filter(|a| matches!(a, Annotation::Instruction { comment, .. } if !comment.trim().is_empty()))
            .count();
        let dpi = GetDpiForWindow(st.hwnd);
        let scale = if dpi > 0 { (dpi as f32 / 96.0).clamp(1.0, 3.0) } else { 1.0 };
        let anchor_pt = POINT {
            x: st.capture.vx + r.left + r.width() / 2,
            y: st.capture.vy + r.top + r.height() / 2,
        };
        let composed = st.capture.compose_region(r, &st.annotations);
        Some((st.on_notify, st.on_selection_saved, st.on_add_to_set, r, scale, comment_count, anchor_pt, composed))
    });
    let Some((notify, on_sel_saved, on_add_to_set, sel_rect, scale, comment_count, anchor_pt, composed)) = payload else {
        return;
    };
    let (bgra, w, h) = match composed {
        Ok(v) => v,
        Err(e) => {
            notify("Cishot error".into(), e, NIIF_ERROR);
            return;
        }
    };
    on_sel_saved(sel_rect);
    close_overlay();
    on_add_to_set(SnapshotPayload {
        bgra,
        width: w,
        height: h,
        scale,
        comment_count,
        anchor_pt,
    });
}

unsafe fn do_save() {
    STATE.with(|s| {
        if let Ok(mut borrow) = s.try_borrow_mut() {
            if let Some(st) = borrow.as_mut() {
                commit_active_edit(st);
            }
        }
    });
    let payload = STATE.with(|s| {
        let mut borrow = s.try_borrow_mut().ok()?;
        let st = borrow.as_mut()?;
        let r = st.sel?.normalized();
        if r.width() < 2 || r.height() < 2 {
            return None;
        }
        let composed = st.capture.compose_region(r, &st.annotations);
        Some((st.on_notify, st.on_selection_saved, st.save_format, st.save_dir.clone(), r, composed))
    });

    let Some((notify, on_sel_saved, save_format, save_dir, sel_rect, composed)) = payload else { return };
    let (bgra, w, h) = match composed {
        Ok(v) => v,
        Err(e) => {
            notify("Cishot error".into(), e, NIIF_ERROR);
            return;
        }
    };

    let dir = if save_dir.is_empty() {
        crate::config::default_save_dir()
    } else {
        save_dir
    };
    if !dir.is_empty() {
        if let Err(e) = std::fs::create_dir_all(&dir) {
            notify("Cishot error".into(), format!("Could not create save folder: {}", e), NIIF_ERROR);
            return;
        }
    }
    let filename = crate::config::next_screenshot_name(&dir, save_format.ext());
    let full_path = if dir.is_empty() {
        std::path::PathBuf::from(&filename)
    } else {
        std::path::PathBuf::from(&dir).join(&filename)
    };
    let path_str = full_path.to_string_lossy().to_string();

    // Direct save at highest quality (100 for JPEG; lossless for PNG/BMP) without confirmation dialog
    match save_bgra_to_file_with_quality(&bgra, w, h, &path_str, 100) {
        Ok(()) => {
            on_sel_saved(sel_rect);
            close_overlay();
            notify("Cishot saved".into(), path_str, NIIF_INFO);
        }
        Err(e) => {
            notify("Cishot save failed".into(), e, NIIF_ERROR);
        }
    }
}

unsafe fn draw_overlay(st: &mut OverlayState, hdc: HDC, paint_rc: RECT) {
    let vw = st.capture.width;
    let vh = st.capture.height;
    let clip = clamp_rect(paint_rc, vw, vh);
    let cw = clip.width();
    let ch = clip.height();
    if cw <= 0 || ch <= 0 {
        return;
    }
    let dc = st.bb_dc;
    let src_dc = st.src_dc;

    SelectObject(src_dc, st.capture.hbmp_dim);
    BitBlt(dc, clip.left, clip.top, cw, ch, src_dc, clip.left, clip.top, SRCCOPY);

    if let Some(sel_raw) = st.sel {
        let r = sel_raw.normalized();
        let il = r.left.max(clip.left);
        let it = r.top.max(clip.top);
        let ir = r.right.min(clip.right);
        let ib = r.bottom.min(clip.bottom);
        if ir > il && ib > it {
            SelectObject(src_dc, st.capture.hbmp_full);
            BitBlt(dc, il, it, ir - il, ib - it, src_dc, il, it, SRCCOPY);
        }
    }

    compute_layout(st);
    st.prev_ui_rect = ui_bounds(st);

    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() {
        GdipSetClipRectI(g, clip.left, clip.top, cw, ch, COMBINE_MODE_REPLACE);
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        GdipSetTextRenderingHint(g, TextRenderingHintClearTypeGridFit);

        let src = if st.capture.pixels.is_empty() {
            None
        } else {
            Some(PixelSource {
                pixels: &st.capture.pixels,
                width: vw,
                height: vh,
            })
        };
        let crop = st.sel.map(|s| {
            let n = s.normalized();
            (n.left as f32, n.top as f32, n.width() as f32, n.height() as f32)
        });
        render_annotations_with_context(
            g,
            &st.annotations,
            &RenderContext {
                ox: 0.0,
                oy: 0.0,
                src,
                crop,
                hide_instruction_idx: st.instruction_edit_idx,
                hide_text_idx: st.text_edit_idx,
                draw_instruction_bubbles: true,
            },
        );
        for (i, ann) in st.annotations.iter().enumerate() {
            if st.text_edit_idx == Some(i) {
                continue;
            }
            let p = st.ann_anim.get(i).copied().unwrap_or(1.0);
            if p < 0.999 {
                draw_annotation_pulse(g, ann, p);
            }
        }
        let frame_text_idx = if st.drag == DragMode::MovingText {
            st.drag_text_idx
        } else if st.drag == DragMode::None && !is_editing_inline(st) && can_move_text(st.tool) {
            st.hover_text
        } else {
            None
        };
        if let Some(idx) = frame_text_idx {
            if let Some(Annotation::Text { pos, text, size, .. }) = st.annotations.get(idx) {
                if !text.is_empty() {
                    let (bx, by, bw, bh) = measure_text_pill_rect(g, *pos, text, *size);
                    let (_, _, radius, _) = text_pill_padding(*size);
                    let (wcol, dcol, sw) = if st.drag == DragMode::MovingText {
                        (0xD8_FFFFFF, 0xDD_111115, 1.5)
                    } else {
                        (0x90_FFFFFF, 0xA0_111115, 1.25)
                    };
                    let frame_rc = RectF::new(bx, by, bw, bh);
                    stroke_round_dashed(g, frame_rc, radius, wcol, sw, 0.0);
                    stroke_round_dashed(g, frame_rc, radius, dcol, sw, 3.0);
                }
            }
        }
        let hide_handles = st.text_active;
        for (idx, ann) in st.annotations.iter().enumerate() {
            let Annotation::Instruction { tail: Some(t), size, .. } = ann else { continue };
            let is_dragged =
                st.drag == DragMode::MovingInstructionTail && st.drag_instruction_idx == Some(idx);
            let is_hovered = st.drag == DragMode::None && st.hover_instruction_tail == Some(idx);
            if let Some(style) =
                instruction_tail_handle_style(st.tool, hide_handles, is_dragged, is_hovered)
            {
                draw_instruction_tail_handle(g, *t, *size, style);
            }
        }
        if let Some(active) = &st.active_ann {
            if !matches!(active, Annotation::Instruction { tail: None, .. }) {
                draw_annotation_preview_glow(g, active);
                render_annotations_with_context(
                    g,
                    std::slice::from_ref(active),
                    &RenderContext {
                        ox: 0.0,
                        oy: 0.0,
                        src,
                        crop: None,
                        hide_instruction_idx: None,
                        hide_text_idx: None,
                        draw_instruction_bubbles: false,
                    },
                );
                if let Annotation::Blur { start, end, .. } = active {
                    let (x0, y0, x1, y1) = outward_int_rect(*start, *end);
                    let frame_rc = RectF::new(x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32);
                    stroke_round_dashed(g, frame_rc, 1.0, 0xCC_FFFFFF, 1.2, 0.0);
                    stroke_round_dashed(g, frame_rc, 1.0, 0xCC_111115, 1.2, 3.0);
                } else if let Annotation::Instruction { tail: Some(t), size, .. } = active {
                    if let Some(style) = instruction_tail_handle_style(st.tool, false, true, false) {
                        draw_instruction_tail_handle(g, *t, *size, style);
                    }
                }
            }
        }
        if st.text_active {
            let show_caret = (st.text_blink % 1.0) < 0.55;
            draw_text_pill(
                g,
                st.text_pos,
                &st.text_buf,
                active_text_color(st),
                active_text_size(st) as f32,
                Some(TextEdit {
                    cursor_byte: Some(st.text_cursor),
                    show_caret,
                }),
            );
        }
        if let Some(ci) = st.instruction_edit_idx {
            draw_instruction_input(g, st, ci);
        }

        if let Some(sel_raw) = st.sel {
            draw_selection_chrome(g, st, sel_raw.normalized(), vw);
        }

        draw_toolbars(g, st);

        if let Some(spec) = &st.tooltip_spec {
            if st.tooltip_anim > 0.01 {
                let ta = ease_out_cubic(st.tooltip_anim) * ease_out_cubic(st.ui_reveal).max(0.15);
                let slide = ((1.0 - ease_out_cubic(st.tooltip_anim)) * 4.0).round() as i32;
                let r = st.tooltip_rect;
                draw_tooltip_pill(
                    g,
                    TooltipFonts { label: st.tooltip_font, key: st.tooltip_key_font, fmt: st.tooltip_fmt },
                    RECT::new(r.left, r.top + slide, r.right, r.bottom + slide),
                    spec,
                    ta,
                    TextRenderingHintAntiAliasGridFit,
                );
            }
        }

        GdipResetClip(g);
        GdipDeleteGraphics(g);
    }

    // Blit ONLY dirty rectangle to window DC (60fps even on 3 monitors!)
    BitBlt(hdc, clip.left, clip.top, cw, ch, dc, clip.left, clip.top, SRCCOPY);
    st.last_paint = Instant::now();
}

unsafe fn draw_pill_cached(
    g: *mut GpGraphics,
    st: &OverlayState,
    rc: RectF,
    label: &str,
    fg: u32,
) {
    if st.pill_font.is_null() {
        return;
    }
    let mut fbr: *mut GpBrush = ptr::null_mut();
    if GdipCreateSolidFill(fg, &mut fbr) == 0 && !fbr.is_null() {
        let wl: Vec<u16> = label.encode_utf16().collect();
        GdipDrawString(g, wl.as_ptr(), wl.len() as i32, st.pill_font, &rc, st.pill_fmt, fbr);
        GdipDeleteBrush(fbr);
    }
}

fn color_luminance(argb: u32) -> f32 {
    let r = ((argb >> 16) & 0xFF) as f32;
    let g = ((argb >> 8) & 0xFF) as f32;
    let b = (argb & 0xFF) as f32;
    0.299 * r + 0.587 * g + 0.114 * b
}

pub(crate) unsafe fn draw_tooltip_pill(
    g: *mut GpGraphics,
    fonts: TooltipFonts,
    bounds: RECT,
    spec: &TooltipSpec,
    alpha: f32,
    hint: i32,
) {
    let TooltipFonts { label: label_font, key: key_font, fmt } = fonts;
    let x = bounds.left;
    let y = bounds.top;
    let w = bounds.width();
    let h = bounds.height();
    if label_font.is_null() || fmt.is_null() || alpha <= 0.01 {
        return;
    }
    let xf = x as f32;
    let yf = y as f32;
    let wf = w as f32;
    let hf = h as f32;

    fill_round(g, xf - 2.0, yf + 5.0, wf + 4.0, hf + 1.0, TT_RADIUS + 2.0, with_alpha(0x00_000000, 0.06 * alpha));
    fill_round(g, xf - 1.0, yf + 3.0, wf + 2.0, hf, TT_RADIUS + 1.0, with_alpha(0x00_000000, 0.12 * alpha));
    fill_round(g, xf, yf + 1.0, wf, hf, TT_RADIUS, with_alpha(0x00_000000, 0.16 * alpha));

    fill_round(g, xf, yf, wf, hf, TT_RADIUS, with_alpha(0x00_16161B, 0.98 * alpha));
    stroke_round(g, RectF::new(xf, yf, wf, hf), TT_RADIUS, with_alpha(0x00_3E3E4A, 0.95 * alpha), 1.0);
    let mut sheen_pen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(with_alpha(0x00_FFFFFF, 0.11 * alpha), 1.0, UnitPixel, &mut sheen_pen) == 0
        && !sheen_pen.is_null()
    {
        GdipDrawLine(g, sheen_pen, xf + TT_RADIUS, yf + 1.0, xf + wf - TT_RADIUS, yf + 1.0);
        GdipDeletePen(sheen_pen);
    }

    let mut cur_x = x + TT_PAD_X;

    if let Some(swatch) = spec.swatch {
        let sy = y + (h - TT_SWATCH_SIZE) / 2;
        let sw_rc = RectF::new(cur_x as f32, sy as f32, TT_SWATCH_SIZE as f32, TT_SWATCH_SIZE as f32);
        fill_round(g, sw_rc.x, sw_rc.y, sw_rc.width, sw_rc.height, 5.0, with_alpha(swatch, alpha));
        let bcol = if color_luminance(swatch) > 180.0 {
            with_alpha(0x00_52525B, 0.85 * alpha)
        } else {
            with_alpha(0x00_FFFFFF, 0.28 * alpha)
        };
        stroke_round(g, sw_rc, 5.0, bcol, 1.0);
        cur_x += TT_SWATCH_SIZE + TT_SWATCH_GAP;
    }

    GdipSetTextRenderingHint(g, hint);
    let lw = measure_str_w(g, label_font, fmt, spec.label, hint) + 2;
    let mut lbr: *mut GpBrush = ptr::null_mut();
    if GdipCreateSolidFill(with_alpha(0x00_FAFAFA, alpha), &mut lbr) == 0 && !lbr.is_null() {
        let wl: Vec<u16> = spec.label.encode_utf16().collect();
        let rc = RectF::new(cur_x as f32, y as f32, lw as f32, h as f32);
        GdipDrawString(g, wl.as_ptr(), wl.len() as i32, label_font, &rc, fmt, lbr);
        GdipDeleteBrush(lbr);
    }
    cur_x += lw;

    if !spec.keys.is_empty() && !key_font.is_null() {
        cur_x += TT_GAP_KEYS;
        let ky = y + (h - TT_KEY_H) / 2;
        let mut kbr: *mut GpBrush = ptr::null_mut();
        let _ = GdipCreateSolidFill(with_alpha(0x00_ECECF1, alpha), &mut kbr);
        for (i, k) in spec.keys.iter().enumerate() {
            if i > 0 {
                cur_x += TT_KEY_GAP;
            }
            let kw = (measure_str_w(g, key_font, fmt, k, hint) + TT_KEY_PAD_X * 2).max(TT_KEY_MIN_W);
            let k_rc = RectF::new(cur_x as f32, ky as f32, kw as f32, TT_KEY_H as f32);
            fill_round(g, k_rc.x, k_rc.y + 1.0, k_rc.width, k_rc.height, TT_KEY_RADIUS, with_alpha(0x00_0A0A0D, 0.72 * alpha));
            fill_round(g, k_rc.x, k_rc.y, k_rc.width, k_rc.height, TT_KEY_RADIUS, with_alpha(0x00_272731, 0.99 * alpha));
            stroke_round(g, k_rc, TT_KEY_RADIUS, with_alpha(0x00_4B4B5A, 0.95 * alpha), 1.0);
            let mut ksheen: *mut GpPen = ptr::null_mut();
            if GdipCreatePen1(with_alpha(0x00_FFFFFF, 0.09 * alpha), 1.0, UnitPixel, &mut ksheen) == 0
                && !ksheen.is_null()
            {
                GdipDrawLine(
                    g,
                    ksheen,
                    (cur_x + 5) as f32,
                    (ky + 1) as f32,
                    (cur_x + kw - 5) as f32,
                    (ky + 1) as f32,
                );
                GdipDeletePen(ksheen);
            }
            if !kbr.is_null() {
                let wk: Vec<u16> = k.encode_utf16().collect();
                let krc = RectF {
                    x: cur_x as f32,
                    y: ky as f32,
                    width: kw as f32,
                    height: TT_KEY_H as f32,
                };
                GdipDrawString(g, wk.as_ptr(), wk.len() as i32, key_font, &krc, fmt, kbr);
            }
            cur_x += kw;
        }
        if !kbr.is_null() {
            GdipDeleteBrush(kbr);
        }
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

fn with_alpha(color: u32, a: f32) -> u32 {
    let alpha = (a.clamp(0.0, 1.0) * 255.0).round() as u32;
    (alpha << 24) | (color & 0x00FF_FFFF)
}

/// Subtle live glow while actively dragging an Arrow, Line, or Rect.
unsafe fn draw_annotation_preview_glow(g: *mut GpGraphics, ann: &Annotation) {
    match ann {
        Annotation::Arrow { start, end, color, width } => {
            let mut pen: *mut GpPen = ptr::null_mut();
            let glow = with_alpha(*color, 0.24);
            let gw = *width + 5.0;
            if GdipCreatePen1(glow, gw, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                GdipSetPenStartCap(pen, LineCapRound);
                let mut cap: *mut GpAdjustableArrowCap = ptr::null_mut();
                let base_len = (4.2 - *width * 0.05).clamp(3.0, 4.4);
                let cap_len = (base_len * (*width / gw)).max(2.2);
                if GdipCreateAdjustableArrowCap(cap_len, cap_len * 0.82, 1, &mut cap) == 0 && !cap.is_null() {
                    GdipSetPenCustomEndCap(pen, cap);
                    GdipDeleteCustomLineCap(cap);
                }
                GdipDrawLine(g, pen, start.0, start.1, end.0, end.1);
                GdipDeletePen(pen);
            }
        }
        Annotation::Line { start, end, color, width } => {
            let mut pen: *mut GpPen = ptr::null_mut();
            let glow = with_alpha(*color, 0.25);
            if GdipCreatePen1(glow, *width + 4.5, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                GdipSetPenStartCap(pen, LineCapRound);
                GdipSetPenEndCap(pen, LineCapRound);
                GdipDrawLine(g, pen, start.0, start.1, end.0, end.1);
                GdipDeletePen(pen);
            }
        }
        Annotation::Rect { start, end, color, width } => {
            let x = start.0.min(end.0);
            let y = start.1.min(end.1);
            let w = (end.0 - start.0).abs();
            let h = (end.1 - start.1).abs();
            if w > 0.5 && h > 0.5 {
                let mut pen: *mut GpPen = ptr::null_mut();
                let glow = with_alpha(*color, 0.24);
                if GdipCreatePen1(glow, *width + 4.0, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                    GdipSetPenLineJoin(pen, LineJoinRound);
                    GdipDrawRectangle(g, pen, x, y, w, h);
                    GdipDeletePen(pen);
                }
            }
        }
        _ => {}
    }
}

/// Smooth ease-out settle pulse played right after committing an annotation.
unsafe fn draw_annotation_pulse(g: *mut GpGraphics, ann: &Annotation, progress: f32) {
    let e = ease_out_cubic(progress);
    let fade = (1.0 - e) * 0.42;
    let expand = e * 7.0;
    if fade <= 0.01 {
        return;
    }
    match ann {
        Annotation::Arrow { start, end, color, width } => {
            let mut pen: *mut GpPen = ptr::null_mut();
            let pw = *width + expand;
            if GdipCreatePen1(with_alpha(*color, fade), pw, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                GdipSetPenStartCap(pen, LineCapRound);
                let mut cap: *mut GpAdjustableArrowCap = ptr::null_mut();
                let base_len = (4.2 - *width * 0.05).clamp(3.0, 4.4);
                let cap_len = (base_len * (*width / pw) + 0.25).max(2.2);
                if GdipCreateAdjustableArrowCap(cap_len, cap_len * 0.80, 1, &mut cap) == 0 && !cap.is_null() {
                    GdipSetPenCustomEndCap(pen, cap);
                    GdipDeleteCustomLineCap(cap);
                }
                GdipDrawLine(g, pen, start.0, start.1, end.0, end.1);
                GdipDeletePen(pen);
            }
        }
        Annotation::Line { start, end, color, width } => {
            let mut pen: *mut GpPen = ptr::null_mut();
            if GdipCreatePen1(with_alpha(*color, fade), *width + expand, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                GdipSetPenStartCap(pen, LineCapRound);
                GdipSetPenEndCap(pen, LineCapRound);
                GdipDrawLine(g, pen, start.0, start.1, end.0, end.1);
                GdipDeletePen(pen);
            }
        }
        Annotation::Rect { start, end, color, width } => {
            let x = start.0.min(end.0) - expand * 0.5;
            let y = start.1.min(end.1) - expand * 0.5;
            let w = (end.0 - start.0).abs() + expand;
            let h = (end.1 - start.1).abs() + expand;
            let mut pen: *mut GpPen = ptr::null_mut();
            if GdipCreatePen1(with_alpha(*color, fade), *width + 1.5, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                GdipSetPenLineJoin(pen, LineJoinRound);
                GdipDrawRectangle(g, pen, x, y, w, h);
                GdipDeletePen(pen);
            }
        }
        Annotation::Pen { points, color, width } | Annotation::Marker { points, color, width } => {
            if points.len() >= 2 {
                let mut pen: *mut GpPen = ptr::null_mut();
                if GdipCreatePen1(with_alpha(*color, fade * 0.65), *width + expand * 0.7, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                    GdipSetPenStartCap(pen, LineCapRound);
                    GdipSetPenEndCap(pen, LineCapRound);
                    GdipSetPenLineJoin(pen, LineJoinRound);
                    let pts: Vec<PointF> = points.iter().map(|(x, y)| PointF { x: *x, y: *y }).collect();
                    GdipDrawLines(g, pen, pts.as_ptr(), pts.len() as i32);
                    GdipDeletePen(pen);
                }
            }
        }
        Annotation::Blur { start, end, .. } => {
            let (x0, y0, x1, y1) = outward_int_rect(*start, *end);
            let x = x0 as f32 - expand * 0.4;
            let y = y0 as f32 - expand * 0.4;
            let w = (x1 - x0) as f32 + expand * 0.8;
            let h = (y1 - y0) as f32 + expand * 0.8;
            stroke_round(g, RectF::new(x, y, w, h), 2.0, with_alpha(0x00_FFFFFF, fade * 0.7), 1.5);
        }
        Annotation::Instruction { num, pos, color, size, .. } => {
            let b = instruction_badge_rect(*pos, *num, *size);
            let x = b.0 - expand * 0.5;
            let y = b.1 - expand * 0.5;
            let w = b.2 + expand;
            let h = b.3 + expand;
            stroke_round(g, RectF::new(x, y, w, h), h * 0.5, with_alpha(*color, fade), 2.0);
        }
        Annotation::Text { pos, text, color, size } => {
            let b = estimate_text_pill_bounds(*pos, text, *size, false);
            let bx = (b.left + 16) as f32 - expand * 0.4;
            let by = (b.top + 16) as f32 - expand * 0.4;
            let bw = (b.right - b.left - 34).max(16) as f32 + expand * 0.8;
            let bh = (b.bottom - b.top - 36).max(16) as f32 + expand * 0.8;
            let rad = (*size * 0.34).round().clamp(8.0, 18.0) + expand * 0.3;
            stroke_round(g, RectF::new(bx, by, bw, bh), rad, with_alpha(*color, fade * 0.85), 2.0);
        }
    }
}

unsafe fn draw_icon(
    g: *mut GpGraphics,
    kind: ButtonKind,
    rc: RectF,
    color: u32,
    sel_color: u32,
) {
    let cx = rc.x + rc.width * 0.5;
    let cy = rc.y + rc.height * 0.5;
    let s = (rc.width.min(rc.height) / 28.0).clamp(1.0, 1.5);
    let mut pen: *mut GpPen = ptr::null_mut();
    let _ = GdipCreatePen1(color, (1.65 * s).clamp(1.7, 2.3), UnitPixel, &mut pen);
    if !pen.is_null() {
        GdipSetPenStartCap(pen, LineCapRound);
        GdipSetPenEndCap(pen, LineCapRound);
        GdipSetPenLineJoin(pen, LineJoinRound);
    }

    match kind {
        ButtonKind::Tool(Tool::Pen) => {
            if !pen.is_null() {
                GdipDrawLine(g, pen, cx - 5.5 * s, cy + 5.5 * s, cx + 4.5 * s, cy - 4.5 * s);
                GdipDrawLine(g, pen, cx - 2.5 * s, cy + 6.5 * s, cx + 6.5 * s, cy - 2.5 * s);
                GdipDrawLine(g, pen, cx + 4.5 * s, cy - 4.5 * s, cx + 6.5 * s, cy - 2.5 * s);
                GdipDrawLine(g, pen, cx - 5.5 * s, cy + 5.5 * s, cx - 6.5 * s, cy + 7.0 * s);
                GdipDrawLine(g, pen, cx - 6.5 * s, cy + 7.0 * s, cx - 2.5 * s, cy + 6.5 * s);
            }
        }
        ButtonKind::Tool(Tool::Blur) | ButtonKind::BlurMosaic => {
            let sz = 13.0 * s;
            let bw = (1.35 * s).clamp(1.6, 2.0);
            let x = cx - sz * 0.5;
            let y = cy - sz * 0.5;
            let inner = sz - bw;
            let ix = x + bw * 0.5;
            let iy = y + bw * 0.5;
            let cell = inner / 3.0;
            let mut br: *mut GpBrush = ptr::null_mut();
            if GdipCreateSolidFill(color, &mut br) == 0 && !br.is_null() {
                for (col, row) in [(0, 0), (2, 0), (1, 1), (0, 2), (2, 2)] {
                    GdipFillRectangle(
                        g,
                        br,
                        ix + col as f32 * cell,
                        iy + row as f32 * cell,
                        cell,
                        cell,
                    );
                }
                GdipDeleteBrush(br);
            }
            stroke_round(g, RectF::new(x, y, sz, sz), 1.3 * s, color, bw);
        }
        ButtonKind::BlurSolid => {
            fill_round(g, cx - 6.0 * s, cy - 4.8 * s, 12.0 * s, 9.6 * s, 2.2 * s, color);
        }
        ButtonKind::Tool(Tool::Instruction) => {
            // Ported from WellSnap CaptionIcon (24x24 viewBox, uniform round stroke).
            let u = 0.86 * s;
            let sw = (1.6 * u).clamp(1.6, 2.0);
            let mut ipen: *mut GpPen = ptr::null_mut();
            if GdipCreatePen1(color, sw, UnitPixel, &mut ipen) == 0 && !ipen.is_null() {
                GdipSetPenStartCap(ipen, LineCapRound);
                GdipSetPenEndCap(ipen, LineCapRound);
                GdipSetPenLineJoin(ipen, LineJoinRound);
                let r = 3.5 * u;
                GdipDrawEllipse(g, ipen, cx - 5.5 * u - r, cy - 4.8 * u - r, r * 2.0, r * 2.0);
                GdipDrawLine(g, ipen, cx + 1.0 * u, cy - 5.8 * u, cx + 8.0 * u, cy - 5.8 * u);
                GdipDrawLine(g, ipen, cx + 1.0 * u, cy - 1.8 * u, cx + 6.0 * u, cy - 1.8 * u);
                GdipDrawLine(g, ipen, cx - 3.0 * u, cy - 1.8 * u, cx + 4.0 * u, cy + 6.8 * u);
                GdipDeletePen(ipen);
            }
        }
        ButtonKind::Tool(Tool::Line) => {
            if !pen.is_null() {
                GdipDrawLine(g, pen, cx - 6.0 * s, cy + 6.0 * s, cx + 6.0 * s, cy - 6.0 * s);
            }
        }
        ButtonKind::Tool(Tool::Arrow) => {
            if !pen.is_null() {
                GdipDrawLine(g, pen, cx - 6.0 * s, cy + 6.0 * s, cx + 5.5 * s, cy - 5.5 * s);
                GdipDrawLine(g, pen, cx + 0.5 * s, cy - 5.5 * s, cx + 5.5 * s, cy - 5.5 * s);
                GdipDrawLine(g, pen, cx + 5.5 * s, cy - 5.5 * s, cx + 5.5 * s, cy - 0.5 * s);
            }
        }
        ButtonKind::Tool(Tool::Rect) => {
            if !pen.is_null() {
                GdipDrawRectangle(g, pen, cx - 6.0 * s, cy - 5.0 * s, 12.0 * s, 10.0 * s);
            }
        }
        ButtonKind::Tool(Tool::Marker) => {
            if !pen.is_null() {
                GdipDrawLine(g, pen, cx - 3.5 * s, cy + 4.0 * s, cx + 3.5 * s, cy - 6.0 * s);
                GdipDrawLine(g, pen, cx + 1.0 * s, cy + 5.5 * s, cx + 7.0 * s, cy - 3.0 * s);
                GdipDrawLine(g, pen, cx + 3.5 * s, cy - 6.0 * s, cx + 7.0 * s, cy - 3.0 * s);
                GdipDrawLine(g, pen, cx - 3.5 * s, cy + 4.0 * s, cx + 1.0 * s, cy + 5.5 * s);
                GdipDrawLine(g, pen, cx - 7.0 * s, cy + 6.5 * s, cx, cy + 6.5 * s);
            }
        }
        ButtonKind::Tool(Tool::Text) => {
            if !pen.is_null() {
                GdipDrawLine(g, pen, cx - 5.5 * s, cy - 5.5 * s, cx + 5.5 * s, cy - 5.5 * s);
                GdipDrawLine(g, pen, cx - 5.5 * s, cy - 5.5 * s, cx - 5.5 * s, cy - 3.5 * s);
                GdipDrawLine(g, pen, cx + 5.5 * s, cy - 5.5 * s, cx + 5.5 * s, cy - 3.5 * s);
                GdipDrawLine(g, pen, cx, cy - 5.5 * s, cx, cy + 6.0 * s);
                GdipDrawLine(g, pen, cx - 2.5 * s, cy + 6.0 * s, cx + 2.5 * s, cy + 6.0 * s);
            }
        }
        ButtonKind::Color => {
            let sw = (15.5 * s).round();
            let sx = cx - sw * 0.5;
            let sy = cy - sw * 0.5;
            fill_round(g, sx, sy, sw, sw, 4.5, sel_color);
            stroke_round(g, RectF::new(sx, sy, sw, sw), 4.5, 0xFF_333333, 1.2);
        }
        ButtonKind::Undo => {
            if !pen.is_null() {
                GdipDrawLine(g, pen, cx + 5.0 * s, cy + 4.0 * s, cx + 5.0 * s, cy - 1.0 * s);
                GdipDrawLine(g, pen, cx + 5.0 * s, cy - 1.0 * s, cx - 4.5 * s, cy - 1.0 * s);
                GdipDrawLine(g, pen, cx - 4.5 * s, cy - 1.0 * s, cx - 1.0 * s, cy - 4.5 * s);
                GdipDrawLine(g, pen, cx - 4.5 * s, cy - 1.0 * s, cx - 1.0 * s, cy + 2.5 * s);
            }
        }
        ButtonKind::Copy => {
            if !pen.is_null() {
                GdipDrawRectangle(g, pen, cx - 5.5 * s, cy - 6.5 * s, 9.0 * s, 11.0 * s);
                GdipDrawRectangle(g, pen, cx - 2.5 * s, cy - 3.5 * s, 9.0 * s, 11.0 * s);
            }
        }
        ButtonKind::Save => {
            if !pen.is_null() {
                GdipDrawRectangle(g, pen, cx - 6.0 * s, cy - 6.0 * s, 12.0 * s, 12.0 * s);
                GdipDrawRectangle(g, pen, cx - 3.5 * s, cy - 6.0 * s, 7.0 * s, 4.0 * s);
                GdipDrawRectangle(g, pen, cx - 3.5 * s, cy + 1.0 * s, 7.0 * s, 5.0 * s);
            }
        }
        ButtonKind::AddToSet => {
            if !pen.is_null() {
                stroke_round(g, RectF::new(cx - 6.0 * s, cy - 4.8 * s, 12.0 * s, 9.6 * s), 1.8 * s, color, (1.5 * s).clamp(1.6, 2.1));
                GdipDrawLine(g, pen, cx - 2.6 * s, cy, cx + 2.6 * s, cy);
                GdipDrawLine(g, pen, cx, cy - 2.6 * s, cx, cy + 2.6 * s);
            }
        }
        ButtonKind::Close => {
            if !pen.is_null() {
                GdipDrawLine(g, pen, cx - 5.0 * s, cy - 5.0 * s, cx + 5.0 * s, cy + 5.0 * s);
                GdipDrawLine(g, pen, cx + 5.0 * s, cy - 5.0 * s, cx - 5.0 * s, cy + 5.0 * s);
            }
        }
        ButtonKind::TextDec => {
            if !pen.is_null() {
                GdipDrawLine(g, pen, cx - 4.5 * s, cy, cx + 4.5 * s, cy);
            }
        }
        ButtonKind::TextInc => {
            if !pen.is_null() {
                GdipDrawLine(g, pen, cx - 4.5 * s, cy, cx + 4.5 * s, cy);
                GdipDrawLine(g, pen, cx, cy - 4.5 * s, cx, cy + 4.5 * s);
            }
        }
        ButtonKind::TextReadout | ButtonKind::Tool(Tool::Select) => {}
    }
    if !pen.is_null() {
        GdipDeletePen(pen);
    }
}

unsafe fn draw_selection_chrome(g: *mut GpGraphics, st: &OverlayState, r: RECT, vw: i32) {
    if r.width() <= 1 || r.height() <= 1 {
        return;
    }
    let mut pen_blk: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(0xFF00_0000, 1.0, UnitPixel, &mut pen_blk) == 0 && !pen_blk.is_null() {
        GdipDrawRectangle(g, pen_blk, r.left as f32, r.top as f32, r.width() as f32, r.height() as f32);
        GdipDeletePen(pen_blk);
    }
    let mut pen_wht: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(0xFFFF_FFFF, 1.0, UnitPixel, &mut pen_wht) == 0 && !pen_wht.is_null() {
        GdipSetPenDashStyle(pen_wht, DASH_STYLE_DASH);
        GdipSetPenDashOffset(pen_wht, st.dash_offset);
        GdipDrawRectangle(g, pen_wht, r.left as f32, r.top as f32, r.width() as f32, r.height() as f32);
        GdipDeletePen(pen_wht);
    }

    let pts = [
        (r.left, r.top), ((r.left + r.right) / 2, r.top), (r.right, r.top),
        (r.right, (r.top + r.bottom) / 2), (r.right, r.bottom),
        ((r.left + r.right) / 2, r.bottom), (r.left, r.bottom),
        (r.left, (r.top + r.bottom) / 2),
    ];
    let mut hbrush: *mut GpBrush = ptr::null_mut();
    let mut hpen: *mut GpPen = ptr::null_mut();
    let _ = GdipCreateSolidFill(0xFFFF_FFFF, &mut hbrush);
    let _ = GdipCreatePen1(0xFF00_0000, 1.0, UnitPixel, &mut hpen);
    for (hx, hy) in pts {
        if !hbrush.is_null() {
            GdipFillRectangle(g, hbrush, (hx - 3) as f32, (hy - 3) as f32, 6.0, 6.0);
        }
        if !hpen.is_null() {
            GdipDrawRectangle(g, hpen, (hx - 3) as f32, (hy - 3) as f32, 6.0, 6.0);
        }
    }
    if !hbrush.is_null() { GdipDeleteBrush(hbrush); }
    if !hpen.is_null() { GdipDeletePen(hpen); }

    let badge = format!("{}x{}", r.width(), r.height());
    let badge_w = ((badge.len() as f32) * 8.6 + 18.0).max(68.0);
    let badge_h = 24.0f32;
    let bx = (r.left as f32).clamp(4.0, (vw as f32) - badge_w - 4.0);
    let mut by = (r.top as f32) - badge_h - 8.0;
    if by < 4.0 {
        by = (r.top as f32) + 8.0;
    }
    let pill_a = ((0.90 * st.ui_reveal.max(0.55)) * 255.0).round().clamp(0.0, 255.0) as u32;
    fill_round(g, bx, by, badge_w, badge_h, 5.0, (pill_a << 24) | 0x00_141414);
    draw_pill_cached(g, st, RectF::new(bx, by, badge_w, badge_h), &badge, 0xFF_FFFFFF);
}

unsafe fn draw_toolbars(g: *mut GpGraphics, st: &OverlayState) {
    if st.buttons.is_empty() {
        return;
    }

    let reveal = ease_out_cubic(st.ui_reveal);
    let slide_y = (1.0 - reveal) * 5.0;
    let panel_bg = with_alpha(0x00_F2F2F2, 0.96 * reveal.max(0.15));
    let panel_shadow = with_alpha(0x00_000000, 0.20 * reveal);
    let panel_border = with_alpha(0x00_A8A8A8, reveal.max(0.25));

    for group in [BarGroup::Action, BarGroup::Edit, BarGroup::Size, BarGroup::BlurMode] {
        let Some(panel) = toolbar_panel_rect(&st.buttons, group) else { continue };
        let panel_rc = RectF::new(
            panel.left as f32,
            panel.top as f32 + slide_y,
            panel.width() as f32,
            panel.height() as f32,
        );
        fill_round(g, panel_rc.x + 1.0, panel_rc.y + 2.0, panel_rc.width, panel_rc.height, 10.0, panel_shadow);
        fill_round(g, panel_rc.x, panel_rc.y, panel_rc.width, panel_rc.height, 10.0, panel_bg);
        stroke_round(g, panel_rc, 10.0, panel_border, 1.0);
    }

    let sel_color = with_alpha(current_color(st), reveal.max(0.2));
    for (idx, btn) in st.buttons.iter().enumerate() {
        let h_amt = st.hover_anim.get(idx).copied().unwrap_or(0.0).clamp(0.0, 1.0);
        let active = match btn.kind {
            ButtonKind::Tool(t) => st.tool == t,
            ButtonKind::BlurMosaic => st.blur_mode == BlurMode::Mosaic,
            ButtonKind::BlurSolid => st.blur_mode == BlurMode::Solid,
            _ => false,
        };
        let size_info = active_size_info(st);
        let disabled = match (btn.kind, size_info) {
            (ButtonKind::TextDec, Some((cur, min_v, _, _))) => cur <= min_v,
            (ButtonKind::TextInc, Some((cur, _, max_v, _))) => cur >= max_v,
            _ => false,
        };
        let x = btn.rect.left as f32;
        let y = btn.rect.top as f32 + slide_y;
        let w = btn.rect.width() as f32;
        let h = btn.rect.height() as f32;

        if btn.kind == ButtonKind::TextReadout {
            // Subtle neutral hairline dividers framing the fixed-width size readout
            let mut div_pen: *mut GpPen = ptr::null_mut();
            if GdipCreatePen1(with_alpha(0x00_000000, 0.10 * reveal), 1.0, UnitPixel, &mut div_pen) == 0
                && !div_pen.is_null()
            {
                GdipDrawLine(g, div_pen, x - 1.5, y + 8.0, x - 1.5, y + h - 8.0);
                GdipDrawLine(g, div_pen, x + w + 1.5, y + 8.0, x + w + 1.5, y + h - 8.0);
                GdipDeletePen(div_pen);
            }
            let cur_val = size_info.map(|(v, _, _, _)| v).unwrap_or(st.text_size);
            let lbl = format!("{}", cur_val);
            draw_pill_cached(g, st, RectF::new(x, y, w, h), &lbl, with_alpha(0x00_1F2937, reveal.max(0.25)));
            continue;
        }

        let multi_hint = btn.kind == ButtonKind::AddToSet && st.multi_mode;
        if active {
            let act_rc = RectF::new(x + 1.0, y + 1.0, w - 2.0, h - 2.0);
            fill_round(g, act_rc.x, act_rc.y, act_rc.width, act_rc.height, 5.0, with_alpha(0x00_D0E4F7, reveal));
            stroke_round(g, act_rc, 5.0, with_alpha(0x00_3B82F6, reveal), 1.0);
        } else if multi_hint {
            let act_rc = RectF::new(x + 1.0, y + 1.0, w - 2.0, h - 2.0);
            let bg = lerp_color(0x00_DBEAFE, 0x00_BFDBFE, h_amt);
            fill_round(g, act_rc.x, act_rc.y, act_rc.width, act_rc.height, 5.0, with_alpha(bg, reveal));
            stroke_round(g, act_rc, 5.0, with_alpha(0x00_3B82F6, reveal), 1.0);
        } else if h_amt > 0.01 && !disabled {
            let hbase = if btn.kind == ButtonKind::Close { 0x00_FEE2E2 } else { 0x00_DCDCDC };
            fill_round(g, x + 1.0, y + 1.0, w - 2.0, h - 2.0, 5.0, with_alpha(hbase, h_amt * reveal));
        }

        let base_icon = if active || multi_hint {
            0xFF_1D4ED8
        } else if disabled {
            0xFF_A3A3A3
        } else if btn.kind == ButtonKind::Close {
            lerp_color(0xFF_3A3A3A, 0xFF_DC2626, h_amt)
        } else {
            0xFF_3A3A3A
        };
        let icon_col = with_alpha(base_icon, reveal.max(0.2));
        draw_icon(g, btn.kind, RectF::new(x, y, w, h), icon_col, sel_color);
        if btn.kind == ButtonKind::AddToSet && st.set_count > 0 {
            let label = st.set_count.min(99).to_string();
            let bd = if label.len() > 1 { 16.0 } else { 14.0 };
            let bx = x + w - bd + 2.0;
            let by = y - 2.0;
            fill_round(g, bx, by, bd, 14.0, 7.0, with_alpha(0x00_3B82F6, reveal.max(0.2)));
            stroke_round(g, RectF::new(bx, by, bd, 14.0), 7.0, with_alpha(0x00_FFFFFF, reveal.max(0.2)), 1.0);
            if !st.tooltip_key_font.is_null() && !st.tooltip_fmt.is_null() {
                let mut br: *mut GpBrush = ptr::null_mut();
                if GdipCreateSolidFill(with_alpha(0x00_FFFFFF, reveal.max(0.2)), &mut br) == 0 && !br.is_null() {
                    let wl: Vec<u16> = label.encode_utf16().collect();
                    let rc = RectF::new(bx, by, bd, 14.0);
                    let mut bf: *mut GpFont = ptr::null_mut();
                    if !st.tooltip_fam.is_null()
                        && GdipCreateFont(st.tooltip_fam, 9.5, FontStyleBold, UnitPixel, &mut bf) == 0
                        && !bf.is_null()
                    {
                        GdipDrawString(g, wl.as_ptr(), wl.len() as i32, bf, &rc, st.tooltip_fmt, br);
                        GdipDeleteFont(bf);
                    } else {
                        GdipDrawString(g, wl.as_ptr(), wl.len() as i32, st.tooltip_key_font, &rc, st.tooltip_fmt, br);
                    }
                    GdipDeleteBrush(br);
                }
            }
        }
    }

    if st.color_picker_anim > 0.01 {
        if let Some((cp_rect, swatches)) = color_picker_rects(st) {
            let ca = ease_out_cubic(st.color_picker_anim);
            let slide = (1.0 - ca) * 6.0;
            let cp_rc = RectF::new(cp_rect.left as f32, cp_rect.top as f32 + slide, cp_rect.width() as f32, cp_rect.height() as f32);

            fill_round(g, cp_rc.x + 1.0, cp_rc.y + 2.0, cp_rc.width, cp_rc.height, 10.0, with_alpha(0x00_000000, 0.22 * ca));
            fill_round(g, cp_rc.x, cp_rc.y, cp_rc.width, cp_rc.height, 10.0, with_alpha(0x00_F8FAFC, 0.98 * ca));
            stroke_round(g, cp_rc, 10.0, with_alpha(0x00_CBD5E1, ca), 1.0);

            for (i, sw) in swatches.iter().enumerate() {
                let col = with_alpha(PALETTE[i], ca);
                let sx = sw.left as f32;
                let sy = sw.top as f32 + slide;
                let ss = sw.width() as f32;
                let is_sel = st.custom_color == PALETTE[i];
                let is_hov = st.color_hover == Some(i);

                fill_round(g, sx, sy, ss, ss, 6.0, col);
                if is_sel {
                    stroke_round(g, RectF::new(sx - 2.0, sy - 2.0, ss + 4.0, ss + 4.0), 8.0, with_alpha(0x00_2563EB, ca), 2.0);
                } else if is_hov {
                    stroke_round(g, RectF::new(sx - 1.5, sy - 1.5, ss + 3.0, ss + 3.0), 8.0, with_alpha(0x00_64748B, ca), 1.5);
                } else if PALETTE[i] == 0xFFFF_FFFF {
                    stroke_round(g, RectF::new(sx, sy, ss, ss), 6.0, with_alpha(0x00_CBD5E1, ca), 1.0);
                }
            }
        }
    }
}

unsafe fn handle_button_click(kind: ButtonKind) {
    match kind {
        ButtonKind::Tool(t) => {
            let dirty = STATE.with(|s| {
                let Ok(mut borrow) = s.try_borrow_mut() else { return None };
                let st = borrow.as_mut()?;
                commit_active_edit(st);
                st.tool = if st.tool == t { Tool::Select } else { t };
                if !can_move_text(st.tool) {
                    st.hover_text = None;
                }
                if !can_move_instruction(st.tool) {
                    st.hover_instruction = None;
                    st.hover_instruction_tail = None;
                }
                queue_dirty_ui(st);
                st.dirty_pending = false;
                st.dirty_rect.take().map(|r| (st.hwnd, r))
            });
            if let Some((h, r)) = dirty {
                InvalidateRect(h, &r, 0);
                UpdateWindow(h);
            }
        }
        ButtonKind::BlurMosaic | ButtonKind::BlurSolid => {
            let mode = if kind == ButtonKind::BlurSolid { BlurMode::Solid } else { BlurMode::Mosaic };
            let dirty = STATE.with(|s| {
                let Ok(mut borrow) = s.try_borrow_mut() else { return None };
                let st = borrow.as_mut()?;
                st.blur_mode = mode;
                queue_dirty_ui(st);
                st.dirty_pending = false;
                st.dirty_rect.take().map(|r| (st.hwnd, r))
            });
            if let Some((h, r)) = dirty {
                InvalidateRect(h, &r, 0);
                UpdateWindow(h);
            }
        }
        ButtonKind::TextDec | ButtonKind::TextInc => {
            let dir = if kind == ButtonKind::TextInc { 1 } else { -1 };
            let dirty = STATE.with(|s| {
                let Ok(mut borrow) = s.try_borrow_mut() else { return None };
                let st = borrow.as_mut()?;
                adjust_active_size(st, dir);
                st.dirty_pending = false;
                st.dirty_rect.take().map(|r| (st.hwnd, r))
            });
            if let Some((h, r)) = dirty {
                InvalidateRect(h, &r, 0);
                UpdateWindow(h);
            }
        }
        ButtonKind::TextReadout => {}
        ButtonKind::Color => {
            let dirty = STATE.with(|s| {
                let Ok(mut borrow) = s.try_borrow_mut() else { return None };
                let st = borrow.as_mut()?;
                st.color_picker_open = !st.color_picker_open;
                st.color_hover = None;
                update_tooltip(st);
                queue_dirty_ui(st);
                st.dirty_pending = false;
                st.dirty_rect.take().map(|r| (st.hwnd, r))
            });
            if let Some((h, r)) = dirty {
                InvalidateRect(h, &r, 0);
                UpdateWindow(h);
            }
        }
        ButtonKind::Undo => {
            let (release, dirty) = STATE.with(|s| {
                let Ok(mut borrow) = s.try_borrow_mut() else { return (false, None) };
                let Some(st) = borrow.as_mut() else { return (false, None) };
                commit_active_edit(st);
                let was_dragging = st.drag != DragMode::None;
                st.drag = DragMode::None;
                st.active_ann = None;
                st.annotations.pop();
                st.ann_anim.pop();
                st.hover_text = None;
                st.drag_text_idx = None;
                st.hover_instruction = None;
                st.hover_instruction_tail = None;
                st.drag_instruction_idx = None;
                queue_dirty_ui(st);
                st.dirty_pending = false;
                (was_dragging, st.dirty_rect.take().map(|r| (st.hwnd, r)))
            });
            if release {
                ReleaseCapture();
            }
            if let Some((h, r)) = dirty {
                InvalidateRect(h, &r, 0);
                UpdateWindow(h);
            }
        }
        ButtonKind::Copy => do_copy(),
        ButtonKind::Save => do_save(),
        ButtonKind::AddToSet => do_add_to_set(),
        ButtonKind::Close => close_overlay(),
    }
}

unsafe extern "system" fn overlay_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if !is_overlay_open() {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    }

    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps = std::mem::zeroed::<PAINTSTRUCT>();
            let hdc = BeginPaint(hwnd, &mut ps);
            STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                        draw_overlay(st, hdc, ps.rcPaint);
                    }
                }
            });
            EndPaint(hwnd, &ps);
            0
        }
        WM_TIMER => {
            if wparam == TIMER_FRAME {
                let dirty = STATE.with(|s| {
                    let Ok(mut borrow) = s.try_borrow_mut() else { return None };
                    let st = borrow.as_mut()?;

                    let now = Instant::now();
                    let dt = now.duration_since(st.last_frame).as_secs_f32().clamp(0.001, 0.05);
                    st.last_frame = now;

                    let mut anim_dirty = false;

                    if st.sel.is_some() {
                        st.dash_offset = (st.dash_offset + dt * 16.0) % 12.0;
                        anim_dirty = true;
                    }

                    let target_reveal = if st.sel.is_some() { 1.0 } else { 0.0 };
                    let r_diff = target_reveal - st.ui_reveal;
                    if r_diff.abs() > 0.005 {
                        st.ui_reveal = (st.ui_reveal + r_diff * (dt * 12.0).min(1.0)).clamp(0.0, 1.0);
                        anim_dirty = true;
                    } else {
                        st.ui_reveal = target_reveal;
                    }

                    let btn_count = st.buttons.len().min(st.hover_anim.len());
                    for i in 0..btn_count {
                        let target = if st.hover_btn == Some(i) { 1.0 } else { 0.0 };
                        let diff = target - st.hover_anim[i];
                        if diff.abs() > 0.01 {
                            st.hover_anim[i] = (st.hover_anim[i] + diff * (dt * 16.0).min(1.0)).clamp(0.0, 1.0);
                            anim_dirty = true;
                        } else {
                            st.hover_anim[i] = target;
                        }
                    }

                    let tt_target = if st.sel.is_some()
                        && st.drag == DragMode::None
                        && (st.color_hover.is_some() || st.hover_btn.is_some())
                        && st.tooltip_spec.is_some()
                    {
                        1.0
                    } else {
                        0.0
                    };
                    let tt_diff = tt_target - st.tooltip_anim;
                    if tt_diff.abs() > 0.005 {
                        st.tooltip_anim = (st.tooltip_anim + tt_diff * (dt * 16.0).min(1.0)).clamp(0.0, 1.0);
                        anim_dirty = true;
                    } else {
                        st.tooltip_anim = tt_target;
                        if tt_target == 0.0 && st.tooltip_spec.is_some() {
                            st.tooltip_spec = None;
                            anim_dirty = true;
                        }
                    }

                    for p in st.ann_anim.iter_mut() {
                        if *p < 1.0 {
                            *p = (*p + dt * 4.2).min(1.0);
                            anim_dirty = true;
                        }
                    }

                    let cp_target = if st.color_picker_open { 1.0 } else { 0.0 };
                    let cp_diff = cp_target - st.color_picker_anim;
                    if cp_diff.abs() > 0.005 {
                        st.color_picker_anim = (st.color_picker_anim + cp_diff * (dt * 16.0).min(1.0)).clamp(0.0, 1.0);
                        anim_dirty = true;
                    } else {
                        st.color_picker_anim = cp_target;
                    }

                    if is_editing_inline(st) {
                        let prev_on = (st.text_blink % 1.0) < 0.55;
                        st.text_blink += dt;
                        let next_on = (st.text_blink % 1.0) < 0.55;
                        if prev_on != next_on {
                            anim_dirty = true;
                        }
                    }

                    if anim_dirty && !st.dirty_pending {
                        queue_dirty_ui(st);
                    }

                    if st.dirty_pending {
                        st.dirty_pending = false;
                        st.dirty_rect.take()
                    } else {
                        None
                    }
                });
                if let Some(r) = dirty {
                    InvalidateRect(hwnd, &r, 0);
                }
            }
            0
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam >> 16) as u16 as i16) as i32;
            if delta != 0 {
                let dir = if delta > 0 { 1 } else { -1 };
                let dirty = STATE.with(|s| {
                    let Ok(mut borrow) = s.try_borrow_mut() else { return None };
                    let st = borrow.as_mut()?;
                    if active_size_info(st).is_some() {
                        adjust_active_size(st, dir);
                        st.dirty_pending = false;
                        return st.dirty_rect.take().map(|r| (st.hwnd, r));
                    }
                    None
                });
                if let Some((h, r)) = dirty {
                    InvalidateRect(h, &r, 0);
                    UpdateWindow(h);
                }
            }
            0
        }
        WM_CHAR => {
            let unit = (wparam & 0xFFFF) as u16;
            let dirty = STATE.with(|s| {
                let Ok(mut borrow) = s.try_borrow_mut() else { return None };
                let st = borrow.as_mut()?;
                if !is_editing_inline(st) {
                    return None;
                }
                // Ignore control chars (Enter, Backspace, Esc, Ctrl+V, Ctrl+Backspace DEL handled in WM_KEYDOWN)
                if unit < 0x20 || unit == 0x7F {
                    return None;
                }
                let ch = if (0xD800..=0xDBFF).contains(&unit) {
                    st.pending_surrogate = Some(unit);
                    return None;
                } else if (0xDC00..=0xDFFF).contains(&unit) {
                    if let Some(hi) = st.pending_surrogate.take() {
                        char::decode_utf16([hi, unit]).next().and_then(|r| r.ok())
                    } else {
                        None
                    }
                } else {
                    st.pending_surrogate = None;
                    char::from_u32(unit as u32)
                };
                let c = ch?;
                let idx = st.text_cursor.min(st.text_buf.len());
                st.text_buf.insert(idx, c);
                st.text_cursor = idx + c.len_utf8();
                st.text_blink = 0.0;
                queue_dirty_ui(st);
                st.dirty_pending = false;
                st.dirty_rect.take().map(|r| (st.hwnd, r))
            });
            if let Some((h, r)) = dirty {
                InvalidateRect(h, &r, 0);
                UpdateWindow(h);
            }
            0
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let ctrl = (GetKeyState(VK_CONTROL) as u16 & 0x8000) != 0;
            let shift = (GetKeyState(VK_SHIFT) as u16 & 0x8000) != 0;
            let editing_inline = STATE.with(|s| {
                s.try_borrow().ok().and_then(|b| b.as_ref().map(is_editing_inline)).unwrap_or(false)
            });
            if editing_inline {
                let dirty = STATE.with(|s| {
                    let Ok(mut borrow) = s.try_borrow_mut() else { return None };
                    let st = borrow.as_mut()?;
                    let mut changed = false;
                    match wparam {
                        VK_ESCAPE => {
                            cancel_active_edit(st);
                            changed = true;
                        }
                        VK_RETURN => {
                            if st.instruction_edit_idx.is_some() {
                                commit_active_edit(st);
                            } else if shift {
                                let idx = st.text_cursor.min(st.text_buf.len());
                                st.text_buf.insert(idx, '\n');
                                st.text_cursor = idx + 1;
                                st.text_blink = 0.0;
                                queue_dirty_ui(st);
                            } else {
                                commit_text_edit(st);
                                refresh_hover_text_at_cursor(st);
                            }
                            changed = true;
                        }
                        k if k == VK_BACK as usize => {
                            if st.text_cursor > 0 {
                                if ctrl {
                                    let mut start = prev_char_boundary(&st.text_buf, st.text_cursor);
                                    while start > 0 {
                                        let ch = st.text_buf[..start].chars().next_back().unwrap_or(' ');
                                        if !ch.is_whitespace() { break; }
                                        start = prev_char_boundary(&st.text_buf, start);
                                    }
                                    while start > 0 {
                                        let ch = st.text_buf[..start].chars().next_back().unwrap_or(' ');
                                        if ch.is_whitespace() { break; }
                                        start = prev_char_boundary(&st.text_buf, start);
                                    }
                                    st.text_buf.drain(start..st.text_cursor);
                                    st.text_cursor = start;
                                } else {
                                    let prev = prev_char_boundary(&st.text_buf, st.text_cursor);
                                    st.text_buf.drain(prev..st.text_cursor);
                                    st.text_cursor = prev;
                                }
                                st.text_blink = 0.0;
                                queue_dirty_ui(st);
                                changed = true;
                            }
                        }
                        k if k == VK_DELETE as usize => {
                            if st.text_cursor < st.text_buf.len() {
                                let next = next_char_boundary(&st.text_buf, st.text_cursor);
                                st.text_buf.drain(st.text_cursor..next);
                                st.text_blink = 0.0;
                                queue_dirty_ui(st);
                                changed = true;
                            }
                        }
                        VK_LEFT => {
                            st.text_cursor = prev_char_boundary(&st.text_buf, st.text_cursor);
                            st.text_blink = 0.0;
                            queue_dirty_ui(st);
                            changed = true;
                        }
                        VK_RIGHT => {
                            st.text_cursor = next_char_boundary(&st.text_buf, st.text_cursor);
                            st.text_blink = 0.0;
                            queue_dirty_ui(st);
                            changed = true;
                        }
                        VK_HOME => {
                            let line_start = st.text_buf[..st.text_cursor.min(st.text_buf.len())]
                                .rfind('\n')
                                .map(|i| i + 1)
                                .unwrap_or(0);
                            st.text_cursor = line_start;
                            st.text_blink = 0.0;
                            queue_dirty_ui(st);
                            changed = true;
                        }
                        VK_END => {
                            let cur = st.text_cursor.min(st.text_buf.len());
                            let line_end = st.text_buf[cur..]
                                .find('\n')
                                .map(|i| cur + i)
                                .unwrap_or(st.text_buf.len());
                            st.text_cursor = line_end;
                            st.text_blink = 0.0;
                            queue_dirty_ui(st);
                            changed = true;
                        }
                        VK_V if ctrl => {
                            if let Some(raw) = read_clipboard_text(st.hwnd) {
                                let clip = if st.instruction_edit_idx.is_some() {
                                    raw.split_whitespace().collect::<Vec<_>>().join(" ")
                                } else {
                                    raw
                                };
                                let idx = st.text_cursor.min(st.text_buf.len());
                                st.text_buf.insert_str(idx, &clip);
                                st.text_cursor = idx + clip.len();
                                st.text_blink = 0.0;
                                queue_dirty_ui(st);
                                changed = true;
                            }
                        }
                        VK_OEM_PLUS | VK_ADD if ctrl && is_editing_inline(st) => {
                            adjust_active_size(st, 1);
                            changed = true;
                        }
                        VK_OEM_MINUS | VK_SUBTRACT if ctrl && is_editing_inline(st) => {
                            adjust_active_size(st, -1);
                            changed = true;
                        }
                        _ => {}
                    }
                    if changed {
                        st.dirty_pending = false;
                        st.dirty_rect.take().map(|r| (st.hwnd, r))
                    } else {
                        None
                    }
                });
                if let Some((h, r)) = dirty {
                    InvalidateRect(h, &r, 0);
                    UpdateWindow(h);
                }
                return 0;
            }
            let alt = (GetKeyState(VK_MENU) as u16 & 0x8000) != 0;
            let win = (GetKeyState(VK_LWIN) as u16 & 0x8000) != 0
                || (GetKeyState(VK_RWIN) as u16 & 0x8000) != 0;
            let mut mods = 0u32;
            if ctrl { mods |= MOD_CONTROL; }
            if alt { mods |= MOD_ALT; }
            if shift { mods |= MOD_SHIFT; }
            if win { mods |= MOD_WIN; }

            let vk = wparam as u32;
            let matched_action = STATE.with(|s| {
                s.try_borrow()
                    .ok()
                    .and_then(|b| b.as_ref().and_then(|st| st.toolbar_shortcuts.find_match(mods, vk)))
            });
            if let Some(action) = matched_action {
                handle_button_click(button_kind_for_action(action));
                return 0;
            }
            if wparam == VK_ESCAPE {
                close_overlay();
                return 0;
            }
            if wparam == VK_RETURN {
                let multi = STATE.with(|s| {
                    s.try_borrow().ok().and_then(|b| b.as_ref().map(|st| st.multi_mode)).unwrap_or(false)
                });
                if multi {
                    do_add_to_set();
                } else {
                    do_copy();
                }
                return 0;
            }
            if ctrl && !alt && !shift && !win && wparam == ('A' as usize) {
                let (release, dirty_hwnd) = STATE.with(|s| {
                    let Ok(mut borrow) = s.try_borrow_mut() else { return (false, None) };
                    let Some(st) = borrow.as_mut() else { return (false, None) };
                    let was_dragging = st.drag != DragMode::None;
                    st.sel = Some(RECT::new(0, 0, st.capture.width, st.capture.height));
                    st.drag = DragMode::None;
                    st.active_ann = None;
                    st.color_picker_open = false;
                    clear_tooltip(st);
                    st.ui_reveal = 1.0;
                    compute_layout(st);
                    queue_dirty_full(st);
                    st.dirty_pending = false;
                    st.dirty_rect.take();
                    (was_dragging, Some(st.hwnd))
                });
                if release {
                    ReleaseCapture();
                }
                if let Some(h) = dirty_hwnd {
                    InvalidateRect(h, ptr::null(), 0);
                    UpdateWindow(h);
                }
                return 0;
            }
            0
        }
        WM_SETCURSOR => {
            let handled = STATE.with(|s| {
                if let Ok(borrow) = s.try_borrow() {
                    if let Some(st) = borrow.as_ref() {
                        if st.hover_btn.is_some() {
                            SetCursor(LoadCursorW(0, IDC_HAND));
                            return true;
                        }
                        if st.drag == DragMode::MovingText
                            || st.drag == DragMode::MovingInstruction
                            || st.drag == DragMode::MovingInstructionTail
                            || (st.drag == DragMode::None
                                && !st.text_active
                                && (st.hover_instruction_tail.is_some()
                                    || (!is_editing_inline(st)
                                        && (st.hover_text.is_some()
                                            || st.hover_instruction.is_some()))))
                        {
                            SetCursor(LoadCursorW(0, IDC_SIZEALL));
                            return true;
                        }
                        if st.tool == Tool::Text {
                            SetCursor(LoadCursorW(0, IDC_IBEAM));
                            return true;
                        }
                        SetCursor(LoadCursorW(0, cursor_for_mode(st.drag)));
                        return true;
                    }
                }
                false
            });
            if handled {
                1
            } else {
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
        }
        WM_LBUTTONDOWN => {
            let x = loword_i32(lparam);
            let y = hiword_i32(lparam);

            let swatch_hit = STATE.with(|s| {
                let mut borrow = s.try_borrow_mut().ok()?;
                let st = borrow.as_mut()?;
                if !st.color_picker_open {
                    return None;
                }
                if let Some((cp_rect, swatches)) = color_picker_rects(st) {
                    for (i, sw) in swatches.iter().enumerate() {
                        if sw.contains(x, y) {
                            if st.text_active && st.text_edit_idx.is_some() {
                                st.text_edit_color = PALETTE[i];
                            } else {
                                st.custom_color = PALETTE[i];
                                (st.on_color_changed)(PALETTE[i]);
                            }
                            st.color_picker_open = false;
                            clear_tooltip(st);
                            st.text_blink = 0.0;
                            queue_dirty_ui(st);
                            st.dirty_pending = false;
                            return Some(st.dirty_rect.take().map(|r| (st.hwnd, r)));
                        }
                    }
                    if cp_rect.contains(x, y) {
                        return Some(None);
                    }
                }
                st.color_picker_open = false;
                st.color_hover = None;
                update_tooltip(st);
                queue_dirty_ui(st);
                st.dirty_pending = false;
                Some(st.dirty_rect.take().map(|r| (st.hwnd, r)))
            });
            if let Some(maybe_dirty) = swatch_hit {
                if let Some((h, r)) = maybe_dirty {
                    InvalidateRect(h, &r, 0);
                    UpdateWindow(h);
                }
                return 0;
            }

            let clicked_hit = STATE.with(|s| {
                let borrow = s.try_borrow().ok()?;
                let st = borrow.as_ref()?;
                hit_test_toolbar(&st.buttons, st.sel, x, y).map(|hit| match hit {
                    ToolbarHit::Button(i) => Some(st.buttons[i].kind),
                    ToolbarHit::Consume => None,
                })
            });
            if let Some(maybe_kind) = clicked_hit {
                if let Some(kind) = maybe_kind {
                    handle_button_click(kind);
                }
                return 0;
            }

            let (need_capture, immediate_dirty) = STATE.with(|s| {
                let Ok(mut borrow) = s.try_borrow_mut() else {
                    return (false, None);
                };
                let Some(st) = borrow.as_mut() else {
                    return (false, None);
                };
                if st.sel.is_some() && st.tool != Tool::Select {
                    let c = current_color(st);
                    match st.tool {
                        Tool::Text => {
                            if let Some((idx, (_, _, bw, bh))) = hit_test_text(st, x, y) {
                                let adj = if st.text_active {
                                    adjusted_text_index_after_commit(st.text_edit_idx, &st.text_buf, idx)
                                } else {
                                    Some(idx)
                                };
                                commit_text_edit(st);
                                if let Some(adj_idx) = adj {
                                    if begin_text_drag(st, adj_idx, (bw, bh), x, y) {
                                        st.dirty_pending = false;
                                        return (true, st.dirty_rect.take().map(|r| (st.hwnd, r)));
                                    }
                                }
                                queue_dirty_ui(st);
                                st.dirty_pending = false;
                                return (false, st.dirty_rect.take().map(|r| (st.hwnd, r)));
                            }
                            start_text_edit(st, x, y);
                            st.dirty_pending = false;
                            return (false, st.dirty_rect.take().map(|r| (st.hwnd, r)));
                        }
                        Tool::Pen => {
                            commit_active_edit(st);
                            st.drag = DragMode::Drawing;
                            st.active_ann = Some(Annotation::Pen {
                                points: vec![(x as f32, y as f32)],
                                color: c,
                                width: st.stroke_size as f32,
                            });
                            return (true, None);
                        }
                        Tool::Blur => {
                            commit_active_edit(st);
                            st.drag = DragMode::Drawing;
                            let p = (x as f32, y as f32);
                            st.active_ann = Some(Annotation::Blur {
                                start: p,
                                end: p,
                                color: c,
                                mode: st.blur_mode,
                            });
                            return (true, None);
                        }
                        Tool::Instruction => {
                            if let Some(idx) = hit_test_instruction_badge(&st.annotations, x, y) {
                                commit_active_edit(st);
                                if begin_instruction_drag(st, idx, x, y) {
                                    st.dirty_pending = false;
                                    return (true, st.dirty_rect.take().map(|r| (st.hwnd, r)));
                                }
                            }
                            if let Some(idx) = hit_test_instruction_tail(&st.annotations, x, y) {
                                commit_active_edit(st);
                                if begin_instruction_tail_drag(st, idx, x, y) {
                                    st.dirty_pending = false;
                                    return (true, st.dirty_rect.take().map(|r| (st.hwnd, r)));
                                }
                            }
                            if let Some(idx) = hit_test_instruction_bubble(st, x, y) {
                                start_instruction_edit(st, idx);
                                st.dirty_pending = false;
                                return (false, st.dirty_rect.take().map(|r| (st.hwnd, r)));
                            }
                            commit_active_edit(st);
                            let count = st
                                .annotations
                                .iter()
                                .filter(|a| matches!(a, Annotation::Instruction { .. }))
                                .count();
                            if count >= INSTRUCTION_MAX_NUM as usize {
                                return (false, None);
                            }
                            let num = next_instruction_num(&st.annotations);
                            st.drag = DragMode::Drawing;
                            st.active_ann = Some(Annotation::Instruction {
                                num,
                                pos: (x as f32, y as f32),
                                tail: None,
                                color: c,
                                comment: String::new(),
                                size: st.instruction_size as f32,
                            });
                            return (true, None);
                        }
                        Tool::Marker => {
                            commit_active_edit(st);
                            st.drag = DragMode::Drawing;
                            st.active_ann = Some(Annotation::Marker {
                                points: vec![(x as f32, y as f32)],
                                color: c,
                                width: st.marker_size as f32,
                            });
                            return (true, None);
                        }
                        Tool::Line => {
                            commit_active_edit(st);
                            st.drag = DragMode::Drawing;
                            st.active_ann = Some(Annotation::Line {
                                start: (x as f32, y as f32),
                                end: (x as f32, y as f32),
                                color: c,
                                width: st.stroke_size as f32,
                            });
                            return (true, None);
                        }
                        Tool::Arrow => {
                            commit_active_edit(st);
                            st.drag = DragMode::Drawing;
                            st.active_ann = Some(Annotation::Arrow {
                                start: (x as f32, y as f32),
                                end: (x as f32, y as f32),
                                color: c,
                                width: st.stroke_size as f32,
                            });
                            return (true, None);
                        }
                        Tool::Rect => {
                            commit_active_edit(st);
                            st.drag = DragMode::Drawing;
                            st.active_ann = Some(Annotation::Rect {
                                start: (x as f32, y as f32),
                                end: (x as f32, y as f32),
                                color: c,
                                width: st.stroke_size as f32,
                            });
                            return (true, None);
                        }
                        Tool::Select => {}
                    }
                }

                if let Some(sel_raw) = st.sel {
                    let r = sel_raw.normalized();
                    let rm = hit_test_resize(r, x, y);
                    if rm != DragMode::None {
                        commit_active_edit(st);
                        clear_tooltip(st);
                        st.drag = rm;
                        st.drag_start = (x, y);
                        st.sel_origin = r;
                        return (true, None);
                    }
                    if let Some(idx) = hit_test_instruction_badge(&st.annotations, x, y) {
                        commit_active_edit(st);
                        if begin_instruction_drag(st, idx, x, y) {
                            st.dirty_pending = false;
                            return (true, st.dirty_rect.take().map(|r| (st.hwnd, r)));
                        }
                    }
                    if let Some(idx) = hit_test_instruction_tail(&st.annotations, x, y) {
                        commit_active_edit(st);
                        if begin_instruction_tail_drag(st, idx, x, y) {
                            st.dirty_pending = false;
                            return (true, st.dirty_rect.take().map(|r| (st.hwnd, r)));
                        }
                    }
                    if let Some((idx, (_, _, bw, bh))) = hit_test_text(st, x, y) {
                        commit_active_edit(st);
                        if begin_text_drag(st, idx, (bw, bh), x, y) {
                            st.dirty_pending = false;
                            return (true, st.dirty_rect.take().map(|r| (st.hwnd, r)));
                        }
                    }
                    if r.contains(x, y) {
                        commit_active_edit(st);
                        clear_tooltip(st);
                        st.drag = DragMode::Moving;
                        st.drag_start = (x, y);
                        st.sel_origin = r;
                        return (true, None);
                    }
                }

                // Start fresh selection anywhere across all 3 monitors
                commit_active_edit(st);
                clear_tooltip(st);
                st.sel = Some(RECT::new(x, y, x, y));
                st.annotations.clear();
                st.hover_text = None;
                st.drag_text_idx = None;
                st.hover_instruction = None;
                st.hover_instruction_tail = None;
                st.drag_instruction_idx = None;
                st.tool = Tool::Select;
                st.drag = DragMode::Selecting;
                st.drag_start = (x, y);
                queue_dirty_full(st);
                (true, None)
            });

            if let Some((h, r)) = immediate_dirty {
                InvalidateRect(h, &r, 0);
                UpdateWindow(h);
            }
            if need_capture {
                SetCapture(hwnd);
            }
            0
        }
        WM_MOUSEMOVE => {
            let x = loword_i32(lparam);
            let y = hiword_i32(lparam);
            let immediate = STATE.with(|s| {
                if let Ok(mut borrow) = s.try_borrow_mut() {
                    if let Some(st) = borrow.as_mut() {
                    match st.drag {
                        DragMode::None => {
                            let mut new_cp_hover = None;
                            let mut over_cp = false;
                            if st.color_picker_open {
                                if let Some((cp_rect, swatches)) = color_picker_rects(st) {
                                    over_cp = cp_rect.contains(x, y);
                                    for (i, sw) in swatches.iter().enumerate() {
                                        if sw.contains(x, y) {
                                            new_cp_hover = Some(i);
                                            break;
                                        }
                                    }
                                }
                            }
                            let hover_changed = new_cp_hover != st.color_hover;
                            if hover_changed {
                                st.color_hover = new_cp_hover;
                            }

                            let new_hover = if over_cp {
                                None
                            } else {
                                match hit_test_toolbar(&st.buttons, st.sel, x, y) {
                                    Some(ToolbarHit::Button(i)) => Some(i),
                                    _ => None,
                                }
                            };
                            let btn_changed = new_hover != st.hover_btn;
                            if btn_changed {
                                st.hover_btn = new_hover;
                            }
                            let over_resize = st.tool == Tool::Select
                                && st.sel.is_some_and(|s| hit_test_resize(s.normalized(), x, y) != DragMode::None);
                            let new_hover_instruction = if new_hover.is_none()
                                && new_cp_hover.is_none()
                                && !over_resize
                                && !is_editing_inline(st)
                                && can_move_instruction(st.tool)
                            {
                                hit_test_instruction_badge(&st.annotations, x, y)
                            } else {
                                None
                            };
                            let instruction_hover_changed = new_hover_instruction != st.hover_instruction;
                            if instruction_hover_changed {
                                st.hover_instruction = new_hover_instruction;
                            }
                            let new_hover_instruction_tail = if new_hover.is_none()
                                && new_cp_hover.is_none()
                                && !over_resize
                                && new_hover_instruction.is_none()
                                && !st.text_active
                                && can_move_instruction(st.tool)
                            {
                                hit_test_instruction_tail(&st.annotations, x, y)
                            } else {
                                None
                            };
                            let instruction_tail_hover_changed = new_hover_instruction_tail != st.hover_instruction_tail;
                            if instruction_tail_hover_changed {
                                st.hover_instruction_tail = new_hover_instruction_tail;
                            }
                            let new_hover_text = if new_hover.is_none()
                                && new_cp_hover.is_none()
                                && !over_resize
                                && new_hover_instruction.is_none()
                                && new_hover_instruction_tail.is_none()
                                && !is_editing_inline(st)
                                && can_move_text(st.tool)
                            {
                                hit_test_text(st, x, y).map(|(i, _)| i)
                            } else {
                                None
                            };
                            let text_hover_changed = new_hover_text != st.hover_text;
                            if text_hover_changed {
                                st.hover_text = new_hover_text;
                            }
                            if hover_changed || btn_changed {
                                update_tooltip(st);
                                queue_dirty_ui(st);
                            } else if text_hover_changed || instruction_hover_changed || instruction_tail_hover_changed {
                                queue_dirty_ui(st);
                            }
                            if new_hover.is_some() || new_cp_hover.is_some() {
                                SetCursor(LoadCursorW(0, IDC_HAND));
                            } else if new_hover_text.is_some()
                                || new_hover_instruction.is_some()
                                || new_hover_instruction_tail.is_some()
                            {
                                SetCursor(LoadCursorW(0, IDC_SIZEALL));
                            } else if let Some(sel) = st.sel {
                                if st.tool == Tool::Text {
                                    SetCursor(LoadCursorW(0, IDC_IBEAM));
                                } else if st.tool != Tool::Select {
                                    SetCursor(LoadCursorW(0, IDC_CROSS));
                                } else {
                                    let r = sel.normalized();
                                    let rm = hit_test_resize(r, x, y);
                                    if rm != DragMode::None {
                                        SetCursor(LoadCursorW(0, cursor_for_mode(rm)));
                                    } else if r.contains(x, y) {
                                        SetCursor(LoadCursorW(0, IDC_SIZEALL));
                                    } else {
                                        SetCursor(LoadCursorW(0, IDC_CROSS));
                                    }
                                }
                            }
                        }
                        DragMode::Selecting => {
                            st.sel = Some(RECT::new(st.drag_start.0, st.drag_start.1, x, y));
                            queue_dirty_ui(st);
                        }
                        DragMode::Moving => {
                            let dx = x - st.drag_start.0;
                            let dy = y - st.drag_start.1;
                            let o = st.sel_origin;
                            let w = o.width();
                            let h = o.height();
                            let nl = (o.left + dx).clamp(0, (st.capture.width - w).max(0));
                            let nt = (o.top + dy).clamp(0, (st.capture.height - h).max(0));
                            st.sel = Some(RECT::new(nl, nt, nl + w, nt + h));
                            queue_dirty_ui(st);
                        }
                        DragMode::ResizeNW | DragMode::ResizeN | DragMode::ResizeNE
                        | DragMode::ResizeE | DragMode::ResizeSE | DragMode::ResizeS
                        | DragMode::ResizeSW | DragMode::ResizeW => {
                            let mut r = st.sel_origin;
                            match st.drag {
                                DragMode::ResizeNW => { r.left = x; r.top = y; }
                                DragMode::ResizeN  => { r.top = y; }
                                DragMode::ResizeNE => { r.right = x; r.top = y; }
                                DragMode::ResizeE  => { r.right = x; }
                                DragMode::ResizeSE => { r.right = x; r.bottom = y; }
                                DragMode::ResizeS  => { r.bottom = y; }
                                DragMode::ResizeSW => { r.left = x; r.bottom = y; }
                                DragMode::ResizeW  => { r.left = x; }
                                _ => {}
                            }
                            st.sel = Some(r);
                            queue_dirty_ui(st);
                        }
                        DragMode::Drawing => {
                            if let Some(ref mut ann) = st.active_ann {
                                match ann {
                                    Annotation::Pen { points, .. } | Annotation::Marker { points, .. } => {
                                        points.push((x as f32, y as f32));
                                    }
                                    Annotation::Line { end, .. }
                                    | Annotation::Arrow { end, .. }
                                    | Annotation::Rect { end, .. }
                                    | Annotation::Blur { end, .. } => {
                                        *end = (x as f32, y as f32);
                                    }
                                    Annotation::Instruction { pos, tail, .. } => {
                                        let dist = (x as f32 - pos.0).hypot(y as f32 - pos.1);
                                        *tail = if dist > INSTRUCTION_TAIL_MIN {
                                            Some((x as f32, y as f32))
                                        } else {
                                            None
                                        };
                                    }
                                    Annotation::Text { .. } => {}
                                }
                                queue_dirty_ui(st);
                            }
                        }
                        DragMode::MovingText => {
                            if let Some(idx) = st.drag_text_idx {
                                let dx = (x - st.drag_start.0) as f32;
                                let dy = (y - st.drag_start.1) as f32;
                                if move_text_annotation(
                                    &mut st.annotations,
                                    idx,
                                    st.drag_text_origin,
                                    st.drag_text_size,
                                    (dx, dy),
                                    (st.capture.width, st.capture.height),
                                ) {
                                    queue_dirty_ui(st);
                                }
                            }
                        }
                        DragMode::MovingInstruction => {
                            if let Some(idx) = st.drag_instruction_idx {
                                let dx = (x - st.drag_start.0) as f32;
                                let dy = (y - st.drag_start.1) as f32;
                                if move_instruction_annotation(
                                    &mut st.annotations,
                                    idx,
                                    st.drag_instruction_origin,
                                    st.drag_instruction_tail_origin,
                                    (dx, dy),
                                    (st.capture.width, st.capture.height),
                                ) {
                                    queue_dirty_ui(st);
                                }
                            }
                        }
                        DragMode::MovingInstructionTail => {
                            if let Some(idx) = st.drag_instruction_idx {
                                if move_instruction_tail(
                                    &mut st.annotations,
                                    idx,
                                    x as f32,
                                    y as f32,
                                    (st.capture.width, st.capture.height),
                                ) {
                                    queue_dirty_ui(st);
                                }
                            }
                        }
                    }
                    if st.dirty_pending && st.last_paint.elapsed() >= Duration::from_millis(14) {
                        st.dirty_pending = false;
                        return st.dirty_rect.take();
                    }
                    }
                }
                None
            });
            if let Some(r) = immediate {
                InvalidateRect(hwnd, &r, 0);
                UpdateWindow(hwnd);
            }
            0
        }
        WM_LBUTTONUP => {
            let x = loword_i32(lparam);
            let y = hiword_i32(lparam);
            let (need_release, dirty) = STATE.with(|s| {
                let Ok(mut borrow) = s.try_borrow_mut() else {
                    return (false, None);
                };
                let Some(st) = borrow.as_mut() else {
                    return (false, None);
                };
                if st.drag != DragMode::None {
                    if st.drag == DragMode::Drawing {
                        if let Some(ann) = st.active_ann.take() {
                            let is_instruction = matches!(ann, Annotation::Instruction { .. });
                            if is_drawn_annotation_valid(&ann) {
                                let new_idx = st.annotations.len();
                                st.annotations.push(ann);
                                st.ann_anim.push(0.0);
                                if is_instruction {
                                    st.drag = DragMode::None;
                                    start_instruction_edit(st, new_idx);
                                    st.dirty_pending = false;
                                    return (true, st.dirty_rect.take());
                                }
                            }
                        }
                    } else if st.drag == DragMode::MovingText {
                        st.drag_text_idx = None;
                        st.hover_text = hit_test_text(st, x, y).map(|(i, _)| i);
                    } else if st.drag == DragMode::MovingInstruction {
                        st.drag_instruction_idx = None;
                        st.hover_instruction = hit_test_instruction_badge(&st.annotations, x, y);
                    } else if st.drag == DragMode::MovingInstructionTail {
                        st.drag_instruction_idx = None;
                        st.hover_instruction_tail = hit_test_instruction_tail(&st.annotations, x, y);
                    } else if let Some(sel) = st.sel {
                        let n = sel.normalized();
                        if n.width() < 4 || n.height() < 4 {
                            st.sel = None;
                        } else {
                            st.sel = Some(n);
                        }
                    }
                    st.drag = DragMode::None;
                    queue_dirty_ui(st);
                    st.dirty_pending = false;
                    return (true, st.dirty_rect.take());
                }
                (false, None)
            });
            if let Some(r) = dirty {
                InvalidateRect(hwnd, &r, 0);
                UpdateWindow(hwnd);
            }
            if need_release {
                ReleaseCapture();
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            let x = loword_i32(lparam);
            let y = hiword_i32(lparam);
            let dirty = STATE.with(|s| {
                let Ok(mut borrow) = s.try_borrow_mut() else { return None };
                let st = borrow.as_mut()?;
                if can_move_instruction(st.tool) {
                    let hit = hit_test_instruction_badge(&st.annotations, x, y)
                        .or_else(|| hit_test_instruction_bubble(st, x, y));
                    if let Some(idx) = hit {
                        start_instruction_edit(st, idx);
                        st.dirty_pending = false;
                        return st.dirty_rect.take().map(|r| (st.hwnd, r));
                    }
                }
                if can_move_text(st.tool) {
                    if let Some((idx, _)) = hit_test_text(st, x, y) {
                        start_existing_text_edit(st, idx);
                        st.dirty_pending = false;
                        return st.dirty_rect.take().map(|r| (st.hwnd, r));
                    }
                }
                None
            });
            if let Some((h, r)) = dirty {
                InvalidateRect(h, &r, 0);
                UpdateWindow(h);
            }
            0
        }
        WM_RBUTTONUP => {
            close_overlay();
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub(crate) fn render_toolbar_preview(path: &str) -> Result<(), String> {
    let pw = 760i32;
    let ph = 560i32;
    let sel = RECT::new(152, 66, 574, 412);
    let mut bgra = vec![0u8; (pw * ph * 4) as usize];
    for y in 0..ph {
        for x in 0..pw {
            let idx = ((y * pw + x) * 4) as usize;
            let in_sel = x >= sel.left && x < sel.right && y >= sel.top && y < sel.bottom;
            let (b, g, r) = if in_sel {
                let fy = (y - sel.top) as f32 / (sel.bottom - sel.top) as f32;
                let fx = (x - sel.left) as f32 / (sel.right - sel.left) as f32;
                (
                    (34.0 + fy * 14.0 + fx * 6.0) as u8,
                    (27.0 + fy * 10.0) as u8,
                    (22.0 + fy * 7.0) as u8,
                )
            } else {
                let fy = y as f32 / ph as f32;
                ((18.0 + fy * 8.0) as u8, (14.0 + fy * 6.0) as u8, (11.0 + fy * 5.0) as u8)
            };
            bgra[idx] = b;
            bgra[idx + 1] = g;
            bgra[idx + 2] = r;
            bgra[idx + 3] = 255;
        }
    }

    fn noop_rect(_: RECT) {}
    fn noop_u32(_: u32) {}
    fn noop_add(_: SnapshotPayload) {}
    fn noop_closed() {}
    fn noop_notify(_: String, _: String, _: u32) {}

    unsafe {
        let mut bmp: *mut GpBitmap = ptr::null_mut();
        if GdipCreateBitmapFromScan0(pw, ph, pw * 4, PixelFormat32bppARGB, bgra.as_mut_ptr(), &mut bmp) != 0
            || bmp.is_null()
        {
            return Err("GdipCreateBitmapFromScan0 failed for toolbar preview".into());
        }
        let mut g: *mut GpGraphics = ptr::null_mut();
        if GdipGetImageGraphicsContext(bmp, &mut g) == 0 && !g.is_null() {
            GdipSetSmoothingMode(g, SmoothingModeHighQuality);
            GdipSetPixelOffsetMode(g, PixelOffsetModeHighQuality);
            GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);

            fill_round(g, 60.0, 48.0, 640.0, 424.0, 12.0, 0xFF_0E1219);
            stroke_round(g, RectF::new(60.0, 48.0, 640.0, 424.0), 12.0, 0xFF_1D2430, 1.0);
            fill_round(g, 92.0, 110.0, 576.0, 48.0, 8.0, 0xFF_131922);
            fill_round(g, 92.0, 176.0, 320.0, 16.0, 5.0, 0xFF_1B2330);
            fill_round(g, 92.0, 204.0, 260.0, 12.0, 5.0, 0xFF_161D28);
            fill_round(g, 92.0, 238.0, 440.0, 12.0, 5.0, 0xFF_161D28);
            fill_round(g, 92.0, 264.0, 390.0, 12.0, 5.0, 0xFF_161D28);
            fill_round(g, 92.0, 308.0, 576.0, 120.0, 8.0, 0xFF_131922);

            GdipSetClipRectI(g, sel.left, sel.top, sel.width(), sel.height(), COMBINE_MODE_REPLACE);
            fill_round(g, 120.0, 78.0, 520.0, 368.0, 10.0, 0xFF_161D28);
            fill_round(g, 178.0, 104.0, 14.0, 14.0, 7.0, 0xFF_334155);
            fill_round(g, 200.0, 104.0, 14.0, 14.0, 7.0, 0xFF_334155);
            fill_round(g, 222.0, 104.0, 14.0, 14.0, 7.0, 0xFF_334155);
            fill_round(g, 178.0, 140.0, 366.0, 74.0, 8.0, 0xFF_1E2736);
            stroke_round(g, RectF::new(178.0, 140.0, 366.0, 74.0), 8.0, 0xFF_2D3A4F, 1.0);
            fill_round(g, 198.0, 160.0, 180.0, 12.0, 4.0, 0xFF_64748B);
            fill_round(g, 198.0, 182.0, 290.0, 10.0, 4.0, 0xFF_3E4C63);
            fill_round(g, 178.0, 240.0, 210.0, 12.0, 4.0, 0xFF_475569);
            fill_round(g, 178.0, 266.0, 220.0, 10.0, 4.0, 0xFF_334155);
            fill_round(g, 178.0, 290.0, 180.0, 10.0, 4.0, 0xFF_334155);
            fill_round(g, 178.0, 344.0, 160.0, 38.0, 7.0, 0xFF_2563EB);
            fill_round(g, 354.0, 344.0, 190.0, 38.0, 7.0, 0xFF_1E2736);
            GdipResetClip(g);

            let (pill_fam, pill_font) = create_geist_font(13.5, true);
            let mut pill_fmt: *mut GpStringFormat = ptr::null_mut();
            if GdipCreateStringFormat(0, 0, &mut pill_fmt) == 0 && !pill_fmt.is_null() {
                GdipSetStringFormatAlign(pill_fmt, StringAlignmentCenter);
                GdipSetStringFormatLineAlign(pill_fmt, StringAlignmentCenter);
            }
            let (tooltip_fam, tooltip_font) = create_geist_font(TT_LABEL_FONT_PX, true);
            let mut tooltip_key_font: *mut GpFont = ptr::null_mut();
            if !tooltip_fam.is_null()
                && GdipCreateFont(tooltip_fam, TT_KEY_FONT_PX, FontStyleBold, UnitPixel, &mut tooltip_key_font) != 0
            {
                tooltip_key_font = ptr::null_mut();
            }
            let tooltip_fmt = create_typographic_format();
            if !tooltip_fmt.is_null() {
                GdipSetStringFormatAlign(tooltip_fmt, StringAlignmentCenter);
                GdipSetStringFormatLineAlign(tooltip_fmt, StringAlignmentCenter);
            }

            let mut st = OverlayState {
                hwnd: 0,
                owner_hwnd: 0,
                capture: DesktopCapture::empty(pw, ph),
                sel: Some(sel),
                drag: DragMode::None,
                drag_start: (0, 0),
                sel_origin: sel,
                tool: Tool::Arrow,
                custom_color: 0xFFFF_3B30,
                color_picker_open: false,
                color_picker_anim: 0.0,
                color_hover: None,
                annotations: vec![
                    Annotation::Rect {
                        start: (190.0, 150.0),
                        end: (504.0, 204.0),
                        color: 0xFF3B_82F6,
                        width: 4.0,
                    },
                    Annotation::Blur {
                        start: (178.0, 234.0),
                        end: (406.0, 282.0),
                        color: 0xFF1C_1C1E,
                        mode: BlurMode::Mosaic,
                    },
                    Annotation::Instruction {
                        num: 1,
                        pos: (338.0, 310.0),
                        tail: Some((372.0, 282.0)),
                        color: 0xFFFF_3B30,
                        comment: "Hidden key".into(),
                        size: DEFAULT_INSTRUCTION_SIZE as f32,
                    },
                    Annotation::Arrow {
                        start: (454.0, 250.0),
                        end: (410.0, 210.0),
                        color: 0xFFFF_3B30,
                        width: 4.0,
                    },
                    Annotation::Text {
                        pos: (424.0, 254.0),
                        text: "Highlight".into(),
                        color: 0xFFFF_3B30,
                        size: 22.0,
                    },
                ],
                ann_anim: Vec::new(),
                active_ann: None,
                buttons: Vec::new(),
                hover_btn: Some(1),
                hover_anim: [0.0; 20],
                tooltip_spec: None,
                tooltip_rect: RECT::default(),
                tooltip_anim: 0.0,
                ui_reveal: 1.0,
                dash_offset: 0.0,
                last_frame: Instant::now(),
                last_paint: Instant::now(),
                text_size: DEFAULT_TEXT_SIZE,
                stroke_size: 4,
                marker_size: DEFAULT_MARKER_SIZE,
                instruction_size: DEFAULT_INSTRUCTION_SIZE,
                text_active: false,
                text_edit_idx: None,
                text_edit_color: 0,
                text_edit_size: DEFAULT_TEXT_SIZE,
                text_pos: (0.0, 0.0),
                text_buf: String::new(),
                text_cursor: 0,
                text_blink: 0.0,
                pending_surrogate: None,
                blur_mode: BlurMode::Mosaic,
                instruction_edit_idx: None,
                instruction_edit_orig: String::new(),
                hover_instruction: None,
                hover_instruction_tail: None,
                drag_instruction_idx: None,
                drag_instruction_origin: (0.0, 0.0),
                drag_instruction_tail_origin: None,
                hover_text: None,
                drag_text_idx: None,
                drag_text_origin: (0.0, 0.0),
                drag_text_size: (0.0, 0.0),
                pill_fam,
                pill_font,
                pill_fmt,
                tooltip_fam,
                tooltip_font,
                tooltip_key_font,
                tooltip_fmt,
                bb_dc: 0,
                bb_bmp: 0,
                bb_old: 0,
                src_dc: 0,
                src_old: 0,
                dirty_pending: false,
                dirty_rect: None,
                prev_ui_rect: None,
                save_format: SaveFormat::Png,
                _jpeg_quality: 100,
                save_dir: String::new(),
                set_count: 0,
                multi_mode: false,
                toolbar_shortcuts: ToolbarShortcuts::default(),
                on_selection_saved: noop_rect,
                on_color_changed: noop_u32,
                on_text_size_changed: noop_u32,
                on_stroke_size_changed: noop_u32,
                on_marker_size_changed: noop_u32,
                on_instruction_size_changed: noop_u32,
                on_add_to_set: noop_add,
                on_overlay_closed: noop_closed,
                on_notify: noop_notify,
                closing: false,
            };
            st.hover_anim[1] = 1.0;

            let snap_pixels = bgra.clone();
            compute_layout(&mut st);
            render_annotations_with_context(
                g,
                &st.annotations,
                &RenderContext {
                    ox: 0.0,
                    oy: 0.0,
                    src: Some(PixelSource { pixels: &snap_pixels, width: pw, height: ph }),
                    crop: Some((sel.left as f32, sel.top as f32, sel.width() as f32, sel.height() as f32)),
                    hide_instruction_idx: None,
                    hide_text_idx: None,
                    draw_instruction_bubbles: true,
                },
            );
            draw_selection_chrome(g, &st, sel, pw);
            draw_toolbars(g, &st);

            if let Some(save_btn) = st.buttons.iter().find(|b| b.kind == ButtonKind::Save) {
                let spec = TooltipSpec {
                    label: "Save",
                    keys: vec!["Ctrl".into(), "S".into()],
                    swatch: None,
                };
                let (tw, th) = measure_tooltip_on_graphics(
                    g,
                    st.tooltip_font,
                    st.tooltip_key_font,
                    st.tooltip_fmt,
                    &spec,
                    TextRenderingHintAntiAliasGridFit,
                );
                let mon = RECT::new(0, 0, pw, ph);
                let tt_rect = compute_tooltip_rect(save_btn.rect, TooltipSide::Below, (tw, th), sel, mon, None, 10);
                draw_tooltip_pill(
                    g,
                    TooltipFonts { label: st.tooltip_font, key: st.tooltip_key_font, fmt: st.tooltip_fmt },
                    tt_rect,
                    &spec,
                    1.0,
                    TextRenderingHintAntiAliasGridFit,
                );
            }

            if !st.tooltip_fmt.is_null() { GdipDeleteStringFormat(st.tooltip_fmt); }
            if !st.tooltip_key_font.is_null() { GdipDeleteFont(st.tooltip_key_font); }
            if !st.tooltip_font.is_null() { GdipDeleteFont(st.tooltip_font); }
            if !st.tooltip_fam.is_null() { GdipDeleteFontFamily(st.tooltip_fam); }
            if !st.pill_fmt.is_null() { GdipDeleteStringFormat(st.pill_fmt); }
            if !st.pill_font.is_null() { GdipDeleteFont(st.pill_font); }
            if !st.pill_fam.is_null() { GdipDeleteFontFamily(st.pill_fam); }
            GdipDeleteGraphics(g);
        }
        GdipDisposeImage(bmp);
    }

    save_bgra_to_file_with_quality(&bgra, pw, ph, path, 100)
}

pub(crate) fn render_instruction_handle_preview(path: &str) -> Result<(), String> {
    let pw = 760i32;
    let ph = 300i32;
    let mut bgra = vec![0u8; (pw * ph * 4) as usize];
    for y in 0..ph {
        for x in 0..pw {
            let idx = ((y * pw + x) * 4) as usize;
            let checker = ((x / 20) + (y / 20)) % 2 == 0;
            let v: u8 = if y < ph / 2 {
                if checker { 238 } else { 222 }
            } else if checker {
                32
            } else {
                44
            };
            bgra[idx] = v;
            bgra[idx + 1] = v;
            bgra[idx + 2] = v;
            bgra[idx + 3] = 255;
        }
    }
    let anns = vec![
        Annotation::Instruction {
            num: 1,
            pos: (90.0, 58.0),
            tail: Some((162.0, 120.0)),
            color: 0xFFFF_3B30,
            comment: "Size 28".into(),
            size: 28.0,
        },
        Annotation::Instruction {
            num: 2,
            pos: (330.0, 58.0),
            tail: Some((404.0, 120.0)),
            color: 0xFF00_7AFF,
            comment: "Default 40".into(),
            size: 40.0,
        },
        Annotation::Instruction {
            num: 3,
            pos: (590.0, 62.0),
            tail: Some((670.0, 126.0)),
            color: 0xFF34_C759,
            comment: "Large 52".into(),
            size: 52.0,
        },
        Annotation::Instruction {
            num: 4,
            pos: (118.0, 212.0),
            tail: Some((192.0, 274.0)),
            color: 0xFFFF_CC00,
            comment: "Idle".into(),
            size: 40.0,
        },
        Annotation::Instruction {
            num: 5,
            pos: (360.0, 212.0),
            tail: Some((434.0, 274.0)),
            color: 0xFFAF_52DE,
            comment: "Hover".into(),
            size: 40.0,
        },
        Annotation::Instruction {
            num: 6,
            pos: (596.0, 212.0),
            tail: Some((670.0, 274.0)),
            color: 0xFFFF_3B30,
            comment: "Exported".into(),
            size: 40.0,
        },
    ];
    let src_copy = bgra.clone();
    unsafe {
        let mut bmp: *mut GpBitmap = ptr::null_mut();
        if GdipCreateBitmapFromScan0(pw, ph, pw * 4, PixelFormat32bppARGB, bgra.as_mut_ptr(), &mut bmp) != 0
            || bmp.is_null()
        {
            return Err("GdipCreateBitmapFromScan0 failed for instruction handle preview".into());
        }
        let mut g: *mut GpGraphics = ptr::null_mut();
        if GdipGetImageGraphicsContext(bmp, &mut g) == 0 && !g.is_null() {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
            render_annotations_with_context(
                g,
                &anns,
                &RenderContext {
                    ox: 0.0,
                    oy: 0.0,
                    src: Some(PixelSource { pixels: &src_copy, width: pw, height: ph }),
                    crop: Some((0.0, 0.0, pw as f32, ph as f32)),
                    hide_instruction_idx: None,
                    hide_text_idx: None,
                    draw_instruction_bubbles: true,
                },
            );
            // Draw overlay-only grab handles on indices 0..=4; leave #6 (idx 5) bare to mirror export.
            for (idx, ann) in anns.iter().enumerate() {
                if idx == 5 {
                    continue;
                }
                let Annotation::Instruction { tail: Some(t), size, .. } = ann else { continue };
                let is_hovered = idx == 1 || idx == 4;
                let is_dragged = idx == 2;
                if let Some(style) =
                    instruction_tail_handle_style(Tool::Instruction, false, is_dragged, is_hovered)
                {
                    draw_instruction_tail_handle(g, *t, *size, style);
                }
            }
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
    fn tooltip_specs_cover_buttons_and_palette() {
        assert_eq!(PALETTE_NAMES.len(), PALETTE.len());
        let defaults = ToolbarShortcuts::default();
        let check = |sc: &ToolbarShortcuts, kind, label, keys: &[&str]| {
            let s = tooltip_spec_for_button(kind, 0xFFFF_3B30, sc).unwrap();
            assert_eq!(s.label, label);
            let want: Vec<String> = keys.iter().map(|v| (*v).to_string()).collect();
            assert_eq!(s.keys, want);
        };
        check(&defaults, ButtonKind::Copy, "Copy", &["Ctrl", "C"]);
        check(&defaults, ButtonKind::Save, "Save", &["Ctrl", "S"]);
        check(&defaults, ButtonKind::AddToSet, "Add to set · multi", &[]);
        check(&defaults, ButtonKind::Close, "Close", &[]);
        check(&defaults, ButtonKind::Undo, "Undo", &[]);
        check(&defaults, ButtonKind::TextDec, "Decrease size", &[]);
        check(&defaults, ButtonKind::TextInc, "Increase size", &[]);
        check(&defaults, ButtonKind::Tool(Tool::Pen), "Pen", &[]);
        check(&defaults, ButtonKind::Tool(Tool::Blur), "Blur", &[]);
        check(&defaults, ButtonKind::Tool(Tool::Instruction), "Instruction", &[]);
        check(&defaults, ButtonKind::Tool(Tool::Line), "Line", &[]);
        check(&defaults, ButtonKind::Tool(Tool::Arrow), "Arrow", &[]);
        check(&defaults, ButtonKind::Tool(Tool::Rect), "Rectangle", &[]);
        check(&defaults, ButtonKind::Tool(Tool::Marker), "Marker", &[]);
        check(&defaults, ButtonKind::Tool(Tool::Text), "Text", &[]);
        check(&defaults, ButtonKind::BlurMosaic, "Mosaic blur", &[]);
        check(&defaults, ButtonKind::BlurSolid, "Solid fill", &[]);
        let color_s = tooltip_spec_for_button(ButtonKind::Color, 0xFFFF_3B30, &defaults).unwrap();
        assert_eq!(color_s.label, "Color");
        assert_eq!(color_s.swatch, Some(0xFFFF_3B30));
        assert!(color_s.keys.is_empty());
        assert_eq!(tooltip_spec_for_button(ButtonKind::TextReadout, 0, &defaults), None);
        assert_eq!(tooltip_spec_for_button(ButtonKind::Tool(Tool::Select), 0, &defaults), None);

        let mut custom = defaults;
        custom.set(ToolbarAction::AddToSet, Some(crate::config::Hotkey::new(MOD_CONTROL, 'M' as u32)));
        custom.set(ToolbarAction::Undo, Some(crate::config::Hotkey::new(MOD_CONTROL, VK_Z as u32)));
        check(&custom, ButtonKind::AddToSet, "Add to set · multi", &["Ctrl", "M"]);
        check(&custom, ButtonKind::Undo, "Undo", &["Ctrl", "Z"]);
        assert_eq!(
            custom.find_match(MOD_CONTROL, 'M' as u32),
            Some(ToolbarAction::AddToSet)
        );
        assert!(matches!(
            button_kind_for_action(ToolbarAction::AddToSet),
            ButtonKind::AddToSet
        ));
    }

    #[test]
    fn tooltip_rect_positions_flips_and_clamps() {
        let mon = RECT::new(0, 0, 1000, 800);
        let sel = RECT::new(200, 200, 600, 500);

        let rect_tuple = |r: RECT| (r.left, r.top, r.right, r.bottom);

        // Action bar centered below button
        let copy_btn = RECT::new(460, 513, 502, 555);
        let r = compute_tooltip_rect(copy_btn, TooltipSide::Below, (110, 28), sel, mon, None, 12);
        assert_eq!(rect_tuple(r), (426, 567, 536, 595));

        let low_btn = RECT::new(460, 740, 502, 782);
        let r = compute_tooltip_rect(low_btn, TooltipSide::Below, (110, 28), sel, mon, None, 12);
        assert_eq!(rect_tuple(r), (426, 700, 536, 728));

        let cp = RECT::new(300, 568, 600, 614);
        let r = compute_tooltip_rect(copy_btn, TooltipSide::Below, (110, 28), sel, mon, Some(cp), 12);
        assert_eq!(rect_tuple(r), (426, 473, 536, 501));

        let right_btn = RECT::new(950, 513, 992, 555);
        let r = compute_tooltip_rect(right_btn, TooltipSide::Below, (110, 28), sel, mon, None, 12);
        assert_eq!(r.right, 996);

        let edit_r = RECT::new(613, 300, 653, 340);
        let r = compute_tooltip_rect(edit_r, TooltipSide::Side, (90, 28), sel, mon, None, 12);
        assert_eq!(rect_tuple(r), (665, 306, 755, 334));

        let edit_edge = RECT::new(950, 300, 990, 340);
        let r = compute_tooltip_rect(edit_edge, TooltipSide::Side, (90, 28), sel, mon, None, 12);
        assert_eq!(rect_tuple(r), (848, 306, 938, 334));

        let edit_l = RECT::new(140, 300, 180, 340);
        let r = compute_tooltip_rect(edit_l, TooltipSide::Side, (90, 28), sel, mon, None, 12);
        assert_eq!(rect_tuple(r), (38, 306, 128, 334));

        let edit_l_edge = RECT::new(10, 300, 50, 340);
        let r = compute_tooltip_rect(edit_l_edge, TooltipSide::Side, (90, 28), sel, mon, None, 12);
        assert_eq!(rect_tuple(r), (62, 306, 152, 334));
    }

    #[test]
    fn text_move_rules_and_clamping() {
        assert!(can_move_text(Tool::Select));
        assert!(can_move_text(Tool::Text));
        assert!(!can_move_text(Tool::Pen));
        assert!(!can_move_text(Tool::Blur));
        assert!(!can_move_text(Tool::Instruction));
        assert!(!can_move_text(Tool::Line));
        assert!(!can_move_text(Tool::Arrow));
        assert!(!can_move_text(Tool::Rect));
        assert!(!can_move_text(Tool::Marker));

        assert!(can_move_instruction(Tool::Select));
        assert!(can_move_instruction(Tool::Instruction));
        assert!(!can_move_instruction(Tool::Pen));
        assert!(!can_move_instruction(Tool::Blur));
        assert!(!can_move_instruction(Tool::Text));

        assert!(point_in_box(10.0, 20.0, (10.0, 20.0, 80.0, 30.0)));
        assert!(point_in_box(90.0, 50.0, (10.0, 20.0, 80.0, 30.0)));
        assert!(!point_in_box(90.5, 25.0, (10.0, 20.0, 80.0, 30.0)));

        assert_eq!(clamp_text_pos((50.0, 60.0), (100.0, 40.0), 800, 600), (50.0, 60.0));
        assert_eq!(clamp_text_pos((-20.0, -5.0), (100.0, 40.0), 800, 600), (0.0, 0.0));
        assert_eq!(clamp_text_pos((760.0, 590.0), (100.0, 40.0), 800, 600), (700.0, 560.0));
        assert_eq!(clamp_text_pos((50.0, 50.0), (900.0, 700.0), 800, 600), (0.0, 0.0));

        let mut anns = vec![
            Annotation::Line { start: (0.0, 0.0), end: (10.0, 10.0), color: 0xFFFF_FFFF, width: 4.0 },
            Annotation::Text { pos: (100.0, 120.0), text: "Hello".into(), color: 0xFFFF_3B30, size: 28.0 },
        ];
        assert!(!move_text_annotation(&mut anns, 0, (0.0, 0.0), (10.0, 10.0), (5.0, 5.0), (800, 600)));
        assert!(!move_text_annotation(&mut anns, 5, (0.0, 0.0), (10.0, 10.0), (5.0, 5.0), (800, 600)));
        assert!(move_text_annotation(&mut anns, 1, (100.0, 120.0), (120.0, 48.0), (40.0, -30.0), (800, 600)));
        match &anns[1] {
            Annotation::Text { pos, .. } => assert_eq!(*pos, (140.0, 90.0)),
            _ => panic!("expected text annotation"),
        }
        assert!(move_text_annotation(&mut anns, 1, (140.0, 90.0), (120.0, 48.0), (900.0, 900.0), (800, 600)));
        match &anns[1] {
            Annotation::Text { pos, .. } => assert_eq!(*pos, (680.0, 552.0)),
            _ => panic!("expected text annotation"),
        }
        assert!(!move_text_annotation(&mut anns, 1, (680.0, 552.0), (120.0, 48.0), (0.0, 0.0), (800, 600)));
    }

    #[test]
    fn commit_text_annotation_updates_or_deletes_existing() {
        let mut anns = vec![Annotation::Text {
            pos: (10.0, 20.0),
            text: "Old".into(),
            color: 0xFFFF_3B30,
            size: 24.0,
        }];
        let mut anim = vec![1.0];

        commit_text_annotation(&mut anns, &mut anim, Some(0), (10.0, 20.0), "Updated\n", 0xFF00_7AFF, 32.0);
        assert_eq!(anns.len(), 1);
        assert_eq!(anim.len(), 1);
        match &anns[0] {
            Annotation::Text { pos, text, color, size } => {
                assert_eq!(*pos, (10.0, 20.0));
                assert_eq!(text, "Updated");
                assert_eq!(*color, 0xFF00_7AFF);
                assert_eq!(*size, 32.0);
            }
            _ => panic!("expected text annotation"),
        }

        // Clearing an existing text annotation removes it cleanly.
        commit_text_annotation(&mut anns, &mut anim, Some(0), (10.0, 20.0), "   \n", 0xFF00_7AFF, 32.0);
        assert!(anns.is_empty());
        assert!(anim.is_empty());

        // Adding a new non-empty text annotation pushes a new entry.
        commit_text_annotation(&mut anns, &mut anim, None, (50.0, 60.0), "Fresh", 0xFFFF_FFFF, 28.0);
        assert_eq!(anns.len(), 1);
        assert_eq!(anim.len(), 1);
    }

    #[test]
    fn instruction_tail_hit_test_and_drag_rules() {
        let mut anns = vec![
            Annotation::Instruction {
                num: 1,
                pos: (100.0, 100.0),
                tail: None,
                color: 0xFFFF_3B30,
                comment: String::new(),
                size: 40.0,
            },
            Annotation::Instruction {
                num: 2,
                pos: (200.0, 200.0),
                tail: Some((300.0, 250.0)),
                color: 0xFF00_7AFF,
                comment: "Click here".into(),
                size: 40.0,
            },
        ];

        assert_eq!(hit_test_instruction_tail(&anns, 300, 250), Some(1));
        assert_eq!(hit_test_instruction_tail(&anns, 310, 250), Some(1));
        assert_eq!(hit_test_instruction_tail(&anns, 320, 250), None);
        assert_eq!(hit_test_instruction_tail(&anns, 100, 100), None);
        assert!(instruction_tail_hit_radius(60.0) > instruction_tail_hit_radius(40.0));

        assert!(move_instruction_tail(&mut anns, 1, 360.0, 290.0, (400, 300)));
        match &anns[1] {
            Annotation::Instruction { pos, tail, .. } => {
                assert_eq!(*pos, (200.0, 200.0));
                assert_eq!(*tail, Some((360.0, 290.0)));
            }
            _ => panic!("expected instruction"),
        }
        assert!(!move_instruction_tail(&mut anns, 1, 360.0, 290.0, (400, 300)));

        // Clamp to capture bounds.
        assert!(move_instruction_tail(&mut anns, 1, 900.0, -50.0, (400, 300)));
        match &anns[1] {
            Annotation::Instruction { tail, .. } => assert_eq!(*tail, Some((400.0, 0.0))),
            _ => panic!("expected instruction"),
        }

        // Pulling the arrow tip back onto the badge removes the arrow cleanly.
        assert!(move_instruction_tail(&mut anns, 1, 205.0, 205.0, (400, 300)));
        match &anns[1] {
            Annotation::Instruction { tail, .. } => assert_eq!(*tail, None),
            _ => panic!("expected instruction"),
        }
    }

    #[test]
    fn instruction_tail_handle_visibility_and_progression() {
        let idle = instruction_tail_handle_style(Tool::Instruction, false, false, false)
            .expect("visible when idle in Instruction tool");
        let idle_sel = instruction_tail_handle_style(Tool::Select, false, false, false)
            .expect("visible when idle in Select tool");
        assert_eq!(idle, idle_sel);
        let hover = instruction_tail_handle_style(Tool::Instruction, false, false, true)
            .expect("visible on hover");
        let drag = instruction_tail_handle_style(Tool::Instruction, false, true, false)
            .expect("visible while dragging");
        assert!(idle.radius < hover.radius && hover.radius < drag.radius);
        assert_eq!(instruction_tail_handle_style(Tool::Arrow, false, false, false), None);
        assert_eq!(instruction_tail_handle_style(Tool::Text, false, false, false), None);
        assert_eq!(instruction_tail_handle_style(Tool::Instruction, true, false, false), None);
    }

    #[test]
    fn drawn_instruction_requires_dragged_arrow_tail() {
        let click_only = Annotation::Instruction {
            num: 1,
            pos: (100.0, 100.0),
            tail: None,
            color: 0xFFFF_3B30,
            comment: String::new(),
            size: 40.0,
        };
        let dragged = Annotation::Instruction {
            num: 1,
            pos: (100.0, 100.0),
            tail: Some((150.0, 130.0)),
            color: 0xFFFF_3B30,
            comment: String::new(),
            size: 40.0,
        };
        assert!(!is_drawn_annotation_valid(&click_only));
        assert!(is_drawn_annotation_valid(&dragged));
        assert!(!is_drawn_annotation_valid(&Annotation::Blur {
            start: (10.0, 10.0),
            end: (12.0, 20.0),
            color: 0,
            mode: BlurMode::Mosaic,
        }));
        assert!(is_drawn_annotation_valid(&Annotation::Blur {
            start: (10.0, 10.0),
            end: (20.0, 20.0),
            color: 0,
            mode: BlurMode::Mosaic,
        }));
    }

    #[test]
    fn adjusted_text_index_handles_empty_commit_removal() {
        assert_eq!(adjusted_text_index_after_commit(Some(0), "", 1), Some(0));
        assert_eq!(adjusted_text_index_after_commit(Some(0), "  \n", 0), None);
        assert_eq!(adjusted_text_index_after_commit(Some(2), "", 1), Some(1));
        assert_eq!(adjusted_text_index_after_commit(Some(0), "keep", 1), Some(1));
        assert_eq!(adjusted_text_index_after_commit(None, "", 1), Some(1));
    }

    #[test]
    fn toolbar_hit_routes_gaps_and_side_misclicks_to_nearest_button() {
        let sel = RECT::new(100, 100, 500, 400);
        // Action bar below selection: [Copy, Save, Close], Edit bar right of selection: [Pen, Undo], Size bar left of Action.
        let buttons = vec![
            ToolbarButton { rect: RECT::new(400, 413, 442, 455), kind: ButtonKind::Copy, group: BarGroup::Action },
            ToolbarButton { rect: RECT::new(446, 413, 488, 455), kind: ButtonKind::Save, group: BarGroup::Action },
            ToolbarButton { rect: RECT::new(513, 300, 553, 340), kind: ButtonKind::Tool(Tool::Pen), group: BarGroup::Edit },
            ToolbarButton { rect: RECT::new(513, 343, 553, 383), kind: ButtonKind::Undo, group: BarGroup::Edit },
            ToolbarButton { rect: RECT::new(240, 413, 282, 455), kind: ButtonKind::TextDec, group: BarGroup::Size },
            ToolbarButton { rect: RECT::new(285, 413, 333, 455), kind: ButtonKind::TextReadout, group: BarGroup::Size },
            ToolbarButton { rect: RECT::new(336, 413, 378, 455), kind: ButtonKind::TextInc, group: BarGroup::Size },
            ToolbarButton { rect: RECT::new(492, 413, 534, 455), kind: ButtonKind::Close, group: BarGroup::Action },
        ];

        // Exact hit and readout consumption.
        assert_eq!(hit_test_toolbar(&buttons, Some(sel), 410, 420), Some(ToolbarHit::Button(0)));
        assert_eq!(hit_test_toolbar(&buttons, Some(sel), 300, 430), Some(ToolbarHit::Consume));

        // Inter-button gap inside Action bar routes to the closer button.
        assert_eq!(hit_test_toolbar(&buttons, Some(sel), 443, 430), Some(ToolbarHit::Button(0)));
        assert_eq!(hit_test_toolbar(&buttons, Some(sel), 445, 430), Some(ToolbarHit::Button(1)));

        // Padding inside Action panel (left of Copy, right of Close) routes to nearest button.
        assert_eq!(hit_test_toolbar(&buttons, Some(sel), 396, 430), Some(ToolbarHit::Button(0)));
        assert_eq!(hit_test_toolbar(&buttons, Some(sel), 537, 430), Some(ToolbarHit::Button(7)));

        // Outer halo beside Close consumes safely instead of dismissing the overlay.
        assert_eq!(hit_test_toolbar(&buttons, Some(sel), 545, 430), Some(ToolbarHit::Consume));

        // Outer gap beside Edit panel (right side misclick) routes to nearest Edit button.
        assert_eq!(hit_test_toolbar(&buttons, Some(sel), 566, 360), Some(ToolbarHit::Button(3)));

        // Gap between Size bar and Action bar routes to closer panel's nearest button.
        assert_eq!(hit_test_toolbar(&buttons, Some(sel), 385, 430), Some(ToolbarHit::Button(6)));
        assert_eq!(hit_test_toolbar(&buttons, Some(sel), 392, 430), Some(ToolbarHit::Button(0)));

        // Selection interior and resize handle stay untouched.
        assert_eq!(hit_test_toolbar(&buttons, Some(sel), 495, 350), None);
        assert_eq!(hit_test_toolbar(&buttons, Some(sel), 504, 350), None);
        assert_eq!(hit_test_toolbar(&buttons, Some(sel), 600, 350), None);

        // No selection -> no hit.
        assert_eq!(hit_test_toolbar(&[], None, 410, 420), None);
    }
}
