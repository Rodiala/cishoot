use std::fs;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static NEXT_SESSION_SEQ: AtomicU64 = AtomicU64::new(0);

use crate::capture::{
    create_geist_font, create_typographic_format, fill_round, measure_line_width,
    save_bgra_to_file_with_quality, stroke_round,
};
use crate::config::{next_screenshot_name, SaveFormat, SheetLayout};
use crate::win32::*;

pub const MAX_SNAPSHOTS: usize = 26;
pub const MAX_SESSION_AGE: Duration = Duration::from_secs(24 * 60 * 60);
const THUMB_MAX_W: i32 = 176;
const THUMB_MAX_H: i32 = 104;

// Memory-safety-only sheet caps so Shot set sheets keep full 1:1 HD pixels
const MAX_SHEET_SIDE: i32 = 65_000;
const MAX_SHEET_BYTES: i64 = 512 * 1024 * 1024;
const MAX_COLS: usize = 6;
const SEARCH_STEPS: usize = 12;
const COLUMN_TIE: f32 = 1.02;

// Obsidian Dark contact-sheet tokens matching DESIGN.md
const SHEET_BG: u32 = 0xFF_0B0B0F;
const SHEET_CARD_BG: u32 = 0xFF_1E1E26;
const SHEET_WELL_BG: u32 = 0xFF_14141A;
const SHEET_BORDER: u32 = 0xFF_383847;
const SHEET_DIVIDER: u32 = 0xFF_2B2B38;
const SHEET_ACCENT: u32 = 0xFF_3B82F6;
const SHEET_INK_PRIMARY: u32 = 0xFF_F5F5F7;
const SHEET_INK_MUTED: u32 = 0xFF_9494A3;
const SHEET_SHEEN: u32 = 0x12_FFFFFF;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SetCopyMode {
    Album,
    OnePicture,
}

#[derive(Clone)]
pub struct Snapshot {
    pub letter: char,
    pub path: PathBuf,
    pub width: i32,
    pub height: i32,
    pub scale: f32,
    pub comment_count: usize,
    pub thumb_bgra: Vec<u8>,
    pub thumb_w: i32,
    pub thumb_h: i32,
}

pub struct Session {
    pub dir: PathBuf,
    pub snapshots: Vec<Snapshot>,
    letters_used: usize,
    pub copy_mode: SetCopyMode,
    pub sheet_layout: SheetLayout,
}

#[derive(Clone, Debug)]
pub struct SheetCell {
    pub letter: char,
    pub heading: String,
    pub dims: String,
    pub card_x: i32,
    pub card_y: i32,
    pub card_w: i32,
    pub card_h: i32,
    pub head_h: i32,
    pub img_x: i32,
    pub img_y: i32,
    pub img_w: i32,
    pub img_h: i32,
}

#[derive(Clone, Debug)]
pub struct SheetPlan {
    pub width: i32,
    pub height: i32,
    pub head_px: f32,
    pub badge_px: f32,
    pub meta_px: f32,
    pub radius: f32,
    pub pad: i32,
    pub cells: Vec<SheetCell>,
}

pub fn sessions_root() -> PathBuf {
    std::env::temp_dir().join("cishot_sets")
}

pub fn cleanup_stale_sessions() {
    let root = sessions_root();
    let Ok(entries) = fs::read_dir(&root) else { return };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !name.starts_with('s') {
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .map(|age| age > MAX_SESSION_AGE)
            .unwrap_or(false);
        if stale {
            remove_session_dir(&path);
        }
    }
}

pub(crate) fn remove_session_dir(dir: &Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                let _ = fs::remove_file(p);
            }
        }
    }
    let _ = fs::remove_dir(dir);
}

fn make_thumbnail(bgra: &[u8], width: i32, height: i32) -> (Vec<u8>, i32, i32) {
    if width <= 0 || height <= 0 || bgra.is_empty() {
        return (Vec::new(), 0, 0);
    }
    // Crop from top for very tall long screenshots so the Shot set card stays readable.
    let src_h = if height > width.saturating_mul(2) {
        ((width as f32) * 1.4).round().clamp(1.0, height as f32) as i32
    } else {
        height
    };
    let k = (THUMB_MAX_W as f32 / width as f32)
        .min(THUMB_MAX_H as f32 / src_h as f32)
        .min(1.0);
    let tw = ((width as f32 * k).round() as i32).max(1);
    let th = ((src_h as f32 * k).round() as i32).max(1);
    let mut out = vec![0u8; (tw * th * 4) as usize];
    unsafe {
        let mut src_bmp: *mut GpBitmap = ptr::null_mut();
        let mut dst_bmp: *mut GpBitmap = ptr::null_mut();
        if GdipCreateBitmapFromScan0(
            width,
            height,
            width * 4,
            PixelFormat32bppARGB,
            bgra.as_ptr() as *mut u8,
            &mut src_bmp,
        ) == 0
            && !src_bmp.is_null()
        {
            if GdipCreateBitmapFromScan0(
                tw,
                th,
                tw * 4,
                PixelFormat32bppARGB,
                out.as_mut_ptr(),
                &mut dst_bmp,
            ) == 0
                && !dst_bmp.is_null()
            {
                let mut g: *mut GpGraphics = ptr::null_mut();
                if GdipGetImageGraphicsContext(dst_bmp, &mut g) == 0 && !g.is_null() {
                    let _ = GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
                    let _ = GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
                    let _ = GdipDrawImageRectRectI(
                        g,
                        src_bmp,
                        0,
                        0,
                        tw,
                        th,
                        0,
                        0,
                        width,
                        src_h,
                        UnitPixel,
                        ptr::null(),
                        ptr::null(),
                        ptr::null_mut(),
                    );
                    GdipDeleteGraphics(g);
                }
                GdipDisposeImage(dst_bmp);
            }
            GdipDisposeImage(src_bmp);
        }
    }
    for px in out.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    (out, tw, th)
}

pub fn load_png_bgra(path: &Path) -> Result<(Vec<u8>, i32, i32), String> {
    unsafe {
        let wsrc = wide(&path.to_string_lossy());
        let mut bmp: *mut GpBitmap = ptr::null_mut();
        let st = GdipCreateBitmapFromFile(wsrc.as_ptr(), &mut bmp);
        if st != 0 || bmp.is_null() {
            return Err(format!("GdipCreateBitmapFromFile failed: {}", st));
        }
        let mut w: u32 = 0;
        let mut h: u32 = 0;
        let mut ok = GdipGetImageWidth(bmp, &mut w) == 0 && GdipGetImageHeight(bmp, &mut h) == 0;
        if !ok || w == 0 || h == 0 {
            GdipDisposeImage(bmp);
            return Err("Invalid image dimensions".into());
        }
        let rect = RectI { X: 0, Y: 0, Width: w as i32, Height: h as i32 };
        let mut data = BitmapData::default();
        let lock_st = GdipBitmapLockBits(bmp, &rect, IMAGE_LOCK_MODE_READ, PixelFormat32bppARGB, &mut data);
        if lock_st != 0 || data.Scan0.is_null() {
            GdipDisposeImage(bmp);
            return Err(format!("GdipBitmapLockBits failed: {}", lock_st));
        }
        let row_bytes = (w as usize) * 4;
        let mut out = vec![0u8; row_bytes * (h as usize)];
        let stride = data.Stride as isize;
        let base = data.Scan0 as *const u8;
        for y in 0..(h as usize) {
            let src_off = if stride >= 0 {
                (y as isize) * stride
            } else {
                (h as isize - 1 - y as isize) * stride.abs()
            };
            let src_row = base.offset(src_off);
            let dst_row = out.as_mut_ptr().add(y * row_bytes);
            ptr::copy_nonoverlapping(src_row, dst_row, row_bytes);
        }
        let _ = GdipBitmapUnlockBits(bmp, &mut data);
        GdipDisposeImage(bmp);
        ok = !out.is_empty();
        if !ok {
            return Err("Empty image data".into());
        }
        for px in out.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Ok((out, w as i32, h as i32))
    }
}

fn next_session_dir(root: &Path) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let seq = NEXT_SESSION_SEQ.fetch_add(1, Ordering::Relaxed);
    root.join(format!("s{}_{}_{}", stamp, std::process::id(), seq))
}

impl Session {
    pub fn new_in(root: &Path) -> Self {
        Self {
            dir: next_session_dir(root),
            snapshots: Vec::new(),
            letters_used: 0,
            copy_mode: SetCopyMode::OnePicture,
            sheet_layout: SheetLayout::Auto,
        }
    }

    pub fn new_temp() -> Self {
        Self::new_in(&sessions_root())
    }

    pub fn is_empty(&self) -> bool {
        self.snapshots.is_empty()
    }

    pub fn next_letter(&self) -> Option<char> {
        (self.letters_used < MAX_SNAPSHOTS).then(|| (b'A' + self.letters_used as u8) as char)
    }

    pub fn add(
        &mut self,
        bgra: &[u8],
        width: i32,
        height: i32,
        scale: f32,
        comment_count: usize,
    ) -> Result<char, String> {
        let letter = self
            .next_letter()
            .ok_or_else(|| format!("Set is full ({} screenshots max)", MAX_SNAPSHOTS))?;
        fs::create_dir_all(&self.dir)
            .map_err(|e| format!("Could not create set folder: {}", e))?;
        let path = self.dir.join(format!("{}.png", letter));
        let path_str = path.to_string_lossy().to_string();
        save_bgra_to_file_with_quality(bgra, width, height, &path_str, 100)?;
        let (thumb_bgra, thumb_w, thumb_h) = make_thumbnail(bgra, width, height);
        self.letters_used += 1;
        self.snapshots.push(Snapshot {
            letter,
            path,
            width,
            height,
            scale: if scale.is_finite() && scale > 0.0 { scale } else { 1.0 },
            comment_count,
            thumb_bgra,
            thumb_w,
            thumb_h,
        });
        Ok(letter)
    }

    pub fn remove(&mut self, letter: char) -> bool {
        let Some(pos) = self.snapshots.iter().position(|s| s.letter == letter) else {
            return false;
        };
        let removed = self.snapshots.remove(pos);
        let _ = fs::remove_file(removed.path);
        if self.snapshots.is_empty() {
            self.letters_used = 0;
            remove_session_dir(&self.dir);
        }
        true
    }

    pub fn clear(&mut self) {
        self.snapshots.clear();
        self.letters_used = 0;
        remove_session_dir(&self.dir);
    }

    /// Resets the session while keeping the previous directory intact so CF_HDROP paths
    /// already placed on the clipboard remain readable until replaced or swept as stale.
    pub fn detach_for_clipboard(&mut self) -> Option<PathBuf> {
        let had_files = !self.snapshots.is_empty();
        let old_dir = self.dir.clone();
        self.snapshots.clear();
        self.letters_used = 0;
        let root = old_dir.parent().unwrap_or_else(|| Path::new(".")).to_path_buf();
        self.dir = next_session_dir(&root);
        if had_files && old_dir.exists() { Some(old_dir) } else { None }
    }

    pub fn save_all(&self, dir: &str, format: SaveFormat) -> Result<Vec<PathBuf>, String> {
        if self.snapshots.is_empty() {
            return Err("No screenshots in set".into());
        }
        if !dir.is_empty() {
            fs::create_dir_all(dir)
                .map_err(|e| format!("Could not create save folder: {}", e))?;
        }
        // Single snapshot bypasses sheet composition so long captures keep full 1:1 resolution.
        if self.copy_mode == SetCopyMode::OnePicture && self.snapshots.len() > 1 {
            let (bgra, w, h) = compose_sheet_bgra(&self.snapshots, "Screenshot", self.sheet_layout)?;
            let filename = next_screenshot_name(dir, format.ext());
            let dest = PathBuf::from(dir).join(filename);
            save_bgra_to_file_with_quality(&bgra, w, h, &dest.to_string_lossy(), 100)?;
            return Ok(vec![dest]);
        }
        let mut saved = Vec::with_capacity(self.snapshots.len());
        for snap in &self.snapshots {
            let filename = next_screenshot_name(dir, format.ext());
            let dest = PathBuf::from(dir).join(filename);
            if format == SaveFormat::Png {
                fs::copy(&snap.path, &dest)
                    .map_err(|e| format!("Could not save {}: {}", dest.display(), e))?;
            } else {
                save_png_as_format(&snap.path, &dest, format)?;
            }
            saved.push(dest);
        }
        Ok(saved)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if !self.snapshots.is_empty() || self.dir.exists() {
            remove_session_dir(&self.dir);
        }
    }
}

fn save_png_as_format(src_png: &Path, dest: &Path, format: SaveFormat) -> Result<(), String> {
    let clsid = match format {
        SaveFormat::Jpeg => &CLSID_JPEG,
        SaveFormat::Bmp => &CLSID_BMP,
        SaveFormat::Png => &CLSID_PNG,
    };
    let is_jpeg = format == SaveFormat::Jpeg;
    unsafe {
        let wsrc = wide(&src_png.to_string_lossy());
        let mut bmp: *mut GpBitmap = ptr::null_mut();
        let st = GdipCreateBitmapFromFile(wsrc.as_ptr(), &mut bmp);
        if st != 0 || bmp.is_null() {
            return Err(format!("GdipCreateBitmapFromFile failed: {}", st));
        }
        let wdst = wide(&dest.to_string_lossy());
        let mut q_val: u32 = 100;
        let ep = EncoderParameters {
            Count: 1,
            Parameter: [EncoderParameter {
                Guid: ENCODER_QUALITY,
                NumberOfValues: 1,
                Type: EncoderParameterValueTypeLong,
                Value: (&mut q_val as *mut u32) as *mut std::ffi::c_void,
            }],
        };
        let params = if is_jpeg {
            (&ep as *const EncoderParameters) as *const std::ffi::c_void
        } else {
            ptr::null()
        };
        let save_st = GdipSaveImageToFile(bmp, wdst.as_ptr(), clsid, params);
        GdipDisposeImage(bmp);
        if save_st != 0 {
            return Err(format!("GdipSaveImageToFile failed: {}", save_st));
        }
        Ok(())
    }
}

fn sane_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 { scale } else { 1.0 }
}

fn fits_sheet_cap(w: i32, h: i32) -> bool {
    w > 0
        && h > 0
        && w <= MAX_SHEET_SIDE
        && h <= MAX_SHEET_SIDE
        && (w as i64) * (h as i64) * 4 <= MAX_SHEET_BYTES
}

pub fn plan_sheet_with_measure<F: FnMut(&str, f32) -> f32>(
    items: &[(char, i32, i32, f32)],
    title: &str,
    layout_mode: SheetLayout,
    mut measure: F,
) -> Result<SheetPlan, String> {
    if items.is_empty() {
        return Err("No screenshots to compose".into());
    }
    let s_max = items
        .iter()
        .map(|it| sane_scale(it.3))
        .fold(0.0f32, f32::max);
    let base: Vec<(char, f32, f32, String, String)> = items
        .iter()
        .map(|&(letter, w, h, scale)| {
            let k = s_max / sane_scale(scale);
            (
                letter,
                (w.max(1) as f32) * k,
                (h.max(1) as f32) * k,
                title.to_string(),
                format!("{}×{}", w.max(1), h.max(1)),
            )
        })
        .collect();

    let mut layout = |cols: usize, f: f32| -> SheetPlan {
        let body = (16.0 * s_max * f).round().clamp(14.0, 24.0);
        let head_px = (0.85 * body).round().max(12.0);
        let badge_px = (0.76 * body).round().max(11.0);
        let meta_px = (0.75 * body).round().max(11.0);
        let head_h = (2.15 * body).round() as i32;
        let inner_pad = (0.65 * body).round().max(8.0) as i32;
        let pad = (1.15 * body).round().max(12.0) as i32;
        let badge_s = (1.30 * body).round().max(18.0) as i32;
        let radius = (0.625 * body).round().clamp(6.0, 14.0);

        let cell_sizes: Vec<(i32, i32, i32, i32)> = base
            .iter()
            .map(|(_, bw, bh, heading, _)| {
                let iw = (*bw * f).round().max(1.0) as i32;
                let ih = (*bh * f).round().max(1.0) as i32;
                let min_hdr_w = badge_s + inner_pad + measure(heading, head_px).ceil() as i32 + inner_pad * 2;
                let cw = (iw + inner_pad * 2).max(min_hdr_w);
                let ch = head_h + inner_pad + ih + inner_pad;
                (cw, ch, iw, ih)
            })
            .collect();

        let rows = base.len().div_ceil(cols);
        let mut col_w = vec![0i32; cols];
        let mut row_h = vec![0i32; rows];
        for (i, &(cw, ch, _, _)) in cell_sizes.iter().enumerate() {
            let c = i % cols;
            let r = i / cols;
            col_w[c] = col_w[c].max(cw);
            row_h[r] = row_h[r].max(ch);
        }

        let mut col_x = vec![pad; cols];
        for c in 1..cols {
            col_x[c] = col_x[c - 1] + col_w[c - 1] + pad;
        }
        let mut row_y = vec![pad; rows];
        for r in 1..rows {
            row_y[r] = row_y[r - 1] + row_h[r - 1] + pad;
        }

        let width = pad + col_w.iter().sum::<i32>() + (cols as i32) * pad;
        let height = pad + row_h.iter().sum::<i32>() + (rows as i32) * pad;
        let cells = base
            .iter()
            .enumerate()
            .map(|(i, (letter, _, _, heading, dims))| {
                let c = i % cols;
                let r = i / cols;
                let card_x = col_x[c];
                let card_y = row_y[r];
                let card_w = col_w[c];
                let card_h = row_h[r];
                let (_, _, iw, ih) = cell_sizes[i];
                let body_w = (card_w - inner_pad * 2).max(iw);
                let body_h = (card_h - head_h - inner_pad * 2).max(ih);
                // Center screenshot inside the uniform card body so mixed sizes never look ragged.
                let img_x = card_x + inner_pad + (body_w - iw) / 2;
                let img_y = card_y + head_h + inner_pad + (body_h - ih) / 2;
                SheetCell {
                    letter: *letter,
                    heading: heading.clone(),
                    dims: dims.clone(),
                    card_x,
                    card_y,
                    card_w,
                    card_h,
                    head_h,
                    img_x,
                    img_y,
                    img_w: iw,
                    img_h: ih,
                }
            })
            .collect();
        SheetPlan { width, height, head_px, badge_px, meta_px, radius, pad, cells }
    };

    let candidates: Vec<usize> = match layout_mode {
        SheetLayout::Vertical => vec![1],
        SheetLayout::Horizontal => vec![base.len()],
        SheetLayout::Auto => (1..=base.len().min(MAX_COLS)).collect(),
    };

    fn best_for<L: FnMut(usize, f32) -> SheetPlan>(
        layout: &mut L,
        candidates: &[usize],
        fits: fn(i32, i32) -> bool,
    ) -> (usize, f32) {
        let mut best_cols = candidates[0];
        let mut best_f = 0.0f32;
        let mut best_span = i32::MAX;
        for &cols in candidates {
            let p1 = layout(cols, 1.0);
            let (f, span) = if fits(p1.width, p1.height) {
                (1.0, p1.width.max(p1.height))
            } else {
                let (mut lo, mut hi) = (0.0f32, 1.0f32);
                for _ in 0..SEARCH_STEPS {
                    let mid = (lo + hi) * 0.5;
                    let pm = layout(cols, mid);
                    if fits(pm.width, pm.height) {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let pl = layout(cols, lo);
                (lo, pl.width.max(pl.height))
            };
            let clearly_sharper = f > best_f * COLUMN_TIE;
            let tie_more_balanced = best_f > 0.0 && f >= best_f / COLUMN_TIE && span < best_span;
            if f > 0.0 && (clearly_sharper || tie_more_balanced) {
                best_f = f;
                best_cols = cols;
                best_span = span;
            }
        }
        (best_cols, best_f)
    }

    let (best_cols, best_f) = best_for(&mut layout, &candidates, fits_sheet_cap);
    if best_f <= 0.0 {
        return Err("Screenshots are too large to join into one image".into());
    }
    Ok(layout(best_cols, best_f))
}

pub fn compose_sheet_bgra(
    snapshots: &[Snapshot],
    title: &str,
    layout_mode: SheetLayout,
) -> Result<(Vec<u8>, i32, i32), String> {
    let items: Vec<(char, i32, i32, f32)> = snapshots
        .iter()
        .map(|s| (s.letter, s.width, s.height, s.scale))
        .collect();

    let plan = unsafe {
        let mut scratch_bgra = [0u8; 4];
        let mut sbmp: *mut GpBitmap = ptr::null_mut();
        let mut sg: *mut GpGraphics = ptr::null_mut();
        if GdipCreateBitmapFromScan0(1, 1, 4, PixelFormat32bppARGB, scratch_bgra.as_mut_ptr(), &mut sbmp) == 0
            && !sbmp.is_null()
        {
            let _ = GdipGetImageGraphicsContext(sbmp, &mut sg);
        }
        let fmt = create_typographic_format();
        let res = plan_sheet_with_measure(&items, title, layout_mode, |text, px| {
            let (fam, font) = create_geist_font(px, true);
            let w = if !sg.is_null() && !font.is_null() && !fmt.is_null() {
                measure_line_width(sg, text, font, fmt)
            } else {
                (text.chars().count() as f32) * px * 0.58
            };
            if !font.is_null() { GdipDeleteFont(font); }
            if !fam.is_null() { GdipDeleteFontFamily(fam); }
            w
        });
        if !fmt.is_null() { GdipDeleteStringFormat(fmt); }
        if !sg.is_null() { GdipDeleteGraphics(sg); }
        if !sbmp.is_null() { GdipDisposeImage(sbmp); }
        res?
    };

    let mut out = vec![0xFFu8; (plan.width * plan.height * 4) as usize];
    unsafe {
        let mut canvas: *mut GpBitmap = ptr::null_mut();
        if GdipCreateBitmapFromScan0(
            plan.width,
            plan.height,
            plan.width * 4,
            PixelFormat32bppARGB,
            out.as_mut_ptr(),
            &mut canvas,
        ) != 0
            || canvas.is_null()
        {
            return Err("Could not allocate sheet canvas".into());
        }
        let mut g: *mut GpGraphics = ptr::null_mut();
        if GdipGetImageGraphicsContext(canvas, &mut g) == 0 && !g.is_null() {
            GdipSetSmoothingMode(g, SmoothingModeHighQuality);
            GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
            GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
            GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);

            let mut bg_br: *mut GpBrush = ptr::null_mut();
            if GdipCreateSolidFill(SHEET_BG, &mut bg_br) == 0 && !bg_br.is_null() {
                GdipFillRectangle(g, bg_br, 0.0, 0.0, plan.width as f32, plan.height as f32);
                GdipDeleteBrush(bg_br);
            }

            let (fam_bold, font_head) = create_geist_font(plan.head_px, true);
            let mut font_badge: *mut GpFont = ptr::null_mut();
            if !fam_bold.is_null() {
                let _ = GdipCreateFont(fam_bold, plan.badge_px, FontStyleBold, UnitPixel, &mut font_badge);
            }
            let (fam_reg, font_meta) = create_geist_font(plan.meta_px, false);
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
            let mut br_primary: *mut GpBrush = ptr::null_mut();
            let mut br_muted: *mut GpBrush = ptr::null_mut();
            let mut br_well: *mut GpBrush = ptr::null_mut();
            let _ = GdipCreateSolidFill(SHEET_INK_PRIMARY, &mut br_primary);
            let _ = GdipCreateSolidFill(SHEET_INK_MUTED, &mut br_muted);
            let _ = GdipCreateSolidFill(SHEET_WELL_BG, &mut br_well);

            let mut div_pen: *mut GpPen = ptr::null_mut();
            let _ = GdipCreatePen1(SHEET_DIVIDER, 1.0, UnitPixel, &mut div_pen);
            let mut sheen_pen: *mut GpPen = ptr::null_mut();
            let _ = GdipCreatePen1(SHEET_SHEEN, 1.0, UnitPixel, &mut sheen_pen);

            for (snap, cell) in snapshots.iter().zip(plan.cells.iter()) {
                let cx = cell.card_x as f32;
                let cy = cell.card_y as f32;
                let cw = cell.card_w as f32;
                let ch = cell.card_h as f32;
                let hh = cell.head_h as f32;
                let pad_x = ((plan.pad as f32) * 0.6).round().max(10.0);

                // Single obsidian card container: header (#1E1E26) + flat body well (#14141A).
                fill_round(g, cx, cy, cw, ch, plan.radius, SHEET_CARD_BG);
                let body_h = (ch - hh).max(0.0);
                let well_r = plan.radius.min(body_h * 0.5).max(1.0);
                if body_h > 0.0 {
                    fill_round(g, cx, cy + hh, cw, body_h, well_r, SHEET_WELL_BG);
                    if !br_well.is_null() {
                        GdipFillRectangle(g, br_well, cx, cy + hh, cw, well_r.min(body_h));
                    }
                }
                if !div_pen.is_null() {
                    GdipDrawLine(g, div_pen, cx + 1.0, cy + hh, cx + cw - 1.0, cy + hh);
                }
                if !sheen_pen.is_null() {
                    GdipDrawLine(g, sheen_pen, cx + plan.radius, cy + 1.0, cx + cw - plan.radius, cy + 1.0);
                }

                // Compact header: accent letter pill + title + real pixel dimensions.
                let badge_s = (hh * 0.58).round().max(18.0);
                let bx = cx + pad_x;
                let by = cy + (hh - badge_s) * 0.5;
                fill_round(g, bx, by, badge_s, badge_s, (badge_s * 0.28).max(4.0), SHEET_ACCENT);
                if !font_badge.is_null() && !fmt_center.is_null() && !br_primary.is_null() {
                    let letter_w: Vec<u16> = cell.letter.to_string().encode_utf16().collect();
                    let brc = RectF::new(bx, by + 0.5, badge_s, badge_s);
                    GdipDrawString(g, letter_w.as_ptr(), letter_w.len() as i32, font_badge, &brc, fmt_center, br_primary);
                }
                let title_x = bx + badge_s + (pad_x * 0.7).round().max(6.0);
                let title_w = if !font_head.is_null() && !fmt_near.is_null() {
                    measure_line_width(g, &cell.heading, font_head, fmt_near)
                } else {
                    0.0
                };
                if !font_head.is_null() && !fmt_near.is_null() && !br_primary.is_null() {
                    let wl: Vec<u16> = cell.heading.encode_utf16().collect();
                    let rc = RectF::new(title_x, cy, (cx + cw - pad_x - title_x).max(0.0), hh);
                    GdipDrawString(g, wl.as_ptr(), wl.len() as i32, font_head, &rc, fmt_near, br_primary);
                }
                if !font_meta.is_null() && !fmt_near.is_null() && !br_muted.is_null() {
                    let dims_w = measure_line_width(g, &cell.dims, font_meta, fmt_near);
                    if title_x + title_w + pad_x + dims_w + pad_x <= cx + cw {
                        let dw: Vec<u16> = cell.dims.encode_utf16().collect();
                        let drc = RectF::new(cx + cw - pad_x - dims_w - 2.0, cy, dims_w + 4.0, hh);
                        GdipDrawString(g, dw.as_ptr(), dw.len() as i32, font_meta, &drc, fmt_near, br_muted);
                    }
                }

                // Centered screenshot inside the uniform card body.
                let wsrc = wide(&snap.path.to_string_lossy());
                let mut src_bmp: *mut GpBitmap = ptr::null_mut();
                if GdipCreateBitmapFromFile(wsrc.as_ptr(), &mut src_bmp) == 0 && !src_bmp.is_null() {
                    let interp = if cell.img_w == snap.width && cell.img_h == snap.height {
                        InterpolationModeNearestNeighbor
                    } else {
                        InterpolationModeHighQualityBicubic
                    };
                    let _ = GdipSetInterpolationMode(g, interp);
                    let _ = GdipDrawImageRectRectI(
                        g,
                        src_bmp,
                        cell.img_x,
                        cell.img_y,
                        cell.img_w,
                        cell.img_h,
                        0,
                        0,
                        snap.width,
                        snap.height,
                        UnitPixel,
                        ptr::null(),
                        ptr::null(),
                        ptr::null_mut(),
                    );
                    GdipDisposeImage(src_bmp);
                }
                if !div_pen.is_null() {
                    GdipDrawRectangle(
                        g,
                        div_pen,
                        cell.img_x as f32 - 0.5,
                        cell.img_y as f32 - 0.5,
                        cell.img_w as f32 + 1.0,
                        cell.img_h as f32 + 1.0,
                    );
                }

                stroke_round(g, RectF::new(cx + 0.5, cy + 0.5, cw - 1.0, ch - 1.0), plan.radius, SHEET_BORDER, 1.0);
            }

            if !sheen_pen.is_null() { GdipDeletePen(sheen_pen); }
            if !div_pen.is_null() { GdipDeletePen(div_pen); }
            if !br_well.is_null() { GdipDeleteBrush(br_well); }
            if !br_muted.is_null() { GdipDeleteBrush(br_muted); }
            if !br_primary.is_null() { GdipDeleteBrush(br_primary); }
            if !fmt_center.is_null() { GdipDeleteStringFormat(fmt_center); }
            if !fmt_near.is_null() { GdipDeleteStringFormat(fmt_near); }
            if !font_meta.is_null() { GdipDeleteFont(font_meta); }
            if !fam_reg.is_null() { GdipDeleteFontFamily(fam_reg); }
            if !font_badge.is_null() { GdipDeleteFont(font_badge); }
            if !font_head.is_null() { GdipDeleteFont(font_head); }
            if !fam_bold.is_null() { GdipDeleteFontFamily(fam_bold); }
            GdipDeleteGraphics(g);
        }
        GdipDisposeImage(canvas);
    }

    for px in out.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
    Ok((out, plan.width, plan.height))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ensure_gdiplus() {
        static GDI_INIT: std::sync::Once = std::sync::Once::new();
        GDI_INIT.call_once(|| unsafe {
            let input = GdiplusStartupInput {
                GdiplusVersion: 1,
                DebugEventCallback: ptr::null(),
                SuppressBackgroundThread: 0,
                SuppressExternalCodecs: 0,
            };
            let mut token = 0usize;
            assert_eq!(GdiplusStartup(&mut token, &input, ptr::null_mut()), 0);
        });
    }

    #[test]
    fn session_letters_monotonic_and_cleanup() {
        ensure_gdiplus();
        let root = std::env::temp_dir().join(format!("cishot_test_sess_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut sess = Session::new_in(&root);
        let img = vec![0xFFu8; 4 * 4 * 4];
        assert_eq!(sess.add(&img, 4, 4, 1.0, 1).unwrap(), 'A');
        assert_eq!(sess.add(&img, 4, 4, 1.0, 0).unwrap(), 'B');
        assert_eq!(sess.add(&img, 4, 4, 1.0, 2).unwrap(), 'C');
        assert_eq!(sess.snapshots.iter().map(|s| s.comment_count).sum::<usize>(), 3);
        let b_path = sess.snapshots[1].path.clone();
        assert!(b_path.exists());
        assert!(sess.remove('B'));
        assert!(!b_path.exists());
        assert_eq!(sess.next_letter(), Some('D'));
        assert_eq!(sess.snapshots.iter().map(|s| s.letter).collect::<Vec<_>>(), vec!['A', 'C']);

        let dir = sess.dir.clone();
        sess.clear();
        assert!(sess.is_empty());
        assert_eq!(sess.next_letter(), Some('A'));
        assert!(!dir.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn plan_sheet_normalizes_mixed_dpi_and_caps_size() {
        let items = vec![
            ('A', 400, 300, 1.0),
            ('B', 800, 600, 2.0),
        ];
        let plan = plan_sheet_with_measure(&items, "Screenshot", SheetLayout::Auto, |s, px| s.len() as f32 * px * 0.55)
            .expect("plan succeeds");
        assert_eq!(plan.cells.len(), 2);
        assert_eq!((plan.cells[0].img_w, plan.cells[0].img_h), (800, 600));
        assert_eq!((plan.cells[1].img_w, plan.cells[1].img_h), (800, 600));
        assert!(fits_sheet_cap(plan.width, plan.height));
        assert!(plan_sheet_with_measure(&[], "Screenshot", SheetLayout::Auto, |_, _| 0.0).is_err());

        let huge = vec![
            ('A', 3840, 2160, 1.0),
            ('B', 3840, 2160, 1.0),
            ('C', 3840, 2160, 1.0),
            ('D', 3840, 2160, 1.0),
        ];
        let hp = plan_sheet_with_measure(&huge, "Screenshot", SheetLayout::Auto, |s, px| s.len() as f32 * px * 0.55)
            .expect("huge plan fits sheet cap");
        assert!(fits_sheet_cap(hp.width, hp.height));
        assert!(hp.cells.iter().all(|c| c.img_w == 3840 && c.img_h == 2160));
    }

    #[test]
    fn plan_sheet_vertical_and_horizontal_align_uniform_cards() {
        let mixed = vec![
            ('A', 620, 200, 1.0),
            ('B', 360, 320, 1.0),
            ('C', 480, 160, 1.0),
        ];
        let vert = plan_sheet_with_measure(&mixed, "Screenshot", SheetLayout::Vertical, |s, px| s.len() as f32 * px * 0.55)
            .expect("vertical plan");
        assert!(vert.cells.iter().all(|c| c.card_x == vert.cells[0].card_x));
        assert!(vert.cells.iter().all(|c| c.card_w == vert.cells[0].card_w));
        assert!(vert.cells[1].img_x > vert.cells[0].img_x, "narrow image centered in uniform card");

        let horiz = plan_sheet_with_measure(&mixed, "Screenshot", SheetLayout::Horizontal, |s, px| s.len() as f32 * px * 0.55)
            .expect("horizontal plan");
        assert!(horiz.cells.iter().all(|c| c.card_y == horiz.cells[0].card_y));
        assert!(horiz.cells.iter().all(|c| c.card_h == horiz.cells[0].card_h));
        assert!(horiz.cells[0].img_y > horiz.cells[1].img_y, "short image centered in uniform card");

        let four_wide = vec![
            ('A', 560, 210, 1.0),
            ('B', 460, 250, 1.0),
            ('C', 360, 180, 1.0),
            ('D', 480, 210, 1.0),
        ];
        let auto = plan_sheet_with_measure(&four_wide, "Screenshot", SheetLayout::Auto, |s, px| s.len() as f32 * px * 0.55)
            .expect("auto plan");
        assert_eq!(auto.cells[0].card_y, auto.cells[1].card_y, "auto arranges 4 wide shots into 2 columns");
        assert!(auto.cells[2].card_y > auto.cells[0].card_y);
    }

    #[test]
    fn detach_for_clipboard_preserves_copied_files_and_rotates_dir() {
        ensure_gdiplus();
        let root = std::env::temp_dir().join(format!("cishot_detach_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut sess = Session::new_in(&root);
        let img = vec![0xFFu8; 4 * 4 * 4];
        sess.add(&img, 4, 4, 1.0, 0).unwrap();
        let copied_path = sess.snapshots[0].path.clone();
        assert!(copied_path.exists());

        let old_dir = sess.detach_for_clipboard().expect("returns old dir");
        assert!(copied_path.exists(), "copied CF_HDROP file must survive auto-close");
        assert!(sess.is_empty());
        assert_ne!(sess.dir, old_dir);
        assert_eq!(sess.next_letter(), Some('A'));

        remove_session_dir(&old_dir);
        assert!(!copied_path.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn plan_sheet_horizontal_fits_max_snapshots() {
        let items: Vec<(char, i32, i32, f32)> = (0..MAX_SNAPSHOTS)
            .map(|i| ((b'A' + i as u8) as char, 1920, 1080, 1.0))
            .collect();
        let plan = plan_sheet_with_measure(&items, "Screenshot", SheetLayout::Horizontal, |s, px| {
            s.len() as f32 * px * 0.55
        })
        .expect("26 shots horizontal fits sheet cap");
        assert_eq!(plan.cells.len(), MAX_SNAPSHOTS);
        assert!(fits_sheet_cap(plan.width, plan.height));
        assert!(plan.cells.iter().all(|c| c.img_w == 1920 && c.img_h == 1080));
    }

    #[test]
    fn plan_sheet_preserves_tall_long_screenshot_with_normal_shot() {
        let items = vec![
            ('A', 1920, 12000, 1.0),
            ('B', 1920, 1080, 1.0),
        ];
        for mode in [SheetLayout::Horizontal, SheetLayout::Auto] {
            let plan = plan_sheet_with_measure(&items, "Screenshot", mode, |s, px| {
                s.len() as f32 * px * 0.55
            })
            .expect("tall long screenshot plan fits sheet cap");
            assert!(fits_sheet_cap(plan.width, plan.height));
            assert_eq!((plan.cells[0].img_w, plan.cells[0].img_h), (1920, 12000));
            assert_eq!((plan.cells[1].img_w, plan.cells[1].img_h), (1920, 1080));
        }
    }

    #[test]
    fn save_all_and_load_png_preserve_tall_single_shot_1_to_1() {
        ensure_gdiplus();
        let root = std::env::temp_dir().join(format!("cishot_tall_test_{}", std::process::id()));
        let out_dir = root.join("out");
        let _ = fs::remove_dir_all(&root);
        let mut sess = Session::new_in(&root);
        sess.copy_mode = SetCopyMode::OnePicture;
        let (w, h) = (120i32, 5200i32); // exceeds old 4096px side cap
        let mut img = vec![0xFFu8; (w * h * 4) as usize];
        for y in 0..h {
            let idx = ((y * w + 10) * 4) as usize;
            img[idx] = (y & 0xFF) as u8;
            img[idx + 1] = ((y >> 4) & 0xFF) as u8;
            img[idx + 2] = 0xAA;
        }
        sess.add(&img, w, h, 1.0, 0).unwrap();
        let saved = sess.save_all(&out_dir.to_string_lossy(), SaveFormat::Png).unwrap();
        assert_eq!(saved.len(), 1);
        let (loaded, lw, lh) = load_png_bgra(&saved[0]).unwrap();
        assert_eq!((lw, lh), (w, h));
        let last_row = (((h - 1) * w + 10) * 4) as usize;
        assert_eq!(loaded[last_row], ((h - 1) & 0xFF) as u8);
        assert_eq!(loaded[last_row + 2], 0xAA);
        let _ = fs::remove_dir_all(&root);
    }
}
