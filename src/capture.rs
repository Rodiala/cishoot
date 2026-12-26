use std::cell::Cell;
use std::ffi::c_void;
use std::ptr;

use crate::win32::*;

static GEIST_REGULAR: &[u8] = include_bytes!("../assets/fonts/Geist-Regular.ttf");
static GEIST_BOLD: &[u8] = include_bytes!("../assets/fonts/Geist-Bold.ttf");

thread_local! {
    static GEIST_REG_COL: Cell<*mut GpFontCollection> = const { Cell::new(ptr::null_mut()) };
    static GEIST_BOLD_COL: Cell<*mut GpFontCollection> = const { Cell::new(ptr::null_mut()) };
}

unsafe fn ensure_single_font_collection(slot: &'static std::thread::LocalKey<Cell<*mut GpFontCollection>>, bytes: &[u8]) -> *mut GpFontCollection {
    let existing = slot.with(|c| c.get());
    if !existing.is_null() {
        return existing;
    }
    let mut col: *mut GpFontCollection = ptr::null_mut();
    if GdipNewPrivateFontCollection(&mut col) != 0 || col.is_null() {
        return ptr::null_mut();
    }
    if GdipPrivateAddMemoryFont(col, bytes.as_ptr() as *const c_void, bytes.len() as i32) != 0 {
        let _ = GdipDeletePrivateFontCollection(&mut col);
        return ptr::null_mut();
    }
    slot.with(|c| c.set(col));
    col
}

pub unsafe fn shutdown_fonts() {
    for slot in [&GEIST_REG_COL, &GEIST_BOLD_COL] {
        let mut col = slot.with(|c| c.replace(ptr::null_mut()));
        if !col.is_null() {
            let _ = GdipDeletePrivateFontCollection(&mut col);
        }
    }
}

pub unsafe fn create_geist_font(size: f32, bold: bool) -> (*mut GpFontFamily, *mut GpFont) {
    let col = if bold {
        ensure_single_font_collection(&GEIST_BOLD_COL, GEIST_BOLD)
    } else {
        ensure_single_font_collection(&GEIST_REG_COL, GEIST_REGULAR)
    };
    let mut fam: *mut GpFontFamily = ptr::null_mut();
    if !col.is_null() {
        let name = wide("Geist");
        if GdipCreateFontFamilyFromName(name.as_ptr(), col, &mut fam) != 0 {
            fam = ptr::null_mut();
        }
    }
    if fam.is_null() {
        let fallback = wide("Segoe UI");
        if GdipCreateFontFamilyFromName(fallback.as_ptr(), ptr::null(), &mut fam) != 0 || fam.is_null() {
            return (ptr::null_mut(), ptr::null_mut());
        }
    }
    let style = if bold { FontStyleBold } else { FontStyleRegular };
    let mut font: *mut GpFont = ptr::null_mut();
    if GdipCreateFont(fam, size, style, UnitPixel, &mut font) != 0 || font.is_null() {
        let _ = GdipCreateFont(fam, size, FontStyleRegular, UnitPixel, &mut font);
    }
    if font.is_null() {
        GdipDeleteFontFamily(fam);
        return (ptr::null_mut(), ptr::null_mut());
    }
    (fam, font)
}

pub unsafe fn create_typographic_format() -> *mut GpStringFormat {
    let mut generic: *mut GpStringFormat = ptr::null_mut();
    let mut fmt: *mut GpStringFormat = ptr::null_mut();
    if GdipStringFormatGetGenericTypographic(&mut generic) == 0
        && !generic.is_null()
        && GdipCloneStringFormat(generic, &mut fmt) == 0
        && !fmt.is_null()
    {
        let mut flags: i32 = 0;
        let _ = GdipGetStringFormatFlags(fmt, &mut flags);
        let _ = GdipSetStringFormatFlags(
            fmt,
            flags | StringFormatFlagsMeasureTrailingSpaces | StringFormatFlagsNoWrap,
        );
        let _ = GdipSetStringFormatAlign(fmt, StringAlignmentNear);
        let _ = GdipSetStringFormatLineAlign(fmt, StringAlignmentNear);
        return fmt;
    }
    if GdipCreateStringFormat(
        StringFormatFlagsMeasureTrailingSpaces | StringFormatFlagsNoWrap,
        0,
        &mut fmt,
    ) == 0
        && !fmt.is_null()
    {
        let _ = GdipSetStringFormatAlign(fmt, StringAlignmentNear);
        let _ = GdipSetStringFormatLineAlign(fmt, StringAlignmentNear);
        return fmt;
    }
    ptr::null_mut()
}

pub unsafe fn round_rect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> *mut GpPath {
    let mut path: *mut GpPath = ptr::null_mut();
    if GdipCreatePath(0, &mut path) != 0 || path.is_null() {
        return ptr::null_mut();
    }
    let d = (r * 2.0).min(w).min(h).max(0.0);
    if d <= 0.01 {
        GdipDeletePath(path);
        return ptr::null_mut();
    }
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    path
}

pub unsafe fn fill_round(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, r: f32, color: u32) {
    if w <= 0.5 || h <= 0.5 {
        return;
    }
    let p = round_rect_path(x, y, w, h, r);
    if p.is_null() {
        return;
    }
    let mut br: *mut GpBrush = ptr::null_mut();
    if GdipCreateSolidFill(color, &mut br) == 0 && !br.is_null() {
        GdipFillPath(g, br, p);
        GdipDeleteBrush(br);
    }
    GdipDeletePath(p);
}

pub fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    ((a as f32) + ((b as f32) - (a as f32)) * t).round().clamp(0.0, 255.0) as u8
}

pub fn lerp_color(c0: u32, c1: u32, t: f32) -> u32 {
    let a = lerp_u8((c0 >> 24) as u8, (c1 >> 24) as u8, t);
    let r = lerp_u8((c0 >> 16) as u8, (c1 >> 16) as u8, t);
    let g = lerp_u8((c0 >> 8) as u8, (c1 >> 8) as u8, t);
    let b = lerp_u8(c0 as u8, c1 as u8, t);
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

#[derive(Clone, Copy)]
pub struct TextEdit {
    pub cursor_byte: Option<usize>,
    pub show_caret: bool,
}

#[derive(Clone, Copy)]
struct GeistLineFont {
    fam: *const GpFontFamily,
    style: i32,
    size: f32,
    fmt: *const GpStringFormat,
}

#[derive(Clone, Copy)]
struct TextOutline {
    fg_color: u32,
    outline_color: u32,
    outline_w: f32,
    shadow_color: u32,
}

pub unsafe fn stroke_round(g: *mut GpGraphics, rc: RectF, r: f32, color: u32, width: f32) {
    if rc.width <= 0.5 || rc.height <= 0.5 {
        return;
    }
    let p = round_rect_path(rc.x, rc.y, rc.width, rc.height, r);
    if p.is_null() {
        return;
    }
    let mut pen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(color, width, UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipDrawPath(g, pen, p);
        GdipDeletePen(pen);
    }
    GdipDeletePath(p);
}

pub(crate) unsafe fn stroke_round_dashed(g: *mut GpGraphics, rc: RectF, r: f32, color: u32, width: f32, offset: f32) {
    if rc.width <= 0.5 || rc.height <= 0.5 {
        return;
    }
    let p = round_rect_path(rc.x, rc.y, rc.width, rc.height, r);
    if p.is_null() {
        return;
    }
    let mut pen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(color, width, UnitPixel, &mut pen) == 0 && !pen.is_null() {
        GdipSetPenDashStyle(pen, DASH_STYLE_DASH);
        GdipSetPenDashOffset(pen, offset);
        GdipDrawPath(g, pen, p);
        GdipDeletePen(pen);
    }
    GdipDeletePath(p);
}

unsafe fn draw_outlined_geist_line(
    g: *mut GpGraphics,
    font: GeistLineFont,
    line: &str,
    rc: RectF,
    outline: TextOutline,
) {
    let mut path: *mut GpPath = ptr::null_mut();
    if GdipCreatePath(0, &mut path) != 0 || path.is_null() {
        return;
    }
    let wl: Vec<u16> = line.encode_utf16().collect();
    let shadow_rc = RectF::new(rc.x, rc.y + (font.size * 0.06).clamp(1.5, 3.0), rc.width, rc.height);
    if GdipAddPathString(path, wl.as_ptr(), wl.len() as i32, font.fam, font.style, font.size, &shadow_rc, font.fmt) == 0 {
        let mut spen: *mut GpPen = ptr::null_mut();
        if GdipCreatePen1(outline.shadow_color, outline.outline_w + 1.8, UnitPixel, &mut spen) == 0 && !spen.is_null() {
            GdipSetPenLineJoin(spen, LineJoinRound);
            GdipDrawPath(g, spen, path);
            GdipDeletePen(spen);
        }
        let mut sbr: *mut GpBrush = ptr::null_mut();
        if GdipCreateSolidFill(outline.shadow_color, &mut sbr) == 0 && !sbr.is_null() {
            GdipFillPath(g, sbr, path);
            GdipDeleteBrush(sbr);
        }
    }
    let _ = GdipResetPath(path);
    if GdipAddPathString(path, wl.as_ptr(), wl.len() as i32, font.fam, font.style, font.size, &rc, font.fmt) == 0 {
        let mut open: *mut GpPen = ptr::null_mut();
        if GdipCreatePen1(outline.outline_color, outline.outline_w, UnitPixel, &mut open) == 0 && !open.is_null() {
            GdipSetPenLineJoin(open, LineJoinRound);
            GdipDrawPath(g, open, path);
            GdipDeletePen(open);
        }
        let mut fbr: *mut GpBrush = ptr::null_mut();
        if GdipCreateSolidFill(outline.fg_color, &mut fbr) == 0 && !fbr.is_null() {
            GdipFillPath(g, fbr, path);
            GdipDeleteBrush(fbr);
        }
    }
    GdipDeletePath(path);
}

pub fn is_dark_ink(argb: u32) -> bool {
    let r = ((argb >> 16) & 0xFF) as f32 / 255.0;
    let g = ((argb >> 8) & 0xFF) as f32 / 255.0;
    let b = (argb & 0xFF) as f32 / 255.0;
    (0.2126 * r + 0.7152 * g + 0.0722 * b) < 0.14
}

pub fn text_pill_padding(size: f32) -> (f32, f32, f32, f32) {
    let pad_x = (size * 0.48).round().max(12.0);
    let pad_y = (size * 0.26).round().max(7.0);
    let radius = (size * 0.34).round().clamp(8.0, 18.0);
    let line_h = (size * 1.24).round().max(size + 4.0);
    (pad_x, pad_y, radius, line_h)
}

pub(crate) unsafe fn measure_line_width(
    g: *mut GpGraphics,
    line: &str,
    font: *const GpFont,
    fmt: *const GpStringFormat,
) -> f32 {
    if line.is_empty() {
        return 0.0;
    }
    let wtext: Vec<u16> = line.encode_utf16().collect();
    let layout = RectF { x: 0.0, y: 0.0, width: 10000.0, height: 1000.0 };
    let mut bbox = RectF { x: 0.0, y: 0.0, width: 0.0, height: 0.0 };
    if GdipMeasureString(
        g,
        wtext.as_ptr(),
        wtext.len() as i32,
        font,
        &layout,
        fmt,
        &mut bbox,
        ptr::null_mut(),
        ptr::null_mut(),
    ) == 0
    {
        bbox.width.max(0.0)
    } else {
        0.0
    }
}

pub fn estimate_text_pill_bounds(pos: (f32, f32), text: &str, size: f32, editing: bool) -> RECT {
    let (pad_x, pad_y, _, line_h) = text_pill_padding(size);
    let max_chars = text.split('\n').map(|l| l.chars().count()).max().unwrap_or(0);
    let lines = text.split('\n').count().max(1) as f32;
    let est_text_w = if editing && text.is_empty() {
        (size * 5.2).max(132.0)
    } else {
        (max_chars as f32) * size * 0.78 + if editing { size * 1.6 } else { 0.0 }
    };
    let min_w = if editing { (size * 4.4).max(128.0) } else { size * 0.8 };
    let w = est_text_w.max(min_w) + pad_x * 2.0;
    let h = lines * line_h + pad_y * 2.0;
    let x = pos.0.floor() as i32;
    let y = pos.1.floor() as i32;
    RECT::new(x - 16, y - 16, (pos.0 + w).ceil() as i32 + 18, (pos.1 + h).ceil() as i32 + 20)
}

unsafe fn measure_text_lines(
    g: *mut GpGraphics,
    font: *mut GpFont,
    fmt: *mut GpStringFormat,
    text: &str,
) -> (Vec<&str>, f32) {
    let lines: Vec<&str> = text.split('\n').collect();
    let max_w = lines
        .iter()
        .map(|line| measure_line_width(g, line, font, fmt))
        .fold(0.0f32, f32::max);
    (lines, max_w)
}

/// Measures the bounding box `(x, y, w, h)` of a committed text annotation,
/// matching `draw_text_pill(..., None)`.
pub unsafe fn measure_text_pill_rect(
    g: *mut GpGraphics,
    pos: (f32, f32),
    text: &str,
    size: f32,
) -> (f32, f32, f32, f32) {
    if text.is_empty() {
        return (pos.0, pos.1, 0.0, 0.0);
    }
    let (fam, font) = create_geist_font(size, true);
    if font.is_null() {
        let b = estimate_text_pill_bounds(pos, text, size, false);
        return (
            pos.0,
            pos.1,
            (b.right - b.left - 34).max(1) as f32,
            (b.bottom - b.top - 36).max(1) as f32,
        );
    }
    let fmt = create_typographic_format();
    let (pad_x, pad_y, _, line_h) = text_pill_padding(size);
    let (lines, content_w) = measure_text_lines(g, font, fmt, text);
    if !fmt.is_null() {
        GdipDeleteStringFormat(fmt);
    }
    GdipDeleteFont(font);
    GdipDeleteFontFamily(fam);
    let box_w = content_w.max(size * 0.35) + pad_x * 2.0;
    let box_h = (lines.len().max(1) as f32) * line_h + pad_y * 2.0;
    (pos.0, pos.1, box_w, box_h)
}

/// Renders background-free outlined Geist text for exported screenshots, with
/// a dual-contrast dashed guide frame and placeholder while editing.
pub unsafe fn draw_text_pill(
    g: *mut GpGraphics,
    pos: (f32, f32),
    text: &str,
    color: u32,
    size: f32,
    edit: Option<TextEdit>,
) -> (f32, f32, f32, f32) {
    let (fam, font) = create_geist_font(size, true);
    if font.is_null() {
        return (pos.0, pos.1, 0.0, 0.0);
    }
    let fmt = create_typographic_format();
    let (pad_x, pad_y, radius, line_h) = text_pill_padding(size);
    let (lines, mut content_w) = measure_text_lines(g, font, fmt, text);
    let editing = edit.is_some();

    let mut placeholder_fam: *mut GpFontFamily = ptr::null_mut();
    let mut placeholder_font: *mut GpFont = ptr::null_mut();
    if editing && text.is_empty() {
        let (pfam, pfont) = create_geist_font((size * 0.92).max(12.0), false);
        placeholder_fam = pfam;
        placeholder_font = pfont;
        if !placeholder_font.is_null() {
            let pw = measure_line_width(g, "Type text...", placeholder_font, fmt);
            content_w = content_w.max(pw + 8.0);
        } else {
            content_w = content_w.max(size * 4.8);
        }
    }

    let min_w = if editing { (size * 3.0).max(88.0) } else { size * 0.35 };
    let text_w = content_w.max(min_w);
    let box_w = text_w + pad_x * 2.0 + if editing { 8.0 } else { 0.0 };
    let box_h = (lines.len().max(1) as f32) * line_h + pad_y * 2.0;
    let bx = pos.0;
    let by = pos.1;

    let (outline_col, shadow_col, placeholder_fg, placeholder_halo) = if is_dark_ink(color) {
        (0xE6_FFFFFF, 0x38_FFFFFF, 0xD8_1E293B, 0xCC_FFFFFF)
    } else {
        (0xD8_0B0B0F, 0x44_000000, 0xE6_F8FAFC, 0xB8_000000)
    };

    if editing {
        let frame_rc = RectF::new(bx, by, box_w, box_h);
        stroke_round_dashed(g, frame_rc, radius, 0xB8_FFFFFF, 1.5, 0.0);
        stroke_round_dashed(g, frame_rc, radius, 0xCC_111115, 1.5, 3.0);
    }

    // Optical cap center for Geist-Bold (winAscent=1.088, capHeight=0.710 -> 0.733*em).
    let text_x = bx + pad_x;
    let cap_center_offset = size * 0.733;
    let outline_w = (size * 0.13).clamp(2.2, 5.2);

    if editing && text.is_empty() && !placeholder_fam.is_null() {
        let ph_size = (size * 0.92).max(12.0);
        let row_center = by + pad_y + line_h * 0.5;
        draw_outlined_geist_line(
            g,
            GeistLineFont { fam: placeholder_fam, style: FontStyleRegular, size: ph_size, fmt },
            "Type text...",
            RectF::new(text_x + 5.0, row_center - ph_size * 0.733, text_w + 24.0, line_h + 10.0),
            TextOutline {
                fg_color: placeholder_fg,
                outline_color: placeholder_halo,
                outline_w: (ph_size * 0.10).clamp(1.8, 3.5),
                shadow_color: 0x36_000000,
            },
        );
    } else if !text.is_empty() {
        let line_font = GeistLineFont { fam, style: FontStyleBold, size, fmt };
        let line_outline = TextOutline { fg_color: color, outline_color: outline_col, outline_w, shadow_color: shadow_col };
        for (idx, line) in lines.iter().enumerate() {
            if line.is_empty() {
                continue;
            }
            let row_center = by + pad_y + (idx as f32) * line_h + line_h * 0.5;
            draw_outlined_geist_line(
                g,
                line_font,
                line,
                RectF::new(text_x, row_center - cap_center_offset, text_w + 48.0, line_h + 10.0),
                line_outline,
            );
        }
    }

    if let Some(TextEdit { cursor_byte: Some(cbyte), show_caret: true }) = edit {
        let clamped = cbyte.min(text.len());
        let before = &text[..clamped];
        let row = before.bytes().filter(|&b| b == b'\n').count();
        let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
        let col_slice = &text[line_start..clamped];
        let cx = text_x + measure_line_width(g, col_slice, font, fmt);
        let ch = (size * 1.00).round().max(12.0);
        let row_center = by + pad_y + (row as f32) * line_h + line_h * 0.5;
        let cy = row_center - ch * 0.5;
        let cw = (size * 0.08).clamp(2.2, 3.2);
        let caret_x = if col_slice.is_empty() && text.is_empty() {
            text_x - 1.0
        } else {
            cx + 2.5
        };
        fill_round(g, caret_x - 1.0, cy - 1.0, cw + 2.0, ch + 2.0, (cw + 2.0) * 0.5, outline_col);
        fill_round(g, caret_x, cy, cw, ch, cw * 0.5, color);
    }

    if !placeholder_font.is_null() {
        GdipDeleteFont(placeholder_font);
    }
    if !placeholder_fam.is_null() {
        GdipDeleteFontFamily(placeholder_fam);
    }
    if !fmt.is_null() {
        GdipDeleteStringFormat(fmt);
    }
    GdipDeleteFont(font);
    GdipDeleteFontFamily(fam);

    (bx, by, box_w, box_h)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlurMode {
    Mosaic,
    Solid,
}

#[derive(Clone, Copy)]
pub struct PixelSource<'a> {
    pub pixels: &'a [u8],
    pub width: i32,
    pub height: i32,
}

pub struct RenderContext<'a> {
    pub ox: f32,
    pub oy: f32,
    pub src: Option<PixelSource<'a>>,
    pub crop: Option<(f32, f32, f32, f32)>,
    pub hide_instruction_idx: Option<usize>,
    pub hide_text_idx: Option<usize>,
    pub draw_instruction_bubbles: bool,
}

impl Default for RenderContext<'_> {
    fn default() -> Self {
        Self {
            ox: 0.0,
            oy: 0.0,
            src: None,
            crop: None,
            hide_instruction_idx: None,
            hide_text_idx: None,
            draw_instruction_bubbles: true,
        }
    }
}

#[derive(Clone)]
pub enum Annotation {
    Pen {
        points: Vec<(f32, f32)>,
        color: u32,
        width: f32,
    },
    Marker {
        points: Vec<(f32, f32)>,
        color: u32,
        width: f32,
    },
    Line {
        start: (f32, f32),
        end: (f32, f32),
        color: u32,
        width: f32,
    },
    Arrow {
        start: (f32, f32),
        end: (f32, f32),
        color: u32,
        width: f32,
    },
    Rect {
        start: (f32, f32),
        end: (f32, f32),
        color: u32,
        width: f32,
    },
    Blur {
        start: (f32, f32),
        end: (f32, f32),
        color: u32,
        mode: BlurMode,
    },
    Instruction {
        num: u32,
        pos: (f32, f32),
        tail: Option<(f32, f32)>,
        color: u32,
        comment: String,
        size: f32,
    },
    Text {
        pos: (f32, f32),
        text: String,
        color: u32,
        size: f32,
    },
}

pub const INSTRUCTION_MAX_NUM: u32 = 99;
pub const INSTRUCTION_TAIL_MIN: f32 = 18.0;

const MOSAIC_RING: i32 = 3;
const MOSAIC_NOISE: f32 = 22.0;

const BUBBLE_MARGIN: f32 = 4.0;
const BUBBLE_SEP: f32 = 4.0;

#[derive(Clone, Copy)]
struct BubbleMetrics {
    font_px: f32,
    max_w: f32,
    pad_x: f32,
    pad_y: f32,
    line_h: f32,
    gap: f32,
    radius: f32,
    stroke_w: f32,
}

fn instruction_scale(size: f32) -> f32 {
    size.clamp(24.0, 72.0) / 30.0
}

fn bubble_metrics(size: f32) -> BubbleMetrics {
    let k = instruction_scale(size);
    BubbleMetrics {
        font_px: (14.5 * k).clamp(12.0, 32.0),
        max_w: 320.0 * k.max(1.0),
        pad_x: 13.0 * k,
        pad_y: 7.0 * k,
        line_h: 20.0 * k,
        gap: 6.0 * k,
        radius: 9.0 * k,
        stroke_w: (2.2 * k).clamp(1.8, 4.5),
    }
}

#[derive(Debug, Clone)]
pub struct MosaicGrid {
    pub cols: i32,
    pub rows: i32,
    pub cell: i32,
    pub bgra: Vec<u8>,
}

pub fn mosaic_cell_size(w: f32, h: f32) -> i32 {
    (w.min(h) / 3.0).min(16.0).floor().max(8.0) as i32
}

pub fn outward_int_rect(start: (f32, f32), end: (f32, f32)) -> (i32, i32, i32, i32) {
    let x0 = start.0.min(end.0).floor() as i32;
    let y0 = start.1.min(end.1).floor() as i32;
    let x1 = start.0.max(end.0).ceil() as i32;
    let y1 = start.1.max(end.1).ceil() as i32;
    (x0, y0, x1, y1)
}

fn rect_contains_i(r: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= r.0 && x < r.2 && y >= r.1 && y < r.3
}

fn mosaic_hash(a: i32, b: i32, c: i32) -> f32 {
    let mut h = (a ^ 0x9e37_79b9u32 as i32)
        .wrapping_mul(0x85eb_ca6bu32 as i32)
        ^ (b ^ 0xc2b2_ae35u32 as i32).wrapping_mul(0x27d4_eb2fu32 as i32)
        ^ c.wrapping_mul(0x1656_67b1u32 as i32);
    h = (h ^ ((h as u32) >> 15) as i32).wrapping_mul(0x2c1b_3c6du32 as i32);
    h = (h ^ ((h as u32) >> 12) as i32).wrapping_mul(0x297a_2d39u32 as i32);
    let u = (h ^ ((h as u32) >> 15) as i32) as u32;
    (u as f32) / 4_294_967_296.0
}

fn fill_ring_gaps(samples: &mut [Option<[f32; 3]>]) {
    if samples.iter().all(|s| s.is_none()) {
        return;
    }
    let orig = samples.to_vec();
    for (i, slot) in samples.iter_mut().enumerate() {
        if slot.is_some() {
            continue;
        }
        for d in 1..orig.len() {
            let left = i.checked_sub(d).and_then(|idx| orig[idx]);
            let right = orig.get(i + d).copied().flatten();
            if let Some(near) = left.or(right) {
                *slot = Some(near);
                break;
            }
        }
    }
}

/// Builds an irreversible mosaic from a thin outer pixel ring plus deterministic noise.
/// Pixels inside `rect` or any rect in `exclude` are never read.
pub fn compute_mosaic(
    src: PixelSource<'_>,
    rect: (i32, i32, i32, i32),
    cell: i32,
    exclude: &[(i32, i32, i32, i32)],
) -> MosaicGrid {
    let cell = cell.max(1);
    let rw = (rect.2 - rect.0).max(1);
    let rh = (rect.3 - rect.1).max(1);
    let cols = (rw + cell - 1) / cell;
    let rows = (rh + cell - 1) / cell;
    let stride = (src.width as usize) * 4;

    let allowed = |x: i32, y: i32| -> bool {
        if x < 0 || y < 0 || x >= src.width || y >= src.height {
            return false;
        }
        if rect_contains_i(rect, x, y) || exclude.iter().any(|&ex| rect_contains_i(ex, x, y)) {
            return false;
        }
        true
    };

    let average = |xa: i32, xb: i32, ya: i32, yb: i32| -> Option<[f32; 3]> {
        let mut n = 0u32;
        let mut rs = 0.0f32;
        let mut gs = 0.0f32;
        let mut bs = 0.0f32;
        for y in ya..yb {
            for x in xa..xb {
                if !allowed(x, y) {
                    continue;
                }
                let off = (y as usize) * stride + (x as usize) * 4;
                if off + 2 < src.pixels.len() {
                    bs += src.pixels[off] as f32;
                    gs += src.pixels[off + 1] as f32;
                    rs += src.pixels[off + 2] as f32;
                    n += 1;
                }
            }
        }
        if n == 0 {
            None
        } else {
            let inv = 1.0 / (n as f32);
            Some([rs * inv, gs * inv, bs * inv])
        }
    };

    let mut top = Vec::with_capacity(cols as usize);
    let mut bottom = Vec::with_capacity(cols as usize);
    for i in 0..cols {
        let xa = rect.0 + i * cell;
        let xb = (xa + cell).min(rect.2);
        top.push(average(xa, xb, rect.1 - MOSAIC_RING, rect.1));
        bottom.push(average(xa, xb, rect.3, rect.3 + MOSAIC_RING));
    }
    let mut left = Vec::with_capacity(rows as usize);
    let mut right = Vec::with_capacity(rows as usize);
    for j in 0..rows {
        let ya = rect.1 + j * cell;
        let yb = (ya + cell).min(rect.3);
        left.push(average(rect.0 - MOSAIC_RING, rect.0, ya, yb));
        right.push(average(rect.2, rect.2 + MOSAIC_RING, ya, yb));
    }
    fill_ring_gaps(&mut top);
    fill_ring_gaps(&mut bottom);
    fill_ring_gaps(&mut left);
    fill_ring_gaps(&mut right);

    let seed = rect.0.wrapping_mul(73_856_093)
        ^ rect.1.wrapping_mul(19_349_663)
        ^ rw.wrapping_mul(83_492_791)
        ^ rh;
    let mut bgra = vec![0u8; (cols * rows * 4) as usize];
    for j in 0..rows {
        let v = (j as f32 + 0.5) / (rows as f32);
        for i in 0..cols {
            let u = (i as f32 + 0.5) / (cols as f32);
            let candidates = [
                (top[i as usize], v),
                (bottom[i as usize], 1.0 - v),
                (left[j as usize], u),
                (right[j as usize], 1.0 - u),
            ];
            let mut wsum = 0.0f32;
            let mut c = [0.0f32; 3];
            for (color, dist) in candidates {
                let Some(rgb) = color else { continue };
                let denom = dist + 0.05;
                let w = 1.0 / (denom * denom);
                c[0] += rgb[0] * w;
                c[1] += rgb[1] * w;
                c[2] += rgb[2] * w;
                wsum += w;
            }
            let base = if wsum > 0.0 {
                [c[0] / wsum, c[1] / wsum, c[2] / wsum]
            } else {
                [128.0, 128.0, 128.0]
            };
            let min_lo = -base[0].min(base[1]).min(base[2]);
            let max_hi = 255.0 - base[0].max(base[1]).max(base[2]);
            let span = (max_hi - min_lo).min(MOSAIC_NOISE * 2.0);
            let mut lo = (-MOSAIC_NOISE).max(min_lo);
            if lo + span > max_hi {
                lo = max_hi - span;
            }
            let d = lo + mosaic_hash(i, j, seed) * span;
            let off = ((j * cols + i) * 4) as usize;
            bgra[off] = (base[2] + d).round().clamp(0.0, 255.0) as u8;
            bgra[off + 1] = (base[1] + d).round().clamp(0.0, 255.0) as u8;
            bgra[off + 2] = (base[0] + d).round().clamp(0.0, 255.0) as u8;
            bgra[off + 3] = 255;
        }
    }
    MosaicGrid { cols, rows, cell, bgra }
}

pub fn contrast_text_color(argb: u32) -> u32 {
    let r = ((argb >> 16) & 0xFF) as f32;
    let g = ((argb >> 8) & 0xFF) as f32;
    let b = (argb & 0xFF) as f32;
    if (0.299 * r + 0.587 * g + 0.114 * b) / 255.0 > 0.6 {
        0xFF_000000
    } else {
        0xFF_FFFFFF
    }
}

pub fn instruction_badge_metrics(num: u32, size: f32) -> (f32, f32, f32) {
    let digits = num.to_string().len();
    let h = size.clamp(24.0, 72.0);
    let k = h / 30.0;
    let w = if digits <= 2 { h } else { h + (digits as f32 - 2.0) * 8.0 * k };
    let outline = (3.0 * k).clamp(2.4, 6.5);
    (w, h, outline)
}

pub fn instruction_badge_rect(pos: (f32, f32), num: u32, size: f32) -> (f32, f32, f32, f32) {
    let (w, h, _) = instruction_badge_metrics(num, size);
    (pos.0 - w * 0.5, pos.1 - h * 0.5, w, h)
}

pub fn next_instruction_num(annotations: &[Annotation]) -> u32 {
    let max = annotations
        .iter()
        .filter_map(|a| match a {
            Annotation::Instruction { num, .. } => Some(*num),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    (max + 1).min(INSTRUCTION_MAX_NUM)
}

pub struct ArrowHead {
    pub tip: PointF,
    pub left: PointF,
    pub right: PointF,
    pub shaft_end: PointF,
    pub width: f32,
}

pub fn instruction_tail_geometry(from: (f32, f32), to: (f32, f32), size: f32) -> Option<ArrowHead> {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let len = dx.hypot(dy);
    if len <= 1.0 {
        return None;
    }
    let sc = instruction_scale(size);
    let mut head_len = 16.0 * sc;
    let mut head_w = 14.5 * sc;
    if head_len > len * 0.6 {
        let k = (len * 0.6) / head_len;
        head_len *= k;
        head_w *= k;
    }
    let ux = dx / len;
    let uy = dy / len;
    let bx = to.0 - ux * head_len;
    let by = to.1 - uy * head_len;
    let half = head_w * 0.5;
    Some(ArrowHead {
        tip: PointF { x: to.0, y: to.1 },
        left: PointF { x: bx - uy * half, y: by + ux * half },
        right: PointF { x: bx + uy * half, y: by - ux * half },
        shaft_end: PointF { x: bx + ux * head_len * 0.35, y: by + uy * head_len * 0.35 },
        width: (3.6 * sc).clamp(3.0, 9.0),
    })
}

pub fn wrap_text_lines<F: FnMut(&str) -> f32>(text: &str, max_w: f32, mut measure: F) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let candidate = if line.is_empty() {
            word.to_string()
        } else {
            format!("{} {}", line, word)
        };
        if measure(&candidate) <= max_w {
            line = candidate;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        if measure(word) <= max_w {
            line = word.to_string();
            continue;
        }
        let mut chunk = String::new();
        for ch in word.chars() {
            let mut next = chunk.clone();
            next.push(ch);
            if !chunk.is_empty() && measure(&next) > max_w {
                lines.push(std::mem::take(&mut chunk));
            }
            chunk.push(ch);
        }
        line = chunk;
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BubbleSide {
    Right,
    Left,
    Below,
    Above,
}

#[derive(Clone)]
pub struct BubbleLayout {
    pub box_rect: (f32, f32, f32, f32),
    pub lines: Vec<String>,
    pub size: f32,
}

fn frect_intersects(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

fn frect_inside(r: (f32, f32, f32, f32), room: (f32, f32, f32, f32)) -> bool {
    let e = 0.01;
    r.0 >= room.0 - e
        && r.1 >= room.1 - e
        && r.0 + r.2 <= room.0 + room.2 + e
        && r.1 + r.3 <= room.1 + room.3 + e
}

fn frect_overlap_area(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> f32 {
    let w = (a.0 + a.2).min(b.0 + b.2) - a.0.max(b.0);
    let h = (a.1 + a.3).min(b.1 + b.3) - a.1.max(b.1);
    if w > 0.0 && h > 0.0 { w * h } else { 0.0 }
}

fn frect_inflate(r: (f32, f32, f32, f32), pad: f32) -> (f32, f32, f32, f32) {
    (r.0 - pad, r.1 - pad, r.2 + pad * 2.0, r.3 + pad * 2.0)
}

fn bubble_side_order(pos: (f32, f32), tail: Option<(f32, f32)>) -> [BubbleSide; 4] {
    let base = [BubbleSide::Right, BubbleSide::Left, BubbleSide::Below, BubbleSide::Above];
    let Some(t) = tail else { return base };
    let dx = t.0 - pos.0;
    let dy = t.1 - pos.1;
    let towards = if dx.abs() >= dy.abs() {
        if dx > 0.0 { BubbleSide::Right } else { BubbleSide::Left }
    } else if dy > 0.0 {
        BubbleSide::Below
    } else {
        BubbleSide::Above
    };
    let mut out = [BubbleSide::Right; 4];
    let mut k = 0;
    for s in base {
        if s != towards {
            out[k] = s;
            k += 1;
        }
    }
    out[3] = towards;
    out
}

struct BubbleSpec<'a> {
    num: u32,
    pos: (f32, f32),
    tail: Option<(f32, f32)>,
    comment: &'a str,
    size: f32,
}

fn place_bubble<F: FnMut(&str) -> f32>(
    spec: BubbleSpec<'_>,
    crop: (f32, f32, f32, f32),
    obstacles: &[(f32, f32, f32, f32)],
    mut measure: F,
) -> Option<BubbleLayout> {
    let text = spec.comment.trim();
    if text.is_empty() {
        return None;
    }
    let size = spec.size;
    let m = bubble_metrics(size);
    let room = (
        crop.0 + BUBBLE_MARGIN,
        crop.1 + BUBBLE_MARGIN,
        (crop.2 - 2.0 * BUBBLE_MARGIN).max(0.0),
        (crop.3 - 2.0 * BUBBLE_MARGIN).max(0.0),
    );
    let max_text_w = (m.max_w.min(room.2) - 2.0 * m.pad_x).max(m.font_px * 3.0);
    let max_lines = ((room.3 - 2.0 * m.pad_y) / m.line_h).floor().max(1.0) as usize;
    let mut lines = wrap_text_lines(text, max_text_w, &mut measure);
    if lines.len() > max_lines {
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            while !last.is_empty() && measure(&format!("{}…", last)) > max_text_w {
                last.pop();
            }
            last.push('…');
        }
    }
    let text_w = lines.iter().map(|l| measure(l)).fold(0.0f32, f32::max);
    let w = (text_w + 2.0 * m.pad_x).ceil();
    let h = (lines.len() as f32) * m.line_h + 2.0 * m.pad_y;

    let badge = instruction_badge_rect(spec.pos, spec.num, size);
    let cx = badge.0 + badge.2 * 0.5;
    let cy = badge.1 + badge.3 * 0.5;
    let slide_x = |x: f32| x.clamp(room.0, (room.0 + room.2 - w).max(room.0));
    let slide_y = |y: f32| y.clamp(room.1, (room.1 + room.3 - h).max(room.1));
    let at = |side: BubbleSide| -> (f32, f32, f32, f32) {
        match side {
            BubbleSide::Right => (badge.0 + badge.2 + m.gap, slide_y(cy - h * 0.5), w, h),
            BubbleSide::Left => (badge.0 - m.gap - w, slide_y(cy - h * 0.5), w, h),
            BubbleSide::Below => (slide_x(cx - w * 0.5), badge.1 + badge.3 + m.gap, w, h),
            BubbleSide::Above => (slide_x(cx - w * 0.5), badge.1 - m.gap - h, w, h),
        }
    };

    let blocked: Vec<(f32, f32, f32, f32)> = obstacles.iter().map(|&o| frect_inflate(o, BUBBLE_SEP)).collect();
    let sides = bubble_side_order(spec.pos, spec.tail);
    let mut candidates = Vec::with_capacity(sides.len() + 8);
    for side in sides {
        candidates.push(at(side));
    }
    for side in sides {
        let base = at(side);
        let across = matches!(side, BubbleSide::Above | BubbleSide::Below);
        let (lo, hi) = if across {
            (badge.0 - w, badge.0 + badge.2)
        } else {
            (badge.1 - h, badge.1 + badge.3)
        };
        let start = if across { base.0 } else { base.1 };
        let mut stops = Vec::new();
        for &o in &blocked {
            let overlaps_lane = if across {
                o.1 < base.1 + h && o.1 + o.3 > base.1
            } else {
                o.0 < base.0 + w && o.0 + o.2 > base.0
            };
            if !overlaps_lane {
                continue;
            }
            let pair = if across { [o.0 + o.2, o.0 - w] } else { [o.1 + o.3, o.1 - h] };
            for raw in pair {
                let v = if across { slide_x(raw.clamp(lo, hi)) } else { slide_y(raw.clamp(lo, hi)) };
                if (v - start).abs() > 0.5 && stops.iter().all(|&p: &f32| (p - v).abs() > 0.5) {
                    stops.push(v);
                }
            }
        }
        stops.sort_by(|a, b| (a - start).abs().total_cmp(&(b - start).abs()));
        for v in stops {
            let cand = if across { (v, base.1, w, h) } else { (base.0, v, w, h) };
            candidates.push(cand);
        }
    }

    if let Some(&free) = candidates
        .iter()
        .find(|&&b| frect_inside(b, room) && !blocked.iter().any(|&o| frect_intersects(b, o)))
    {
        return Some(BubbleLayout { box_rect: free, lines, size });
    }
    let mut best: Option<((f32, f32, f32, f32), f32)> = None;
    for &c in &candidates {
        let clamped = (slide_x(c.0), slide_y(c.1), w, h);
        if frect_intersects(clamped, badge) {
            continue;
        }
        let cost: f32 = obstacles.iter().map(|&o| frect_overlap_area(clamped, o)).sum();
        if best.is_none_or(|(_, bc)| cost < bc) {
            best = Some((clamped, cost));
        }
    }
    let chosen = best.map(|(b, _)| b).unwrap_or_else(|| at(sides[0]));
    Some(BubbleLayout { box_rect: chosen, lines, size })
}

pub unsafe fn layout_instruction_bubbles(
    g: *mut GpGraphics,
    annotations: &[Annotation],
    crop: (f32, f32, f32, f32),
) -> Vec<(usize, BubbleLayout)> {
    let mut instructions = Vec::new();
    for (idx, ann) in annotations.iter().enumerate() {
        let Annotation::Instruction { num, pos, tail, color, comment, size } = ann else { continue };
        let inside = pos.0 >= crop.0
            && pos.0 <= crop.0 + crop.2
            && pos.1 >= crop.1
            && pos.1 <= crop.1 + crop.3;
        if inside {
            instructions.push((idx, *num, *pos, *tail, *color, comment.as_str(), *size));
        }
    }
    if instructions.is_empty() {
        return Vec::new();
    }
    let fmt = create_typographic_format();
    let badges: Vec<(f32, f32, f32, f32)> = instructions
        .iter()
        .map(|&(_, num, pos, _, _, _, size)| instruction_badge_rect(pos, num, size))
        .collect();
    let mut placed_boxes: Vec<(f32, f32, f32, f32)> = Vec::new();
    let mut out = Vec::with_capacity(instructions.len());
    for (i, &(idx, num, pos, tail, _, comment, size)) in instructions.iter().enumerate() {
        let mut obstacles = Vec::with_capacity(badges.len() + placed_boxes.len());
        for (j, &b) in badges.iter().enumerate() {
            if j != i {
                obstacles.push(b);
            }
        }
        obstacles.extend_from_slice(&placed_boxes);
        let m = bubble_metrics(size);
        let (fam, font) = create_geist_font(m.font_px, true);
        let layout = place_bubble(
            BubbleSpec { num, pos, tail, comment, size },
            crop,
            &obstacles,
            |s| {
            if !g.is_null() && !font.is_null() && !fmt.is_null() {
                measure_line_width(g, s, font, fmt)
            } else {
                (s.chars().count() as f32) * (m.font_px * 0.58)
            }
        });
        if !font.is_null() {
            GdipDeleteFont(font);
        }
        if !fam.is_null() {
            GdipDeleteFontFamily(fam);
        }
        if let Some(l) = layout {
            placed_boxes.push(l.box_rect);
            out.push((idx, l));
        }
    }
    if !fmt.is_null() {
        GdipDeleteStringFormat(fmt);
    }
    out
}

unsafe fn draw_instruction_pointer(
    g: *mut GpGraphics,
    from: (f32, f32),
    to: (f32, f32),
    color: u32,
    size: f32,
) {
    let Some(ah) = instruction_tail_geometry(from, to, size) else { return };
    let sc = instruction_scale(size).sqrt().clamp(0.95, 1.45);
    let halo_extra = 3.2 * sc;
    let shadow_extra = halo_extra + 2.4 * sc;
    let tri = [ah.tip, ah.left, ah.right];
    let mut spen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(0x3C_000000, ah.width + shadow_extra, UnitPixel, &mut spen) == 0 && !spen.is_null() {
        GdipSetPenStartCap(spen, LineCapRound);
        GdipSetPenEndCap(spen, LineCapRound);
        GdipSetPenLineJoin(spen, LineJoinRound);
        GdipDrawLine(g, spen, from.0, from.1 + 1.0, ah.shaft_end.x, ah.shaft_end.y + 1.0);
        GdipDeletePen(spen);
    }
    let mut shpen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(0x3C_000000, shadow_extra, UnitPixel, &mut shpen) == 0 && !shpen.is_null() {
        GdipSetPenLineJoin(shpen, LineJoinRound);
        let tri_sh = [
            PointF { x: ah.tip.x, y: ah.tip.y + 1.0 },
            PointF { x: ah.left.x, y: ah.left.y + 1.0 },
            PointF { x: ah.right.x, y: ah.right.y + 1.0 },
        ];
        GdipDrawPolygon(g, shpen, tri_sh.as_ptr(), 3);
        GdipDeletePen(shpen);
    }
    let mut wpen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(0xFF_FFFFFF, ah.width + halo_extra, UnitPixel, &mut wpen) == 0 && !wpen.is_null() {
        GdipSetPenStartCap(wpen, LineCapRound);
        GdipSetPenEndCap(wpen, LineCapRound);
        GdipSetPenLineJoin(wpen, LineJoinRound);
        GdipDrawLine(g, wpen, from.0, from.1, ah.shaft_end.x, ah.shaft_end.y);
        GdipDeletePen(wpen);
    }
    let mut hpen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(0xFF_FFFFFF, halo_extra, UnitPixel, &mut hpen) == 0 && !hpen.is_null() {
        GdipSetPenLineJoin(hpen, LineJoinRound);
        GdipDrawPolygon(g, hpen, tri.as_ptr(), 3);
        GdipDeletePen(hpen);
    }
    let mut cpen: *mut GpPen = ptr::null_mut();
    if GdipCreatePen1(color, ah.width, UnitPixel, &mut cpen) == 0 && !cpen.is_null() {
        GdipSetPenStartCap(cpen, LineCapRound);
        GdipSetPenEndCap(cpen, LineCapRound);
        GdipSetPenLineJoin(cpen, LineJoinRound);
        GdipDrawLine(g, cpen, from.0, from.1, ah.shaft_end.x, ah.shaft_end.y);
        GdipDeletePen(cpen);
    }
    let mut fbr: *mut GpBrush = ptr::null_mut();
    if GdipCreateSolidFill(color, &mut fbr) == 0 && !fbr.is_null() {
        GdipFillPolygon(g, fbr, tri.as_ptr(), 3, 0);
        GdipDeleteBrush(fbr);
    }
}

pub unsafe fn draw_instruction_badge(
    g: *mut GpGraphics,
    pos: (f32, f32),
    num: u32,
    color: u32,
    size: f32,
    font: *mut GpFont,
    fmt: *mut GpStringFormat,
) {
    let (w, h, outline) = instruction_badge_metrics(num, size);
    let r = h * 0.5;
    let x = pos.0 - w * 0.5;
    let y = pos.1 - h * 0.5;
    let ox = x - outline;
    let oy = y - outline;
    let ow = w + outline * 2.0;
    let oh = h + outline * 2.0;
    let or = r + outline;
    fill_round(g, ox - 2.0, oy + 4.5, ow + 4.0, oh + 1.0, or + 2.0, 0x16_000000);
    fill_round(g, ox - 1.0, oy + 2.5, ow + 2.0, oh + 0.5, or + 1.0, 0x24_000000);
    fill_round(g, ox, oy + 1.0, ow, oh, or, 0x30_000000);
    fill_round(g, ox, oy, ow, oh, or, 0xFF_FFFFFF);
    fill_round(g, x, y, w, h, r, color);
    if !font.is_null() && !fmt.is_null() {
        let label = num.to_string();
        let wl: Vec<u16> = label.encode_utf16().collect();
        let rc = RectF::new(x, y + 0.5, w, h);
        let mut tbr: *mut GpBrush = ptr::null_mut();
        if GdipCreateSolidFill(contrast_text_color(color), &mut tbr) == 0 && !tbr.is_null() {
            GdipDrawString(g, wl.as_ptr(), wl.len() as i32, font, &rc, fmt, tbr);
            GdipDeleteBrush(tbr);
        }
    }
}

unsafe fn draw_instruction_bubble(
    g: *mut GpGraphics,
    layout: &BubbleLayout,
    color: u32,
    ox: f32,
    oy: f32,
    font: *mut GpFont,
    fmt: *mut GpStringFormat,
) {
    let m = bubble_metrics(layout.size);
    let (bx, by, bw, bh) = layout.box_rect;
    let x = bx + ox;
    let y = by + oy;
    fill_round(g, x - 2.0, y + 5.0, bw + 4.0, bh + 1.0, m.radius + 2.0, 0x18_000000);
    fill_round(g, x - 1.0, y + 3.0, bw + 2.0, bh + 0.5, m.radius + 1.0, 0x26_000000);
    fill_round(g, x, y + 1.0, bw, bh, m.radius, 0x30_000000);
    fill_round(g, x, y, bw, bh, m.radius, 0xFF_FFFFFF);
    let lw = m.stroke_w;
    stroke_round(
        g,
        RectF::new(x + lw * 0.5, y + lw * 0.5, (bw - lw).max(1.0), (bh - lw).max(1.0)),
        (m.radius - lw * 0.5).max(0.0),
        color,
        lw,
    );
    if !font.is_null() && !fmt.is_null() {
        let mut tbr: *mut GpBrush = ptr::null_mut();
        if GdipCreateSolidFill(0xFF_101216, &mut tbr) == 0 && !tbr.is_null() {
            for (i, line) in layout.lines.iter().enumerate() {
                let wl: Vec<u16> = line.encode_utf16().collect();
                let ry = y + m.pad_y + (i as f32) * m.line_h;
                let rc = RectF::new(x + m.pad_x, ry, bw - m.pad_x, m.line_h);
                GdipDrawString(g, wl.as_ptr(), wl.len() as i32, font, &rc, fmt, tbr);
            }
            GdipDeleteBrush(tbr);
        }
    }
}

unsafe fn draw_blur_annotation(
    g: *mut GpGraphics,
    rect: (i32, i32, i32, i32),
    color: u32,
    mode: BlurMode,
    ctx: &RenderContext<'_>,
    exclude: &[(i32, i32, i32, i32)],
) {
    let w = rect.2 - rect.0;
    let h = rect.3 - rect.1;
    if w <= 0 || h <= 0 {
        return;
    }
    let dx = rect.0 + ctx.ox.round() as i32;
    let dy = rect.1 + ctx.oy.round() as i32;
    if mode == BlurMode::Solid {
        let mut br: *mut GpBrush = ptr::null_mut();
        if GdipCreateSolidFill(color | 0xFF00_0000, &mut br) == 0 && !br.is_null() {
            GdipFillRectangle(g, br, dx as f32, dy as f32, w as f32, h as f32);
            GdipDeleteBrush(br);
        }
        return;
    }
    let mut state = 0u32;
    let _ = GdipSaveGraphics(g, &mut state);
    let _ = GdipSetClipRectI(g, dx, dy, w, h, CombineModeIntersect);
    if let Some(src) = ctx.src.filter(|s| !s.pixels.is_empty() && s.width > 0 && s.height > 0) {
        let cell = mosaic_cell_size(w as f32, h as f32);
        let mut grid = compute_mosaic(src, rect, cell, exclude);
        let mut bmp: *mut GpBitmap = ptr::null_mut();
        if GdipCreateBitmapFromScan0(
            grid.cols,
            grid.rows,
            grid.cols * 4,
            PixelFormat32bppARGB,
            grid.bgra.as_mut_ptr(),
            &mut bmp,
        ) == 0
            && !bmp.is_null()
        {
            let _ = GdipSetInterpolationMode(g, InterpolationModeNearestNeighbor);
            let _ = GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
            let _ = GdipDrawImageRectRectI(
                g,
                bmp,
                dx,
                dy,
                grid.cols * grid.cell,
                grid.rows * grid.cell,
                0,
                0,
                grid.cols,
                grid.rows,
                UnitPixel,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
            );
            GdipDisposeImage(bmp);
        }
    } else {
        let mut br: *mut GpBrush = ptr::null_mut();
        if GdipCreateSolidFill(0xFF_808080, &mut br) == 0 && !br.is_null() {
            GdipFillRectangle(g, br, dx as f32, dy as f32, w as f32, h as f32);
            GdipDeleteBrush(br);
        }
    }
    let _ = GdipRestoreGraphics(g, state);
}

pub struct DesktopCapture {
    pub vx: i32,
    pub vy: i32,
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u8>, // top-down BGRA (height * width * 4)
    pub hbmp_full: HBITMAP,
    pub hbmp_dim: HBITMAP,
}

impl Drop for DesktopCapture {
    fn drop(&mut self) {
        unsafe {
            if self.hbmp_full != 0 {
                DeleteObject(self.hbmp_full);
            }
            if self.hbmp_dim != 0 {
                DeleteObject(self.hbmp_dim);
            }
        }
    }
}

impl DesktopCapture {
    pub(crate) fn empty(width: i32, height: i32) -> Self {
        Self {
            vx: 0,
            vy: 0,
            width,
            height,
            pixels: Vec::new(),
            hbmp_full: 0,
            hbmp_dim: 0,
        }
    }

    pub fn capture_virtual_screen(capture_cursor: bool) -> Result<Self, String> {
        unsafe {
            let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
            let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            let width = GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let height = GetSystemMetrics(SM_CYVIRTUALSCREEN);
            if width <= 0 || height <= 0 {
                return Err("Invalid virtual screen dimensions".into());
            }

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
            bmi.bmiHeader.biWidth = width;
            bmi.bmiHeader.biHeight = -height; // top-down
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            bmi.bmiHeader.biCompression = BI_RGB;

            let mut full_bits: *mut c_void = ptr::null_mut();
            let hbmp_full = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut full_bits, 0, 0);
            if hbmp_full == 0 || full_bits.is_null() {
                DeleteDC(mem_dc);
                ReleaseDC(0, screen_dc);
                return Err("CreateDIBSection(full) failed".into());
            }

            let old = SelectObject(mem_dc, hbmp_full);
            let ok = BitBlt(mem_dc, 0, 0, width, height, screen_dc, vx, vy, SRCCOPY | CAPTUREBLT);
            if ok != 0 && capture_cursor {
                let mut ci = CURSORINFO {
                    cbSize: std::mem::size_of::<CURSORINFO>() as u32,
                    flags: 0,
                    hCursor: 0,
                    ptScreenPos: POINT::default(),
                };
                if GetCursorInfo(&mut ci) != 0 && ci.flags == CURSOR_SHOWING && ci.hCursor != 0 {
                    let mut ii = ICONINFO {
                        fIcon: 0,
                        xHotspot: 0,
                        yHotspot: 0,
                        hbmMask: 0,
                        hbmColor: 0,
                    };
                    if GetIconInfo(ci.hCursor, &mut ii) != 0 {
                        let cx = ci.ptScreenPos.x - vx - ii.xHotspot as i32;
                        let cy = ci.ptScreenPos.y - vy - ii.yHotspot as i32;
                        DrawIconEx(mem_dc, cx, cy, ci.hCursor, 0, 0, 0, 0, DI_NORMAL);
                        if ii.hbmColor != 0 {
                            DeleteObject(ii.hbmColor);
                        }
                        if ii.hbmMask != 0 {
                            DeleteObject(ii.hbmMask);
                        }
                    }
                }
            }
            SelectObject(mem_dc, old);

            if ok == 0 {
                DeleteObject(hbmp_full);
                DeleteDC(mem_dc);
                ReleaseDC(0, screen_dc);
                return Err("BitBlt failed".into());
            }

            let byte_len = (width as usize) * (height as usize) * 4;
            let src_slice = std::slice::from_raw_parts(full_bits as *const u8, byte_len);
            let mut pixels = vec![0u8; byte_len];
            pixels.copy_from_slice(src_slice);

            for chunk in pixels.as_chunks_mut::<4>().0 {
                chunk[3] = 255;
            }
            let dst_full = std::slice::from_raw_parts_mut(full_bits as *mut u8, byte_len);
            dst_full.copy_from_slice(&pixels);

            // Pre-compute dimmed backdrop for flicker-free overlay rendering across multi-monitor setups
            let mut dim_bits: *mut c_void = ptr::null_mut();
            let hbmp_dim = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut dim_bits, 0, 0);
            if hbmp_dim != 0 && !dim_bits.is_null() {
                let dst_dim = std::slice::from_raw_parts_mut(dim_bits as *mut u8, byte_len);
                for (d, s) in dst_dim.as_chunks_mut::<4>().0.iter_mut().zip(pixels.as_chunks::<4>().0.iter()) {
                    // Scale RGB to ~0.48 using integer math for speed on large virtual desktops
                    d[0] = (s[0] as u16 * 122 / 256) as u8;
                    d[1] = (s[1] as u16 * 122 / 256) as u8;
                    d[2] = (s[2] as u16 * 122 / 256) as u8;
                    d[3] = 255;
                }
            }

            DeleteDC(mem_dc);
            ReleaseDC(0, screen_dc);

            Ok(Self {
                vx,
                vy,
                width,
                height,
                pixels,
                hbmp_full,
                hbmp_dim,
            })
        }
    }

    pub fn compose_region(&self, sel: RECT, annotations: &[Annotation]) -> Result<(Vec<u8>, i32, i32), String> {
        let r = sel.normalized();
        let x0 = r.left.clamp(0, self.width);
        let y0 = r.top.clamp(0, self.height);
        let x1 = r.right.clamp(0, self.width);
        let y1 = r.bottom.clamp(0, self.height);
        let w = x1 - x0;
        let h = y1 - y0;
        if w <= 0 || h <= 0 {
            return Err("Empty selection".into());
        }

        let src_stride = (self.width as usize) * 4;
        let dst_stride = (w as usize) * 4;
        let mut out = vec![0u8; dst_stride * (h as usize)];
        for row in 0..(h as usize) {
            let s_off = ((y0 as usize) + row) * src_stride + (x0 as usize) * 4;
            let d_off = row * dst_stride;
            out[d_off..d_off + dst_stride].copy_from_slice(&self.pixels[s_off..s_off + dst_stride]);
        }

        if !annotations.is_empty() {
            unsafe {
                let mut bmp: *mut GpBitmap = ptr::null_mut();
                let st = GdipCreateBitmapFromScan0(
                    w,
                    h,
                    dst_stride as i32,
                    PixelFormat32bppARGB,
                    out.as_mut_ptr(),
                    &mut bmp,
                );
                if st == 0 && !bmp.is_null() {
                    let mut g: *mut GpGraphics = ptr::null_mut();
                    if GdipGetImageGraphicsContext(bmp, &mut g) == 0 && !g.is_null() {
                        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
                        GdipSetTextRenderingHint(g, TextRenderingHintAntiAlias);
                        let src = if self.pixels.is_empty() {
                            None
                        } else {
                            Some(PixelSource {
                                pixels: &self.pixels,
                                width: self.width,
                                height: self.height,
                            })
                        };
                        render_annotations_with_context(
                            g,
                            annotations,
                            &RenderContext {
                                ox: -(x0 as f32),
                                oy: -(y0 as f32),
                                src,
                                crop: Some((x0 as f32, y0 as f32, w as f32, h as f32)),
                                hide_instruction_idx: None,
                                hide_text_idx: None,
                                draw_instruction_bubbles: true,
                            },
                        );
                        GdipDeleteGraphics(g);
                    }
                    GdipDisposeImage(bmp);
                }
            }
        }

        for chunk in out.as_chunks_mut::<4>().0 {
            chunk[3] = 255;
        }
        Ok((out, w, h))
    }
}

pub unsafe fn render_annotations(g: *mut GpGraphics, annotations: &[Annotation], ox: f32, oy: f32) {
    render_annotations_with_context(
        g,
        annotations,
        &RenderContext { ox, oy, ..Default::default() },
    );
}

pub unsafe fn render_annotations_with_context(
    g: *mut GpGraphics,
    annotations: &[Annotation],
    ctx: &RenderContext<'_>,
) {
    let ox = ctx.ox;
    let oy = ctx.oy;
    let blur_rects: Vec<(usize, (i32, i32, i32, i32))> = annotations
        .iter()
        .enumerate()
        .filter_map(|(i, a)| match a {
            Annotation::Blur { start, end, .. } => Some((i, outward_int_rect(*start, *end))),
            _ => None,
        })
        .collect();
    let has_instructions = annotations.iter().any(|a| matches!(a, Annotation::Instruction { .. }));
    let badge_fmt = if has_instructions {
        let fmt = create_typographic_format();
        if !fmt.is_null() {
            let _ = GdipSetStringFormatAlign(fmt, StringAlignmentCenter);
            let _ = GdipSetStringFormatLineAlign(fmt, StringAlignmentCenter);
        }
        fmt
    } else {
        ptr::null_mut()
    };

    for (idx, ann) in annotations.iter().enumerate() {
        match ann {
            Annotation::Pen { points, color, width } => {
                if points.len() < 2 {
                    continue;
                }
                let mut pen: *mut GpPen = ptr::null_mut();
                if GdipCreatePen1(*color, *width, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                    GdipSetPenStartCap(pen, LineCapRound);
                    GdipSetPenEndCap(pen, LineCapRound);
                    GdipSetPenLineJoin(pen, LineJoinRound);
                    let pts: Vec<PointF> = points
                        .iter()
                        .map(|(x, y)| PointF { x: x + ox, y: y + oy })
                        .collect();
                    GdipDrawLines(g, pen, pts.as_ptr(), pts.len() as i32);
                    GdipDeletePen(pen);
                }
            }
            Annotation::Marker { points, color, width } => {
                if points.len() < 2 {
                    continue;
                }
                let semi = (*color & 0x00FF_FFFF) | (0x78u32 << 24);
                let mut pen: *mut GpPen = ptr::null_mut();
                if GdipCreatePen1(semi, *width, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                    GdipSetPenStartCap(pen, LineCapRound);
                    GdipSetPenEndCap(pen, LineCapRound);
                    GdipSetPenLineJoin(pen, LineJoinRound);
                    let pts: Vec<PointF> = points
                        .iter()
                        .map(|(x, y)| PointF { x: x + ox, y: y + oy })
                        .collect();
                    GdipDrawLines(g, pen, pts.as_ptr(), pts.len() as i32);
                    GdipDeletePen(pen);
                }
            }
            Annotation::Line { start, end, color, width } => {
                let mut pen: *mut GpPen = ptr::null_mut();
                if GdipCreatePen1(*color, *width, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                    GdipSetPenStartCap(pen, LineCapRound);
                    GdipSetPenEndCap(pen, LineCapRound);
                    GdipDrawLine(g, pen, start.0 + ox, start.1 + oy, end.0 + ox, end.1 + oy);
                    GdipDeletePen(pen);
                }
            }
            Annotation::Arrow { start, end, color, width } => {
                let mut pen: *mut GpPen = ptr::null_mut();
                if GdipCreatePen1(*color, *width, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                    GdipSetPenStartCap(pen, LineCapRound);
                    let mut cap: *mut GpAdjustableArrowCap = ptr::null_mut();
                    // AdjustableArrowCap units are multiples of pen width
                    let cap_len = (4.2 - *width * 0.05).clamp(3.0, 4.4);
                    let cap_w = cap_len * 0.80;
                    if GdipCreateAdjustableArrowCap(cap_len, cap_w, 1, &mut cap) == 0 && !cap.is_null() {
                        GdipSetPenCustomEndCap(pen, cap);
                        GdipDeleteCustomLineCap(cap);
                    }
                    GdipDrawLine(g, pen, start.0 + ox, start.1 + oy, end.0 + ox, end.1 + oy);
                    GdipDeletePen(pen);
                }
            }
            Annotation::Rect { start, end, color, width } => {
                let x = start.0.min(end.0) + ox;
                let y = start.1.min(end.1) + oy;
                let w = (end.0 - start.0).abs();
                let h = (end.1 - start.1).abs();
                if w > 0.5 && h > 0.5 {
                    let mut pen: *mut GpPen = ptr::null_mut();
                    if GdipCreatePen1(*color, *width, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                        GdipSetPenLineJoin(pen, LineJoinRound);
                        GdipDrawRectangle(g, pen, x, y, w, h);
                        GdipDeletePen(pen);
                    }
                }
            }
            Annotation::Blur { start, end, color, mode } => {
                let rect = outward_int_rect(*start, *end);
                let exclude: Vec<(i32, i32, i32, i32)> = blur_rects
                    .iter()
                    .filter(|(bi, _)| *bi != idx)
                    .map(|&(_, r)| r)
                    .collect();
                draw_blur_annotation(g, rect, *color, *mode, ctx, &exclude);
            }
            Annotation::Instruction { num, pos, tail, color, size, .. } => {
                let p = (pos.0 + ox, pos.1 + oy);
                if let Some(t) = tail {
                    draw_instruction_pointer(g, p, (t.0 + ox, t.1 + oy), *color, *size);
                }
                let (bfam, bfont) = create_geist_font(size.clamp(24.0, 72.0) * 0.525, true);
                draw_instruction_badge(g, p, *num, *color, *size, bfont, badge_fmt);
                if !bfont.is_null() { GdipDeleteFont(bfont); }
                if !bfam.is_null() { GdipDeleteFontFamily(bfam); }
            }
            Annotation::Text { pos, text, color, size } => {
                if ctx.hide_text_idx == Some(idx) || text.is_empty() {
                    continue;
                }
                draw_text_pill(g, (pos.0 + ox, pos.1 + oy), text, *color, *size, None);
            }
        }
    }

    if !badge_fmt.is_null() { GdipDeleteStringFormat(badge_fmt); }

    if ctx.draw_instruction_bubbles && has_instructions {
        if let Some(crop) = ctx.crop {
            let bubbles = layout_instruction_bubbles(g, annotations, crop);
            if !bubbles.is_empty() {
                let bfmt = create_typographic_format();
                if !bfmt.is_null() {
                    let _ = GdipSetStringFormatLineAlign(bfmt, StringAlignmentCenter);
                }
                for (idx, layout) in bubbles {
                    if ctx.hide_instruction_idx == Some(idx) {
                        continue;
                    }
                    if let Some(Annotation::Instruction { color, .. }) = annotations.get(idx) {
                        let m = bubble_metrics(layout.size);
                        let (bfam, bfont) = create_geist_font(m.font_px, true);
                        draw_instruction_bubble(g, &layout, *color, ox, oy, bfont, bfmt);
                        if !bfont.is_null() { GdipDeleteFont(bfont); }
                        if !bfam.is_null() { GdipDeleteFontFamily(bfam); }
                    }
                }
                if !bfmt.is_null() { GdipDeleteStringFormat(bfmt); }
            }
        }
    }
}

pub fn save_bgra_to_file_with_quality(
    bgra: &[u8],
    width: i32,
    height: i32,
    path: &str,
    jpeg_quality: u8,
) -> Result<(), String> {
    let ext = path.rsplit('.').next().unwrap_or("png").to_ascii_lowercase();
    let is_jpeg = ext == "jpg" || ext == "jpeg";
    let clsid = match ext.as_str() {
        "jpg" | "jpeg" => &CLSID_JPEG,
        "bmp" => &CLSID_BMP,
        _ => &CLSID_PNG,
    };
    unsafe {
        let mut bmp: *mut GpBitmap = ptr::null_mut();
        let stride = width * 4;
        let st = GdipCreateBitmapFromScan0(
            width,
            height,
            stride,
            PixelFormat32bppARGB,
            bgra.as_ptr() as *mut u8,
            &mut bmp,
        );
        if st != 0 || bmp.is_null() {
            return Err(format!("GdipCreateBitmapFromScan0 failed: {}", st));
        }
        let wpath = wide(path);
        let mut q_val: u32 = jpeg_quality.clamp(1, 100) as u32;
        let ep = EncoderParameters {
            Count: 1,
            Parameter: [EncoderParameter {
                Guid: ENCODER_QUALITY,
                NumberOfValues: 1,
                Type: EncoderParameterValueTypeLong,
                Value: (&mut q_val as *mut u32) as *mut c_void,
            }],
        };
        let params_ptr = if is_jpeg {
            (&ep as *const EncoderParameters) as *const c_void
        } else {
            ptr::null()
        };
        let save_st = GdipSaveImageToFile(bmp, wpath.as_ptr(), clsid, params_ptr);
        GdipDisposeImage(bmp);
        if save_st != 0 {
            return Err(format!("GdipSaveImageToFile failed: {}", save_st));
        }
        Ok(())
    }
}

pub fn encode_bgra_to_png_hglobal(bgra: &[u8], width: i32, height: i32) -> Result<HGLOBAL, String> {
    unsafe {
        let mut bmp: *mut GpBitmap = ptr::null_mut();
        let stride = width * 4;
        let st = GdipCreateBitmapFromScan0(
            width,
            height,
            stride,
            PixelFormat32bppARGB,
            bgra.as_ptr() as *mut u8,
            &mut bmp,
        );
        if st != 0 || bmp.is_null() {
            return Err(format!("GdipCreateBitmapFromScan0 failed: {}", st));
        }

        let mut stream: *mut c_void = ptr::null_mut();
        let hr = CreateStreamOnHGlobal(0, 0, &mut stream); // fDeleteOnRelease = FALSE so we own HGLOBAL
        if hr != 0 || stream.is_null() {
            GdipDisposeImage(bmp);
            return Err(format!("CreateStreamOnHGlobal failed: 0x{:08X}", hr));
        }

        let save_st = GdipSaveImageToStream(bmp, stream, &CLSID_PNG, ptr::null());
        GdipDisposeImage(bmp);
        if save_st != 0 {
            let mut hg: HGLOBAL = 0;
            let _ = GetHGlobalFromStream(stream, &mut hg);
            com_release(stream);
            if hg != 0 {
                GlobalFree(hg);
            }
            return Err(format!("GdipSaveImageToStream failed: {}", save_st));
        }

        let mut hglobal: HGLOBAL = 0;
        let hr2 = GetHGlobalFromStream(stream, &mut hglobal);
        com_release(stream);
        if hr2 != 0 || hglobal == 0 {
            return Err("GetHGlobalFromStream failed".into());
        }
        Ok(hglobal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mosaic_ignores_interior_and_excluded_pixels() {
        let w = 40i32;
        let h = 40i32;
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let off = ((y * w + x) * 4) as usize;
                // Bright red sentinel inside [10,20) x [10,20), pure blue outside
                let inside = (10..20).contains(&x) && (10..20).contains(&y);
                let ex = (20..30).contains(&x) && (10..20).contains(&y);
                if inside {
                    pixels[off] = 0;
                    pixels[off + 1] = 0;
                    pixels[off + 2] = 255;
                } else if ex {
                    pixels[off] = 0;
                    pixels[off + 1] = 255;
                    pixels[off + 2] = 0;
                } else {
                    pixels[off] = 200;
                    pixels[off + 1] = 100;
                    pixels[off + 2] = 40;
                }
                pixels[off + 3] = 255;
            }
        }
        let src = PixelSource { pixels: &pixels, width: w, height: h };
        let grid = compute_mosaic(src, (10, 10, 20, 20), 5, &[(20, 10, 30, 20)]);
        assert_eq!((grid.cols, grid.rows), (2, 2));
        for px in grid.bgra.as_chunks::<4>().0 {
            assert!(px[0] > 150, "blue channel should reflect outer ring, got {}", px[0]);
            assert!(px[2] < 90, "red interior must never leak, got {}", px[2]);
            assert!(px[1] < 150, "green excluded box must never leak, got {}", px[1]);
            assert_eq!(px[3], 255);
        }
    }

    #[test]
    fn instruction_helpers_number_contrast_and_wrap() {
        assert_eq!(contrast_text_color(0xFFFF_3B30), 0xFF_FFFFFF);
        assert_eq!(contrast_text_color(0xFFFF_CC00), 0xFF_000000);
        assert_eq!(contrast_text_color(0xFFFF_FFFF), 0xFF_000000);
        assert_eq!(contrast_text_color(0xFF1C_1C1E), 0xFF_FFFFFF);

        let anns = vec![
            Annotation::Instruction {
                num: 2,
                pos: (10.0, 10.0),
                tail: None,
                color: 0xFFFF_3B30,
                comment: String::new(),
                size: 40.0,
            },
            Annotation::Instruction {
                num: 5,
                pos: (20.0, 20.0),
                tail: None,
                color: 0xFFFF_3B30,
                comment: String::new(),
                size: 40.0,
            },
        ];
        assert_eq!(next_instruction_num(&[]), 1);
        assert_eq!(next_instruction_num(&anns), 6);

        let lines = wrap_text_lines("hello world superlongword", 80.0, |s| s.len() as f32 * 8.0);
        assert_eq!(lines, vec!["hello", "world", "superlongw", "ord"]);
    }

    #[test]
    fn bubble_avoids_pointer_side_and_other_badge() {
        let left_layout = place_bubble(
            BubbleSpec {
                num: 1,
                pos: (200.0, 100.0),
                tail: Some((320.0, 100.0)),
                comment: "Check this",
                size: 40.0,
            },
            (0.0, 0.0, 400.0, 300.0),
            &[],
            |s| s.len() as f32 * 7.0,
        )
        .expect("non-empty comment produces bubble");
        assert!(
            left_layout.box_rect.0 + left_layout.box_rect.2 < 200.0 - 20.0,
            "pointer points right so bubble prefers left side when it fits"
        );

        let below_layout = place_bubble(
            BubbleSpec {
                num: 1,
                pos: (100.0, 100.0),
                tail: Some((220.0, 100.0)),
                comment: "Check this",
                size: 40.0,
            },
            (0.0, 0.0, 400.0, 300.0),
            &[],
            |s| s.len() as f32 * 7.0,
        )
        .expect("non-empty comment produces bubble");
        assert!(
            below_layout.box_rect.1 >= 120.0 && below_layout.box_rect.0 >= 4.0,
            "falls back below inside crop instead of overflowing left or covering pointer"
        );

        let small = instruction_badge_metrics(1, 28.0);
        let default = instruction_badge_metrics(1, 40.0);
        let large = instruction_badge_metrics(1, 56.0);
        assert!(small.1 < default.1 && default.1 < large.1);
        assert!(small.2 < default.2 && default.2 < large.2);
    }
}
