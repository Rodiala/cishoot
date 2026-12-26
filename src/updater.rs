use std::ffi::c_void;
use std::fs::{self, File};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr;

use crate::win32::*;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_API_URL: &str = "https://api.github.com/repos/Rodiala/cishoot/releases/latest";
const ALLOWED_ASSET_PREFIX: &str = "https://github.com/Rodiala/cishoot/releases/download/";
const MAX_JSON_BYTES: usize = 1024 * 1024;
const MAX_INSTALLER_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: String,
    pub notes: Vec<String>,
    pub asset_name: String,
    pub download_url: String,
    pub size: u64,
}

pub fn parse_semver(s: &str) -> Option<(u32, u32, u32)> {
    let trimmed = s.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    match (parse_semver(latest), parse_semver(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

pub fn clean_release_notes(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in body.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed == "---" {
            continue;
        }
        let is_heading = trimmed.starts_with('#');
        let mut line = if is_heading {
            trimmed.trim_start_matches('#').trim().to_string()
        } else {
            trimmed.to_string()
        };
        let lower_head = line.replace("**", "").trim().to_ascii_lowercase();
        if lower_head.starts_with("new contributors") {
            break;
        }
        if is_heading && (line.is_empty() || lower_head == "what's changed") {
            continue;
        }
        if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            let mut item = rest.trim().to_string();
            if let Some((head, tail)) = item.rsplit_once(" in ") {
                if tail.trim().starts_with("https://") || tail.trim().starts_with("http://") {
                    item = head.trim_end().to_string();
                }
            }
            if let Some((head, tail)) = item.rsplit_once(" by @") {
                if !tail.contains(' ') {
                    item = head.trim_end().to_string();
                }
            }
            line = format!("• {}", item);
        }
        let cleaned = line.replace("**", "").replace('`', "").trim().to_string();
        let lower = cleaned.to_ascii_lowercase();
        if cleaned.is_empty()
            || lower.starts_with("full changelog")
            || lower.starts_with("https://")
            || lower.starts_with("http://")
            || cleaned == "•"
        {
            continue;
        }
        out.push(cleaned);
    }
    if out.is_empty() {
        out.push("Bug fixes and improvements.".into());
    }
    out
}

fn find_json_key<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{}\"", key);
    let bytes = json.as_bytes();
    let mut idx = 0;
    while let Some(pos) = json[idx..].find(&needle) {
        let abs = idx + pos;
        let escaped = abs > 0 && bytes[abs - 1] == b'\\';
        let after = abs + needle.len();
        if !escaped {
            let rest = json[after..].trim_start();
            if let Some(val) = rest.strip_prefix(':') {
                return Some(val.trim_start());
            }
        }
        idx = after;
    }
    None
}

fn parse_json_string(input: &str) -> Option<(String, &str)> {
    let mut chars = input.strip_prefix('"')?.char_indices();
    let mut out = String::new();
    while let Some((i, ch)) = chars.next() {
        match ch {
            '"' => return Some((out, &input[i + 1..])),
            '\\' => {
                let (_, esc) = chars.next()?;
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'b' => out.push('\x08'),
                    'f' => out.push('\x0C'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'u' => {
                        let mut hex = String::with_capacity(4);
                        for _ in 0..4 {
                            hex.push(chars.next()?.1);
                        }
                        let code = u16::from_str_radix(&hex, 16).ok()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            let _ = chars.next()?; // '\'
                            let _ = chars.next()?; // 'u'
                            let mut low_hex = String::with_capacity(4);
                            for _ in 0..4 {
                                low_hex.push(chars.next()?.1);
                            }
                            let low = u16::from_str_radix(&low_hex, 16).ok()?;
                            let full = 0x10000
                                + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                            if let Some(c) = char::from_u32(full) {
                                out.push(c);
                            }
                        } else if let Some(c) = char::from_u32(code as u32) {
                            out.push(c);
                        }
                    }
                    other => out.push(other),
                }
            }
            c => out.push(c),
        }
    }
    None
}

fn parse_json_u64(input: &str) -> Option<u64> {
    let digits_end = input
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(input.len());
    if digits_end == 0 {
        return None;
    }
    input[..digits_end].parse().ok()
}

fn split_json_objects(array_slice: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = array_slice.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut esc = false;
    let mut start: Option<usize> = None;
    for (i, &b) in bytes.iter().enumerate() {
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => {
                if depth == 0 {
                    start = Some(i);
                }
                depth += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    if let Some(s) = start.take() {
                        out.push(&array_slice[s..=i]);
                    }
                }
            }
            b']' if depth == 0 => break,
            _ => {}
        }
    }
    out
}

pub fn parse_release_json(json: &str) -> Result<ReleaseInfo, String> {
    let tag = find_json_key(json, "tag_name")
        .and_then(parse_json_string)
        .map(|(s, _)| s)
        .ok_or_else(|| "Missing tag_name in GitHub release".to_string())?;
    if parse_semver(&tag).is_none() {
        return Err(format!("Unsupported release version tag: {}", tag));
    }
    let version = tag.trim().trim_start_matches(['v', 'V']).to_string();
    let body = find_json_key(json, "body")
        .and_then(parse_json_string)
        .map(|(s, _)| s)
        .unwrap_or_default();

    let assets_slice = find_json_key(json, "assets")
        .and_then(|s| s.strip_prefix('['))
        .ok_or_else(|| "Missing assets in GitHub release".to_string())?;

    let mut chosen: Option<(String, String, u64)> = None;
    for obj in split_json_objects(assets_slice) {
        let name = find_json_key(obj, "name")
            .and_then(parse_json_string)
            .map(|(s, _)| s)
            .unwrap_or_default();
        let url = find_json_key(obj, "browser_download_url")
            .and_then(parse_json_string)
            .map(|(s, _)| s)
            .unwrap_or_default();
        let size = find_json_key(obj, "size")
            .and_then(parse_json_u64)
            .unwrap_or(0);
        if name.to_ascii_lowercase().ends_with(".exe") {
            let is_setup = name.to_ascii_lowercase().contains("setup");
            if is_setup || chosen.is_none() {
                chosen = Some((name, url, size));
                if is_setup {
                    break;
                }
            }
        }
    }

    let (asset_name, download_url, size) =
        chosen.ok_or_else(|| "No Windows installer (.exe) found in latest release".to_string())?;
    if !download_url.starts_with(ALLOWED_ASSET_PREFIX) {
        return Err("Refusing untrusted release download URL".into());
    }

    Ok(ReleaseInfo {
        tag,
        version,
        notes: clean_release_notes(&body),
        asset_name,
        download_url,
        size,
    })
}

fn split_https_url(url: &str) -> Result<(String, String), String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| "Only HTTPS update URLs are supported".to_string())?;
    let (host, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if host.is_empty() {
        return Err("Invalid update URL host".into());
    }
    Ok((host.to_string(), path.to_string()))
}

struct WinHttpGuard(*mut c_void);
impl Drop for WinHttpGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = WinHttpCloseHandle(self.0);
            }
        }
    }
}

fn winhttp_get<F: FnMut(&[u8], u64) -> Result<(), String>>(
    url: &str,
    accept: &str,
    mut on_chunk: F,
) -> Result<(), String> {
    let (host, path) = split_https_url(url)?;
    unsafe {
        let agent = wide(&format!("Cishot/{}", CURRENT_VERSION));
        let session = WinHttpGuard(WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        ));
        if session.0.is_null() {
            return Err("WinHttpOpen failed".into());
        }

        let whost = wide(&host);
        let connect = WinHttpGuard(WinHttpConnect(session.0, whost.as_ptr(), 443, 0));
        if connect.0.is_null() {
            return Err(format!("Could not connect to {}", host));
        }

        let verb = wide("GET");
        let wpath = wide(&path);
        let req = WinHttpGuard(WinHttpOpenRequest(
            connect.0,
            verb.as_ptr(),
            wpath.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        ));
        if req.0.is_null() {
            return Err("WinHttpOpenRequest failed".into());
        }

        let mut policy = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
        let _ = WinHttpSetOption(
            req.0,
            WINHTTP_OPTION_REDIRECT_POLICY,
            (&mut policy as *mut u32) as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        );

        let headers = wide(&format!("Accept: {}\r\n", accept));
        if WinHttpSendRequest(req.0, headers.as_ptr(), headers.len() as u32 - 1, ptr::null_mut(), 0, 0, 0) == 0 {
            return Err("Network request failed".into());
        }
        if WinHttpReceiveResponse(req.0, ptr::null_mut()) == 0 {
            return Err("No response from server".into());
        }

        let mut status: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        if WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            (&mut status as *mut u32) as *mut c_void,
            &mut status_len,
            ptr::null_mut(),
        ) == 0
        {
            return Err("Could not read HTTP status".into());
        }
        if status != 200 {
            return Err(format!("GitHub returned HTTP {}", status));
        }

        let mut total_read = 0u64;
        loop {
            let mut avail = 0u32;
            if WinHttpQueryDataAvailable(req.0, &mut avail) == 0 {
                return Err("Failed while reading response stream".into());
            }
            if avail == 0 {
                break;
            }
            let to_read = avail.min(64 * 1024);
            let mut buf = vec![0u8; to_read as usize];
            let mut read = 0u32;
            if WinHttpReadData(req.0, buf.as_mut_ptr() as *mut c_void, to_read, &mut read) == 0 {
                return Err("Failed while downloading update data".into());
            }
            if read == 0 {
                break;
            }
            total_read += read as u64;
            on_chunk(&buf[..read as usize], total_read)?;
        }
        Ok(())
    }
}

pub fn fetch_latest_release() -> Result<ReleaseInfo, String> {
    let mut body = Vec::new();
    winhttp_get(RELEASES_API_URL, "application/vnd.github+json", |chunk, total| {
        if total as usize > MAX_JSON_BYTES {
            return Err("Release metadata exceeded size limit".into());
        }
        body.extend_from_slice(chunk);
        Ok(())
    })?;
    let text = String::from_utf8(body).map_err(|_| "Invalid UTF-8 in release metadata".to_string())?;
    parse_release_json(&text)
}

pub fn download_installer<F: FnMut(u64, u64)>(
    release: &ReleaseInfo,
    mut on_progress: F,
) -> Result<PathBuf, String> {
    if !release.download_url.starts_with(ALLOWED_ASSET_PREFIX) {
        return Err("Refusing untrusted release download URL".into());
    }
    let (maj, min, pat) = parse_semver(&release.version)
        .ok_or_else(|| format!("Invalid release version: {}", release.version))?;
    let path = std::env::temp_dir().join(format!("cishot_update_{}.{}.{}.exe", maj, min, pat));
    let mut file = File::create(&path)
        .map_err(|e| format!("Could not create temp installer: {}", e))?;
    let res = winhttp_get(&release.download_url, "application/octet-stream", |chunk, total| {
        if total > MAX_INSTALLER_BYTES {
            return Err("Installer exceeded size limit".into());
        }
        file.write_all(chunk)
            .map_err(|e| format!("Could not write installer: {}", e))?;
        on_progress(total, release.size);
        Ok(())
    });
    if let Err(e) = res {
        drop(file);
        let _ = fs::remove_file(&path);
        return Err(e);
    }
    file.flush()
        .map_err(|e| format!("Could not flush installer: {}", e))?;
    Ok(path)
}

pub fn launch_silent_installer(installer_path: &Path) -> Result<(), String> {
    Command::new(installer_path)
        .args([
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/CLOSEAPPLICATIONS",
            "/SP-",
            "/LAUNCH=1",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not start installer: {}", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_v_prefix_and_ordering() {
        assert_eq!(parse_semver("v0.2.3"), Some((0, 2, 3)));
        assert_eq!(parse_semver("1.4.0-rc1"), Some((1, 4, 0)));
        assert!(is_newer_version("v0.2.3", "0.2.2"));
        assert!(is_newer_version("1.0.0", "0.9.9"));
        assert!(!is_newer_version("v0.2.2", "0.2.2"));
        assert!(!is_newer_version("v0.2.1", "0.2.2"));
    }

    #[test]
    fn parse_release_json_extracts_tag_notes_and_asset() {
        let sample = r###"{
            "tag_name": "v0.3.0",
            "body": "## What's new\r\n- Multi-screenshot **strip**\r\n- Clean mosaic blur\r\n",
            "assets": [
                {
                    "name": "Cishot-Setup-0.3.0.exe",
                    "size": 2400123,
                    "browser_download_url": "https://github.com/Rodiala/cishoot/releases/download/v0.3.0/Cishot-Setup-0.3.0.exe"
                }
            ]
        }"###;
        let info = parse_release_json(sample).expect("parse succeeds");
        assert_eq!(info.tag, "v0.3.0");
        assert_eq!(info.version, "0.3.0");
        assert_eq!(info.size, 2_400_123);
        assert_eq!(info.asset_name, "Cishot-Setup-0.3.0.exe");
        assert_eq!(
            info.notes,
            vec!["What's new", "• Multi-screenshot strip", "• Clean mosaic blur"]
        );
    }

    #[test]
    fn parse_release_json_rejects_untrusted_download_url() {
        let bad = r#"{
            "tag_name": "v0.3.0",
            "body": "notes",
            "assets": [{
                "name": "Cishot-Setup-0.3.0.exe",
                "size": 100,
                "browser_download_url": "https://evil.example/Cishot-Setup-0.3.0.exe"
            }]
        }"#;
        assert!(parse_release_json(bad).is_err());
    }

    #[test]
    fn clean_release_notes_strips_changelog_links_and_boilerplate() {
        assert_eq!(
            clean_release_notes(
                "**Full Changelog**: https://github.com/Rodiala/cishoot/compare/v0.2.2...v0.2.3"
            ),
            vec!["Bug fixes and improvements."]
        );
        let auto = "## What's Changed\r\n* Fix tip handle visibility by @Rodiala in https://github.com/Rodiala/cishoot/pull/1\r\n* Ignore click-only instructions\r\n## New Contributors\r\n* @someone made their first contribution\r\n**Full Changelog**: https://github.com/Rodiala/cishoot/compare/v0.2.3...v0.2.4";
        assert_eq!(
            clean_release_notes(auto),
            vec![
                "• Fix tip handle visibility",
                "• Ignore click-only instructions",
            ]
        );
    }
}
