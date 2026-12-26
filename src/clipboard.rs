use std::ptr;

use crate::capture::encode_bgra_to_png_hglobal;
use crate::win32::*;

/// Windows Win+V Clipboard History per-item limit documented by Microsoft.
pub const WIN_HISTORY_MAX_BYTES: usize = 4 * 1024 * 1024;
const CF_NAME_HISTORY: &str = "CanIncludeInClipboardHistory";

pub struct CopyReport {
    pub attempts: u32,
    pub wrote_dib: bool,
    pub wrote_png: bool,
    pub history_opt_in: bool,
    pub png_bytes: usize,
    pub dib_bytes: usize,
    pub seq_before: u32,
    pub seq_after: u32,
}

impl CopyReport {
    pub fn exceeds_win_history_limit(&self) -> bool {
        let size = if self.wrote_png { self.png_bytes } else { self.dib_bytes };
        size > WIN_HISTORY_MAX_BYTES
    }
}

/// Build a 4-byte little-endian DWORD HGLOBAL for Windows clipboard policy hints.
unsafe fn build_dword_hglobal(value: u32) -> Result<HGLOBAL, String> {
    let bytes = value.to_le_bytes();
    let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
    if hmem == 0 {
        return Err("GlobalAlloc(DWORD) failed".into());
    }
    let dst = GlobalLock(hmem) as *mut u8;
    if dst.is_null() {
        GlobalFree(hmem);
        return Err("GlobalLock(DWORD) failed".into());
    }
    ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
    GlobalUnlock(hmem);
    Ok(hmem)
}

/// Build a bottom-up 32-bit BI_RGB CF_DIB HGLOBAL for maximum Win32 app compatibility.
unsafe fn build_dib_hglobal(bgra: &[u8], width: i32, height: i32) -> Result<HGLOBAL, String> {
    let hdr_size = std::mem::size_of::<BITMAPINFOHEADER>();
    let row_bytes = (width as usize) * 4;
    let img_bytes = row_bytes * (height as usize);
    let total = hdr_size + img_bytes;

    let hmem = GlobalAlloc(GMEM_MOVEABLE, total);
    if hmem == 0 {
        return Err("GlobalAlloc(CF_DIB) failed".into());
    }
    let dst_ptr = GlobalLock(hmem) as *mut u8;
    if dst_ptr.is_null() {
        GlobalFree(hmem);
        return Err("GlobalLock(CF_DIB) failed".into());
    }

    let hdr = BITMAPINFOHEADER {
        biSize: hdr_size as u32,
        biWidth: width,
        biHeight: height, // positive = bottom-up, universally supported
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        biSizeImage: img_bytes as u32,
        biXPelsPerMeter: 0,
        biYPelsPerMeter: 0,
        biClrUsed: 0,
        biClrImportant: 0,
    };
    ptr::copy_nonoverlapping(&hdr as *const BITMAPINFOHEADER as *const u8, dst_ptr, hdr_size);

    let pix_dst = dst_ptr.add(hdr_size);
    for y in 0..(height as usize) {
        let src_row = (height as usize - 1 - y) * row_bytes;
        let dst_row = y * row_bytes;
        ptr::copy_nonoverlapping(bgra.as_ptr().add(src_row), pix_dst.add(dst_row), row_bytes);
    }

    GlobalUnlock(hmem);
    Ok(hmem)
}

unsafe fn open_clipboard_reliable(owner_hwnd: HWND) -> Result<u32, String> {
    let mut attempts = 0u32;
    for i in 0..20u32 {
        attempts = i + 1;
        if OpenClipboard(owner_hwnd) != 0 {
            return Ok(attempts);
        }
        Sleep((10 + i * 3).min(40));
    }
    let lock_hwnd = GetOpenClipboardWindow();
    Err(format!("Clipboard locked after {} attempts (holder hwnd={})", attempts, lock_hwnd))
}

unsafe fn build_hdrop_hglobal(paths: &[std::path::PathBuf]) -> Result<HGLOBAL, String> {
    let hdr_size = std::mem::size_of::<DROPFILES>();
    let mut wide_list: Vec<u16> = Vec::new();
    for p in paths {
        let s = p.to_string_lossy();
        wide_list.extend(s.encode_utf16());
        wide_list.push(0);
    }
    wide_list.push(0);

    let total = hdr_size + wide_list.len() * 2;
    let hmem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total);
    if hmem == 0 {
        return Err("GlobalAlloc(CF_HDROP) failed".into());
    }
    let dst = GlobalLock(hmem) as *mut u8;
    if dst.is_null() {
        GlobalFree(hmem);
        return Err("GlobalLock(CF_HDROP) failed".into());
    }
    let df = DROPFILES {
        pFiles: hdr_size as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: 0,
        fWide: 1,
    };
    ptr::copy_nonoverlapping(&df as *const DROPFILES as *const u8, dst, hdr_size);
    ptr::copy_nonoverlapping(wide_list.as_ptr() as *const u8, dst.add(hdr_size), wide_list.len() * 2);
    GlobalUnlock(hmem);
    Ok(hmem)
}

pub fn copy_files_hdrop(owner_hwnd: HWND, paths: &[std::path::PathBuf]) -> Result<u32, String> {
    if paths.is_empty() {
        return Err("No files to copy".into());
    }
    unsafe {
        let h_drop = build_hdrop_hglobal(paths)?;
        let seq_before = GetClipboardSequenceNumber();
        let attempts = match open_clipboard_reliable(owner_hwnd) {
            Ok(n) => n,
            Err(e) => {
                GlobalFree(h_drop);
                return Err(e);
            }
        };
        EmptyClipboard();
        let wrote = SetClipboardData(CF_HDROP, h_drop) != 0;
        if !wrote {
            GlobalFree(h_drop);
        }
        CloseClipboard();
        let seq_after = GetClipboardSequenceNumber();
        if !wrote {
            return Err("SetClipboardData(CF_HDROP) failed".into());
        }
        if seq_after == seq_before {
            return Err(format!("Clipboard sequence did not advance ({})", seq_after));
        }
        Ok(attempts)
    }
}

/// Reliable clipboard copy that eliminates Lightshot's intermittent Ctrl+C drops:
/// 1. Pre-encodes PNG (richest first), CF_DIB, and CanIncludeInClipboardHistory=1 *before* opening clipboard.
/// 2. Retries OpenClipboard up to 20 times with short backoff to beat cbdhsvc / FDM locks.
/// 3. Verifies GetClipboardSequenceNumber() incremented.
pub fn copy_bgra_reliable(owner_hwnd: HWND, bgra: &[u8], width: i32, height: i32) -> Result<CopyReport, String> {
    if width <= 0 || height <= 0 {
        return Err("Empty image".into());
    }

    unsafe {
        let cf_png = RegisterClipboardFormatW(wide("PNG").as_ptr());
        let cf_history = RegisterClipboardFormatW(wide(CF_NAME_HISTORY).as_ptr());
        let h_dib = build_dib_hglobal(bgra, width, height)?;
        let h_png = encode_bgra_to_png_hglobal(bgra, width, height).ok();
        let h_hist = if cf_history != 0 { build_dword_hglobal(1).ok() } else { None };
        let png_bytes = h_png.map(|hp| GlobalSize(hp)).unwrap_or(0);
        let dib_bytes = std::mem::size_of::<BITMAPINFOHEADER>()
            .saturating_add((width as usize).saturating_mul(height as usize).saturating_mul(4));

        let seq_before = GetClipboardSequenceNumber();
        let attempts = match open_clipboard_reliable(owner_hwnd) {
            Ok(n) => n,
            Err(e) => {
                GlobalFree(h_dib);
                if let Some(hp) = h_png {
                    GlobalFree(hp);
                }
                if let Some(hh) = h_hist {
                    GlobalFree(hh);
                }
                return Err(e);
            }
        };

        EmptyClipboard();

        // Place richest format first (PNG), then CF_DIB for legacy Win32 compatibility.
        let mut wrote_png = false;
        if let Some(hp) = h_png {
            if cf_png != 0 && SetClipboardData(cf_png, hp) != 0 {
                wrote_png = true;
            } else {
                GlobalFree(hp);
            }
        }

        let mut wrote_dib = false;
        if SetClipboardData(CF_DIB, h_dib) != 0 {
            wrote_dib = true;
        } else {
            GlobalFree(h_dib);
        }

        let mut history_opt_in = false;
        if let Some(hh) = h_hist {
            if cf_history != 0 && SetClipboardData(cf_history, hh) != 0 {
                history_opt_in = true;
            } else {
                GlobalFree(hh);
            }
        }

        CloseClipboard();

        let seq_after = GetClipboardSequenceNumber();
        if !wrote_dib && !wrote_png {
            return Err("SetClipboardData failed for both CF_DIB and PNG".into());
        }
        if seq_after == seq_before {
            return Err(format!(
                "Clipboard sequence did not advance ({})",
                seq_after
            ));
        }

        Ok(CopyReport {
            attempts,
            wrote_dib,
            wrote_png,
            history_opt_in,
            png_bytes,
            dib_bytes,
            seq_before,
            seq_after,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_limit_uses_png_when_written_else_dib() {
        let base = CopyReport {
            attempts: 1,
            wrote_dib: true,
            wrote_png: true,
            history_opt_in: true,
            png_bytes: 1_500_000,
            dib_bytes: 14_745_600,
            seq_before: 1,
            seq_after: 2,
        };
        assert!(!base.exceeds_win_history_limit());

        let big_png = CopyReport { png_bytes: WIN_HISTORY_MAX_BYTES + 1, ..base };
        assert!(big_png.exceeds_win_history_limit());

        let dib_only = CopyReport { wrote_png: false, png_bytes: 0, dib_bytes: WIN_HISTORY_MAX_BYTES + 1, ..base };
        assert!(dib_only.exceeds_win_history_limit());

        let small_dib_only = CopyReport { wrote_png: false, png_bytes: 0, dib_bytes: 1024, ..base };
        assert!(!small_dib_only.exceeds_win_history_limit());
    }
}
