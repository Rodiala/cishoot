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

unsafe fn measure_line_width(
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
    Text {
        pos: (f32, f32),
        text: String,
        color: u32,
        size: f32,
    },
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
                        render_annotations(g, annotations, -(x0 as f32), -(y0 as f32));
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
    for ann in annotations {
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
            Annotation::Text { pos, text, color, size } => {
                if text.is_empty() {
                    continue;
                }
                draw_text_pill(g, (pos.0 + ox, pos.1 + oy), text, *color, *size, None);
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
