#![windows_subsystem = "windows"]

mod capture;
mod clipboard;
mod config;
mod options;
mod overlay;
mod preview;
mod scroll;
mod session;
mod strip;
mod toast;
mod updater;
mod win32;

use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::fs;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use config::{format_hotkey, load_config, save_config, Config};
use overlay::CaptureOptions;
use win32::*;

const MAIN_CLASS: &str = "Cishot.Main";
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const APP_NAME: &str = "Cishot";
const TASK_NAME: &str = "Cishot";
const HOTKEY_ID: i32 = 1;
const MULTI_HOTKEY_ID: i32 = 2;
const SCROLL_HOTKEY_ID: i32 = 3;
const TRAY_ID: u32 = 1;
const MOD_MASK: u32 = MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_WIN;
const WM_KEYUP_U: usize = WM_KEYUP as usize;
const WM_SYSKEYUP_U: usize = WM_SYSKEYUP as usize;

static HK_ENABLED: AtomicBool = AtomicBool::new(false);
static HK_MODS: AtomicU32 = AtomicU32::new(0);
static HK_VK: AtomicU32 = AtomicU32::new(0);
static HK_SWALLOWED: AtomicBool = AtomicBool::new(false);
static MULTI_HK_ENABLED: AtomicBool = AtomicBool::new(false);
static MULTI_HK_MODS: AtomicU32 = AtomicU32::new(0);
static MULTI_HK_VK: AtomicU32 = AtomicU32::new(0);
static MULTI_HK_SWALLOWED: AtomicBool = AtomicBool::new(false);
static SCROLL_HK_ENABLED: AtomicBool = AtomicBool::new(false);
static SCROLL_HK_MODS: AtomicU32 = AtomicU32::new(0);
static SCROLL_HK_VK: AtomicU32 = AtomicU32::new(0);
static SCROLL_HK_SWALLOWED: AtomicBool = AtomicBool::new(false);
static HK_PRIORITIZE: AtomicBool = AtomicBool::new(false);

const IDM_CAPTURE: usize = 1001;
const IDM_MULTI_CAPTURE: usize = 1004;
const IDM_SCROLL_CAPTURE: usize = 1005;
const IDM_SHOW_SET: usize = 1003;
const IDM_OPTIONS: usize = 1002;
const IDM_EXIT: usize = 1099;

thread_local! {
    static CONFIG: RefCell<Config> = RefCell::new(Config::default());
    static MAIN_HWND: Cell<HWND> = const { Cell::new(0) };
    static TRAY_ICON: Cell<HICON> = const { Cell::new(0) };
    static HINSTANCE_GLOBAL: Cell<HINSTANCE> = const { Cell::new(0) };
    static KB_HOOK: Cell<isize> = const { Cell::new(0) };
    static INSTANCE_MUTEX: Cell<isize> = const { Cell::new(0) };
    static PENDING_UPDATE_TOAST: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn main_hwnd() -> HWND { MAIN_HWND.with(|c| c.get()) }
fn set_main_hwnd(v: HWND) { MAIN_HWND.with(|c| c.set(v)); }
fn tray_icon() -> HICON { TRAY_ICON.with(|c| c.get()) }
fn set_tray_icon(v: HICON) { TRAY_ICON.with(|c| c.set(v)); }
fn app_hinst() -> HINSTANCE { HINSTANCE_GLOBAL.with(|c| c.get()) }
fn set_app_hinst(v: HINSTANCE) { HINSTANCE_GLOBAL.with(|c| c.set(v)); }
fn kb_hook() -> isize { KB_HOOK.with(|c| c.get()) }
fn set_kb_hook(v: isize) { KB_HOOK.with(|c| c.set(v)); }

fn release_instance_mutex() {
    let m = INSTANCE_MUTEX.with(|c| {
        let old = c.get();
        c.set(0);
        old
    });
    if m != 0 {
        unsafe {
            CloseHandle(m);
        }
    }
}

fn reacquire_instance_mutex() {
    unsafe {
        let mutex_name = wide("Local\\CishotSingleInstance");
        let m = CreateMutexW(ptr::null(), 1, mutex_name.as_ptr());
        if m != 0 && GetLastError() != ERROR_ALREADY_EXISTS {
            INSTANCE_MUTEX.with(|c| c.set(m));
        } else if m != 0 {
            CloseHandle(m);
        }
    }
}

fn on_install_update(installer_path: &std::path::Path) -> Result<(), String> {
    let mut cfg = get_config();
    cfg.pending_update_from = Some(updater::CURRENT_VERSION.to_string());
    persist_config(&cfg);
    set_config(cfg);

    release_instance_mutex();
    if let Err(err) = updater::launch_silent_installer(installer_path) {
        let mut rollback = get_config();
        rollback.pending_update_from = None;
        persist_config(&rollback);
        set_config(rollback);
        reacquire_instance_mutex();
        return Err(err);
    }
    unsafe {
        let hwnd = main_hwnd();
        if hwnd != 0 {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
    }
    Ok(())
}

fn get_config() -> Config {
    CONFIG.with(|c| c.borrow().clone())
}

fn set_config(cfg: Config) {
    CONFIG.with(|c| *c.borrow_mut() = cfg);
}

fn persist_config(cfg: &Config) {
    if let Err(err) = save_config(cfg) {
        notify_balloon_raw("Cishot config error".into(), err, NIIF_WARNING);
    }
}

fn on_selection_saved(rect: RECT) {
    let mut cfg = get_config();
    cfg.last_sel = Some(rect);
    if cfg.keep_selection {
        persist_config(&cfg);
    }
    set_config(cfg);
}

fn on_add_to_set(payload: overlay::SnapshotPayload) {
    strip::add_snapshot(payload);
}

fn on_overlay_closed() {
    unsafe {
        let hwnd = main_hwnd();
        if hwnd != 0 {
            let cfg = get_config();
            let _ = apply_hotkey(hwnd, &cfg);
        }
    }
    strip::show_if_nonempty();
}

fn on_scroll_cancelled() {
    unsafe {
        let hwnd = main_hwnd();
        if hwnd != 0 {
            let cfg = get_config();
            let _ = apply_hotkey(hwnd, &cfg);
        }
    }
    strip::show_if_nonempty();
}

unsafe fn suspend_register_hotkeys(hwnd: HWND) {
    UnregisterHotKey(hwnd, HOTKEY_ID);
    UnregisterHotKey(hwnd, MULTI_HOTKEY_ID);
    UnregisterHotKey(hwnd, SCROLL_HOTKEY_ID);
}

fn on_strip_new_capture() {
    unsafe {
        let hwnd = main_hwnd();
        if hwnd != 0 {
            PostMessageW(hwnd, WM_APP_CAPTURE, 1, 0);
        }
    }
}

fn get_save_cfg() -> (String, config::SaveFormat) {
    let cfg = get_config();
    let dir = if cfg.save_dir.is_empty() {
        config::default_save_dir()
    } else {
        cfg.save_dir
    };
    (dir, cfg.save_format)
}

fn get_auto_close_shot_set() -> bool {
    get_config().auto_close_shot_set
}

fn on_sheet_layout_changed(layout: config::SheetLayout) {
    let mut cfg = get_config();
    cfg.sheet_layout = layout;
    persist_config(&cfg);
    set_config(cfg);
}

fn on_color_changed(color: u32) {
    let mut cfg = get_config();
    cfg.draw_color = color;
    persist_config(&cfg);
    set_config(cfg);
}

fn on_text_size_changed(size: u32) {
    let mut cfg = get_config();
    cfg.text_size = size.clamp(config::MIN_TEXT_SIZE, config::MAX_TEXT_SIZE);
    persist_config(&cfg);
    set_config(cfg);
}

fn on_stroke_size_changed(size: u32) {
    let mut cfg = get_config();
    cfg.stroke_size = size.clamp(config::MIN_STROKE_SIZE, config::MAX_STROKE_SIZE);
    persist_config(&cfg);
    set_config(cfg);
}

fn on_marker_size_changed(size: u32) {
    let mut cfg = get_config();
    cfg.marker_size = size.clamp(config::MIN_MARKER_SIZE, config::MAX_MARKER_SIZE);
    persist_config(&cfg);
    set_config(cfg);
}

fn on_instruction_size_changed(size: u32) {
    let mut cfg = get_config();
    cfg.instruction_size = size.clamp(config::MIN_INSTRUCTION_SIZE, config::MAX_INSTRUCTION_SIZE);
    persist_config(&cfg);
    set_config(cfg);
}

fn exe_path() -> String {
    unsafe {
        let mut buf = vec![0u16; 1024];
        let n = GetModuleFileNameW(0, buf.as_mut_ptr(), buf.len() as u32);
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

fn is_process_elevated() -> bool {
    unsafe {
        let mut tok: HANDLE = 0;
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 || tok == 0 {
            return false;
        }
        let mut elevated: u32 = 0;
        let mut ret_len: u32 = 0;
        let ok = GetTokenInformation(
            tok,
            TOKEN_ELEVATION_CLASS,
            (&mut elevated as *mut u32) as *mut c_void,
            std::mem::size_of::<u32>() as u32,
            &mut ret_len,
        );
        CloseHandle(tok);
        ok != 0 && elevated != 0
    }
}

fn run_key_enabled() -> bool {
    unsafe {
        let sub = wide(RUN_KEY);
        let name = wide(APP_NAME);
        let mut hkey: HKEY = 0;
        if RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_QUERY_VALUE, &mut hkey) != 0 {
            return false;
        }
        let mut typ = 0u32;
        let mut size = 0u32;
        let rc = RegQueryValueExW(
            hkey,
            name.as_ptr(),
            ptr::null_mut(),
            &mut typ,
            ptr::null_mut(),
            &mut size,
        );
        RegCloseKey(hkey);
        rc == 0 && size > 0
    }
}

fn set_run_key(on: bool) {
    unsafe {
        let sub = wide(RUN_KEY);
        let name = wide(APP_NAME);
        let mut hkey: HKEY = 0;
        let mut disp = 0u32;
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            0,
            ptr::null(),
            0,
            KEY_SET_VALUE,
            ptr::null(),
            &mut hkey,
            &mut disp,
        ) != 0
        {
            return;
        }
        if on {
            let val = wide(&format!("\"{}\"", exe_path()));
            RegSetValueExW(
                hkey,
                name.as_ptr(),
                0,
                REG_SZ,
                val.as_ptr() as *const u8,
                (val.len() * 2) as u32,
            );
        } else {
            RegDeleteValueW(hkey, name.as_ptr());
        }
        RegCloseKey(hkey);
    }
}

fn schtask_exists() -> bool {
    Command::new("schtasks")
        .args(["/Query", "/TN", TASK_NAME])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn set_elevated_logon_task(on: bool) -> bool {
    if !on {
        return Command::new("schtasks")
            .args(["/Delete", "/TN", TASK_NAME, "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
    }
    let exe = xml_escape(&exe_path());
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n\
<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n\
  <Triggers>\r\n\
    <LogonTrigger><Enabled>true</Enabled></LogonTrigger>\r\n\
  </Triggers>\r\n\
  <Principals>\r\n\
    <Principal id=\"Author\">\r\n\
      <LogonType>InteractiveToken</LogonType>\r\n\
      <RunLevel>HighestAvailable</RunLevel>\r\n\
    </Principal>\r\n\
  </Principals>\r\n\
  <Settings>\r\n\
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\r\n\
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\r\n\
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\r\n\
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\r\n\
    <Priority>4</Priority>\r\n\
    <Enabled>true</Enabled>\r\n\
  </Settings>\r\n\
  <Actions Context=\"Author\">\r\n\
    <Exec><Command>{exe}</Command></Exec>\r\n\
  </Actions>\r\n\
</Task>\r\n"
    );
    let tmp = std::env::temp_dir().join("cishot_task.xml");
    let mut bytes = Vec::with_capacity(2 + xml.len() * 2);
    bytes.extend_from_slice(&[0xFF, 0xFE]);
    for u in xml.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    if fs::write(&tmp, bytes).is_err() {
        return false;
    }
    let ok = Command::new("schtasks")
        .args(["/Create", "/TN", TASK_NAME, "/XML", &tmp.to_string_lossy(), "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    let _ = fs::remove_file(&tmp);
    ok
}

fn autostart_enabled() -> bool {
    schtask_exists() || run_key_enabled()
}

fn set_autostart(on: bool, prioritize: bool) {
    if on {
        if prioritize && is_process_elevated() && set_elevated_logon_task(true) {
            set_run_key(false);
        } else {
            let _ = set_elevated_logon_task(false);
            set_run_key(true);
        }
    } else {
        let _ = set_elevated_logon_task(false);
        set_run_key(false);
    }
}

/// Programmatic 16x16 camera/crosshair tray icon (zero external asset dependency).
unsafe fn create_tray_icon() -> HICON {
    let size = 16i32;
    let mut bmi = BITMAPINFO::default();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = size;
    bmi.bmiHeader.biHeight = -size;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let mut bits_ptr: *mut std::ffi::c_void = ptr::null_mut();
    let dc = GetDC(0);
    let hbm_color = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, 0, 0);
    ReleaseDC(0, dc);

    if !bits_ptr.is_null() {
        let px = std::slice::from_raw_parts_mut(bits_ptr as *mut u32, (size * size) as usize);
        for y in 0..size {
            for x in 0..size {
                let idx = (y * size + x) as usize;
                let edge = (x == 0 || x == 15) && (y == 0 || y == 15);
                if edge {
                    px[idx] = 0x00_000000;
                    continue;
                }
                let corner_tl = (x == 3 && (3..=6).contains(&y)) || (y == 3 && (3..=6).contains(&x));
                let corner_br = (x == 12 && (9..=12).contains(&y)) || (y == 12 && (9..=12).contains(&x));
                let center = (x == 7 || x == 8) && (y == 7 || y == 8);
                if corner_tl || corner_br {
                    px[idx] = 0xFF_FFFFFF;
                } else if center {
                    px[idx] = 0xFF_38BDF8;
                } else {
                    px[idx] = 0xFF_0F172A;
                }
            }
        }
    }

    let mask_bytes = vec![0u8; (size * 4) as usize];
    let hbm_mask = CreateBitmap(size, size, 1, 1, mask_bytes.as_ptr() as *const std::ffi::c_void);

    let info = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: hbm_mask,
        hbmColor: hbm_color,
    };
    let icon = CreateIconIndirect(&info);
    DeleteObject(hbm_color);
    DeleteObject(hbm_mask);
    icon
}

fn tray_tip_text(cfg: &Config) -> String {
    if cfg.hotkey_enabled {
        format!("Cishot ({})", format_hotkey(cfg.hotkey_mods, cfg.hotkey_vk))
    } else {
        "Cishot".into()
    }
}

unsafe fn add_tray_icon(hwnd: HWND, icon: HICON, cfg: &Config) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ID;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAYICON;
    nid.hIcon = icon;
    copy_wide_into(&mut nid.szTip, &tray_tip_text(cfg));
    Shell_NotifyIconW(NIM_ADD, &nid);
}

unsafe fn update_tray_tip(cfg: &Config) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = main_hwnd();
    nid.uID = TRAY_ID;
    nid.uFlags = NIF_TIP;
    copy_wide_into(&mut nid.szTip, &tray_tip_text(cfg));
    Shell_NotifyIconW(NIM_MODIFY, &nid);
}

/// Shows a tray balloon notification.
/// Copy/save info balloons (`NIIF_INFO`) respect `cfg.show_notifications`;
/// warnings and errors are always shown.
pub fn notify_balloon(title: String, body: String, flags: u32) {
    if flags == NIIF_INFO && !get_config().show_notifications {
        return;
    }
    notify_balloon_raw(title, body, flags);
}

fn notify_balloon_raw(title: String, body: String, flags: u32) {
    unsafe {
        let hwnd = main_hwnd();
        if hwnd == 0 {
            return;
        }
        let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = TRAY_ID;
        nid.uFlags = NIF_INFO;
        nid.dwInfoFlags = flags;
        copy_wide_into(&mut nid.szInfoTitle, &title);
        copy_wide_into(&mut nid.szInfo, &body);
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

unsafe fn remove_tray_icon(hwnd: HWND) {
    let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_ID;
    Shell_NotifyIconW(NIM_DELETE, &nid);
}

fn hotkey_should_capture(
    enabled: bool,
    hk_mods: u32,
    hk_vk: u32,
    recording: bool,
    overlay_open: bool,
    vk: u32,
    mods: u32,
) -> bool {
    enabled && !recording && !overlay_open && vk == hk_vk && (mods & MOD_MASK) == (hk_mods & MOD_MASK)
}

unsafe extern "system" fn ll_keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
        let enabled = HK_ENABLED.load(Ordering::Relaxed);
        let hk_vk = HK_VK.load(Ordering::Relaxed);
        let hk_mods = HK_MODS.load(Ordering::Relaxed);
        let m_enabled = MULTI_HK_ENABLED.load(Ordering::Relaxed);
        let m_vk = MULTI_HK_VK.load(Ordering::Relaxed);
        let m_mods = MULTI_HK_MODS.load(Ordering::Relaxed);
        let s_enabled = SCROLL_HK_ENABLED.load(Ordering::Relaxed);
        let s_vk = SCROLL_HK_VK.load(Ordering::Relaxed);
        let s_mods = SCROLL_HK_MODS.load(Ordering::Relaxed);

        if wparam == WM_KEYUP_U || wparam == WM_SYSKEYUP_U {
            if kb.vkCode == hk_vk && HK_SWALLOWED.swap(false, Ordering::Relaxed) {
                return 1;
            }
            if kb.vkCode == m_vk && MULTI_HK_SWALLOWED.swap(false, Ordering::Relaxed) {
                return 1;
            }
            if kb.vkCode == s_vk && SCROLL_HK_SWALLOWED.swap(false, Ordering::Relaxed) {
                return 1;
            }
        } else if (wparam == WM_KEYDOWN as usize || wparam == WM_SYSKEYDOWN as usize)
            && ((enabled && kb.vkCode == hk_vk)
                || (m_enabled && kb.vkCode == m_vk)
                || (s_enabled && kb.vkCode == s_vk))
        {
            let mut mods = 0u32;
            if (GetAsyncKeyState(VK_CONTROL) as u16 & 0x8000) != 0 { mods |= MOD_CONTROL; }
            if (GetAsyncKeyState(VK_MENU) as u16 & 0x8000) != 0 { mods |= MOD_ALT; }
            if (GetAsyncKeyState(VK_SHIFT) as u16 & 0x8000) != 0 { mods |= MOD_SHIFT; }
            if (GetAsyncKeyState(VK_LWIN) as u16 & 0x8000) != 0
                || (GetAsyncKeyState(VK_RWIN) as u16 & 0x8000) != 0
            {
                mods |= MOD_WIN;
            }
            let hwnd = main_hwnd();
            let rec = options::is_recording_hotkey();
            let busy = overlay::is_overlay_open() || scroll::is_scroll_active();
            if hwnd != 0 && hotkey_should_capture(enabled, hk_mods, hk_vk, rec, busy, kb.vkCode, mods) {
                HK_SWALLOWED.store(true, Ordering::Relaxed);
                PostMessageW(hwnd, WM_APP_CAPTURE, 0, 0);
                return 1;
            }
            if hwnd != 0 && hotkey_should_capture(m_enabled, m_mods, m_vk, rec, busy, kb.vkCode, mods) {
                MULTI_HK_SWALLOWED.store(true, Ordering::Relaxed);
                PostMessageW(hwnd, WM_APP_CAPTURE, 1, 0);
                return 1;
            }
            if hwnd != 0 && hotkey_should_capture(s_enabled, s_mods, s_vk, rec, busy, kb.vkCode, mods) {
                SCROLL_HK_SWALLOWED.store(true, Ordering::Relaxed);
                PostMessageW(hwnd, WM_APP_CAPTURE, 2, 0);
                return 1;
            }
        }
    }
    CallNextHookEx(kb_hook(), code, wparam, lparam)
}

unsafe fn apply_hotkey(hwnd: HWND, cfg: &Config) -> (bool, bool, bool) {
    suspend_register_hotkeys(hwnd);
    let prev_hook = kb_hook();
    if prev_hook != 0 {
        UnhookWindowsHookEx(prev_hook);
        set_kb_hook(0);
    }
    let cap_active = cfg.hotkey_enabled && cfg.hotkey_vk > 0 && cfg.hotkey_vk < 256;
    let multi_active = cfg.multi_hotkey_enabled && cfg.multi_hotkey_vk > 0 && cfg.multi_hotkey_vk < 256;
    let scroll_active = cfg.scroll_hotkey_enabled && cfg.scroll_hotkey_vk > 0 && cfg.scroll_hotkey_vk < 256;

    let dup_multi = cap_active
        && multi_active
        && cfg.hotkey_vk == cfg.multi_hotkey_vk
        && (cfg.hotkey_mods & MOD_MASK) == (cfg.multi_hotkey_mods & MOD_MASK);
    let dup_scroll = scroll_active
        && ((cap_active
            && cfg.hotkey_vk == cfg.scroll_hotkey_vk
            && (cfg.hotkey_mods & MOD_MASK) == (cfg.scroll_hotkey_mods & MOD_MASK))
            || (multi_active
                && !dup_multi
                && cfg.multi_hotkey_vk == cfg.scroll_hotkey_vk
                && (cfg.multi_hotkey_mods & MOD_MASK) == (cfg.scroll_hotkey_mods & MOD_MASK)));

    let multi_eff = multi_active && !dup_multi;
    let scroll_eff = scroll_active && !dup_scroll;

    HK_SWALLOWED.store(false, Ordering::Relaxed);
    HK_ENABLED.store(cap_active, Ordering::Relaxed);
    HK_MODS.store(cfg.hotkey_mods & MOD_MASK, Ordering::Relaxed);
    HK_VK.store(cfg.hotkey_vk, Ordering::Relaxed);
    MULTI_HK_SWALLOWED.store(false, Ordering::Relaxed);
    MULTI_HK_ENABLED.store(multi_eff, Ordering::Relaxed);
    MULTI_HK_MODS.store(cfg.multi_hotkey_mods & MOD_MASK, Ordering::Relaxed);
    MULTI_HK_VK.store(cfg.multi_hotkey_vk, Ordering::Relaxed);
    SCROLL_HK_SWALLOWED.store(false, Ordering::Relaxed);
    SCROLL_HK_ENABLED.store(scroll_eff, Ordering::Relaxed);
    SCROLL_HK_MODS.store(cfg.scroll_hotkey_mods & MOD_MASK, Ordering::Relaxed);
    SCROLL_HK_VK.store(cfg.scroll_hotkey_vk, Ordering::Relaxed);
    HK_PRIORITIZE.store(cfg.prioritize_screenshot, Ordering::Relaxed);

    if !cap_active && !multi_eff && !scroll_eff {
        return (true, !dup_multi, !dup_scroll);
    }
    // Low-level hook runs before RegisterHotKey and eats the key so no app can steal priority
    let hook = SetWindowsHookExW(WH_KEYBOARD_LL, ll_keyboard_proc, app_hinst(), 0);
    set_kb_hook(hook);
    let busy = options::is_recording_hotkey() || overlay::is_overlay_open() || scroll::is_scroll_active();
    let cap_ok = if !cap_active {
        true
    } else if !busy {
        (RegisterHotKey(hwnd, HOTKEY_ID, cfg.hotkey_mods | MOD_NOREPEAT, cfg.hotkey_vk) != 0) || hook != 0
    } else {
        true
    };
    let multi_ok = if dup_multi {
        false
    } else if !multi_eff {
        true
    } else if !busy {
        (RegisterHotKey(hwnd, MULTI_HOTKEY_ID, cfg.multi_hotkey_mods | MOD_NOREPEAT, cfg.multi_hotkey_vk) != 0)
            || hook != 0
    } else {
        true
    };
    let scroll_ok = if dup_scroll {
        false
    } else if !scroll_eff {
        true
    } else if !busy {
        (RegisterHotKey(hwnd, SCROLL_HOTKEY_ID, cfg.scroll_hotkey_mods | MOD_NOREPEAT, cfg.scroll_hotkey_vk) != 0)
            || hook != 0
    } else {
        true
    };
    (cap_ok, multi_ok, scroll_ok)
}

fn on_recording_changed(recording: bool) {
    unsafe {
        let hwnd = main_hwnd();
        if hwnd == 0 || !HK_PRIORITIZE.load(Ordering::Relaxed) {
            return;
        }
        let cfg = get_config();
        if recording {
            // Only release RegisterHotKey while recording; KB_HOOK stays active & passes through
            suspend_register_hotkeys(hwnd);
        } else {
            let cap_active = cfg.hotkey_enabled && cfg.hotkey_vk > 0 && cfg.hotkey_vk < 256;
            let multi_active = cfg.multi_hotkey_enabled && cfg.multi_hotkey_vk > 0 && cfg.multi_hotkey_vk < 256;
            let scroll_active = cfg.scroll_hotkey_enabled && cfg.scroll_hotkey_vk > 0 && cfg.scroll_hotkey_vk < 256;
            if cap_active {
                let _ = RegisterHotKey(hwnd, HOTKEY_ID, cfg.hotkey_mods | MOD_NOREPEAT, cfg.hotkey_vk);
            }
            if multi_active {
                let _ = RegisterHotKey(hwnd, MULTI_HOTKEY_ID, cfg.multi_hotkey_mods | MOD_NOREPEAT, cfg.multi_hotkey_vk);
            }
            if scroll_active {
                let _ = RegisterHotKey(hwnd, SCROLL_HOTKEY_ID, cfg.scroll_hotkey_mods | MOD_NOREPEAT, cfg.scroll_hotkey_vk);
            }
            if (cap_active || multi_active || scroll_active) && kb_hook() == 0 {
                set_kb_hook(SetWindowsHookExW(WH_KEYBOARD_LL, ll_keyboard_proc, app_hinst(), 0));
            }
        }
    }
}

unsafe fn show_pending_update_toast(opts_hwnd: HWND) {
    let Some(from_ver) = PENDING_UPDATE_TOAST.with(|c| c.borrow_mut().take()) else {
        return;
    };
    let main = main_hwnd();
    let use_opts = opts_hwnd != 0 && IsWindow(opts_hwnd) != 0;
    let owner = if use_opts { opts_hwnd } else { main };
    let anchor = use_opts.then_some(toast::ToastAnchor {
        owner: opts_hwnd,
        client_right_x: options::TOAST_ANCHOR_RIGHT,
        client_bottom_y: options::TOAST_ANCHOR_BOTTOM,
    });
    if !toast::show_update_toast(app_hinst(), owner, &from_ver, updater::CURRENT_VERSION, anchor) {
        notify_balloon_raw(
            "Update successful".into(),
            format!("Updated from v{} to v{}", from_ver, updater::CURRENT_VERSION),
            NIIF_INFO,
        );
    }
}

fn on_options_post_update_ready(opts_hwnd: HWND) {
    unsafe {
        show_pending_update_toast(opts_hwnd);
    }
}

fn on_options_closed() {
    PENDING_UPDATE_TOAST.with(|c| *c.borrow_mut() = None);
    unsafe {
        let hwnd = main_hwnd();
        if hwnd != 0 {
            let cfg = get_config();
            let _ = apply_hotkey(hwnd, &cfg);
        }
    }
}

fn merge_options_cfg(old_cfg: &Config, mut incoming: Config) -> Config {
    // Options does not edit overlay/strip runtime fields; preserve live values.
    incoming.last_sel = old_cfg.last_sel;
    incoming.sheet_layout = old_cfg.sheet_layout;
    incoming.draw_color = old_cfg.draw_color;
    incoming.text_size = old_cfg.text_size;
    incoming.stroke_size = old_cfg.stroke_size;
    incoming.marker_size = old_cfg.marker_size;
    incoming.instruction_size = old_cfg.instruction_size;
    incoming.pending_update_from = old_cfg.pending_update_from.clone();
    incoming
}

fn on_options_applied(incoming_cfg: Config, autostart: bool) {
    unsafe {
        let hwnd = main_hwnd();
        let old_cfg = get_config();
        let mut new_cfg = merge_options_cfg(&old_cfg, incoming_cfg);
        let prio_changed = old_cfg.prioritize_screenshot != new_cfg.prioritize_screenshot;
        set_autostart(autostart, new_cfg.prioritize_screenshot);
        HK_PRIORITIZE.store(new_cfg.prioritize_screenshot, Ordering::Relaxed);

        let hk_changed = old_cfg.hotkey_enabled != new_cfg.hotkey_enabled
            || old_cfg.hotkey_mods != new_cfg.hotkey_mods
            || old_cfg.hotkey_vk != new_cfg.hotkey_vk
            || old_cfg.multi_hotkey_enabled != new_cfg.multi_hotkey_enabled
            || old_cfg.multi_hotkey_mods != new_cfg.multi_hotkey_mods
            || old_cfg.multi_hotkey_vk != new_cfg.multi_hotkey_vk
            || old_cfg.scroll_hotkey_enabled != new_cfg.scroll_hotkey_enabled
            || old_cfg.scroll_hotkey_mods != new_cfg.scroll_hotkey_mods
            || old_cfg.scroll_hotkey_vk != new_cfg.scroll_hotkey_vk;

        if hk_changed {
            let (cap_ok, multi_ok, scroll_ok) = apply_hotkey(hwnd, &new_cfg);
            if !cap_ok || !multi_ok || !scroll_ok {
                let conflict_name = if !cap_ok {
                    format_hotkey(new_cfg.hotkey_mods, new_cfg.hotkey_vk)
                } else if !multi_ok {
                    format_hotkey(new_cfg.multi_hotkey_mods, new_cfg.multi_hotkey_vk)
                } else {
                    format_hotkey(new_cfg.scroll_hotkey_mods, new_cfg.scroll_hotkey_vk)
                };
                if !cap_ok {
                    new_cfg.hotkey_enabled = old_cfg.hotkey_enabled;
                    new_cfg.hotkey_mods = old_cfg.hotkey_mods;
                    new_cfg.hotkey_vk = old_cfg.hotkey_vk;
                }
                if !multi_ok {
                    new_cfg.multi_hotkey_enabled = old_cfg.multi_hotkey_enabled;
                    new_cfg.multi_hotkey_mods = old_cfg.multi_hotkey_mods;
                    new_cfg.multi_hotkey_vk = old_cfg.multi_hotkey_vk;
                }
                if !scroll_ok {
                    new_cfg.scroll_hotkey_enabled = old_cfg.scroll_hotkey_enabled;
                    new_cfg.scroll_hotkey_mods = old_cfg.scroll_hotkey_mods;
                    new_cfg.scroll_hotkey_vk = old_cfg.scroll_hotkey_vk;
                }
                let _ = apply_hotkey(hwnd, &new_cfg);
                notify_balloon_raw(
                    "Cishot hotkey conflict".into(),
                    format!(
                        "{} is already in use or conflicts with another global shortcut. Previous hotkey kept.",
                        conflict_name
                    ),
                    NIIF_WARNING,
                );
            }
        }

        let need_elevate = prio_changed && new_cfg.prioritize_screenshot && !is_process_elevated();
        let dropped_prio = prio_changed && !new_cfg.prioritize_screenshot && is_process_elevated();

        persist_config(&new_cfg);
        update_tray_tip(&new_cfg);
        set_config(new_cfg);

        if need_elevate {
            let verb = wide("runas");
            let file = wide(&exe_path());
            let args = wide("--no-elevate --restart");
            let rc = ShellExecuteW(0, verb.as_ptr(), file.as_ptr(), args.as_ptr(), ptr::null(), SW_SHOW);
            if rc > 32 {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            } else {
                notify_balloon_raw(
                    "Cishot restart needed".into(),
                    "Prioritize screenshot saved. Restart Cishot as administrator to cover Task Manager.".into(),
                    NIIF_WARNING,
                );
            }
        } else if dropped_prio {
            notify_balloon_raw(
                "Prioritize screenshot off".into(),
                "Elevated startup removed. Restart Cishot to drop administrator access.".into(),
                NIIF_INFO,
            );
        }
    }
}

unsafe fn start_scroll(hwnd: HWND) {
    if overlay::is_overlay_open() || scroll::is_scroll_active() {
        return;
    }
    strip::hide_strip();
    suspend_register_hotkeys(hwnd);
    scroll::start_scroll_picker(app_hinst(), hwnd, on_scroll_cancelled);
}

unsafe fn start_capture(hwnd: HWND, multi_mode: bool) {
    if overlay::is_overlay_open() || scroll::is_scroll_active() {
        return;
    }
    strip::hide_strip();
    // Suspend RegisterHotKey so toolbar shortcuts sharing a combo with a global hotkey
    // (e.g. Ctrl+D) still reach the overlay's WM_KEYDOWN instead of being swallowed by WM_HOTKEY.
    suspend_register_hotkeys(hwnd);
    let cfg = get_config();
    let opts = CaptureOptions {
        capture_cursor: cfg.capture_cursor,
        initial_sel: if cfg.keep_selection { cfg.last_sel } else { None },
        save_format: cfg.save_format,
        jpeg_quality: 100,
        save_dir: cfg.save_dir.clone(),
        draw_color: cfg.draw_color,
        text_size: cfg.text_size,
        stroke_size: cfg.stroke_size,
        marker_size: cfg.marker_size,
        instruction_size: cfg.instruction_size,
        set_count: strip::snapshot_count(),
        multi_mode,
        toolbar_shortcuts: cfg.toolbar_shortcuts.clone(),
        on_selection_saved,
        on_color_changed,
        on_text_size_changed,
        on_stroke_size_changed,
        on_marker_size_changed,
        on_instruction_size_changed,
        on_add_to_set,
        on_overlay_closed,
    };
    overlay::start_capture_overlay(app_hinst(), hwnd, opts, notify_balloon);
    if !overlay::is_overlay_open() {
        let _ = apply_hotkey(hwnd, &cfg);
    }
}

unsafe fn open_options_dialog(hwnd: HWND, post_update_fade: bool) -> HWND {
    let cfg = get_config();
    if !cfg.prioritize_screenshot {
        // Suspend global hotkeys while Options is open when priority mode is off
        suspend_register_hotkeys(hwnd);
        let prev_hook = kb_hook();
        if prev_hook != 0 {
            UnhookWindowsHookEx(prev_hook);
            set_kb_hook(0);
        }
    }
    options::show_options_dialog(
        app_hinst(),
        hwnd,
        cfg,
        autostart_enabled(),
        post_update_fade,
        options::OptionsCallbacks {
            on_apply: on_options_applied,
            on_recording_changed,
            on_install_update,
            on_fade_in_done: post_update_fade.then_some(on_options_post_update_ready),
            on_close: on_options_closed,
        },
    )
}

unsafe fn show_tray_menu(hwnd: HWND) {
    let menu = CreatePopupMenu();
    if menu == 0 {
        return;
    }

    let cfg = get_config();
    let cap_label = if cfg.hotkey_enabled {
        format!("Take screenshot\t{}", format_hotkey(cfg.hotkey_mods, cfg.hotkey_vk))
    } else {
        "Take screenshot".into()
    };

    let multi_label = if cfg.multi_hotkey_enabled && cfg.multi_hotkey_vk > 0 {
        format!("Multi-screenshot\t{}", format_hotkey(cfg.multi_hotkey_mods, cfg.multi_hotkey_vk))
    } else {
        "Multi-screenshot".into()
    };

    let scroll_label = if cfg.scroll_hotkey_enabled && cfg.scroll_hotkey_vk > 0 {
        format!("Long screenshot\t{}", format_hotkey(cfg.scroll_hotkey_mods, cfg.scroll_hotkey_vk))
    } else {
        "Long screenshot".into()
    };

    AppendMenuW(menu, MF_STRING, IDM_CAPTURE, wide(&cap_label).as_ptr());
    AppendMenuW(menu, MF_STRING, IDM_MULTI_CAPTURE, wide(&multi_label).as_ptr());
    AppendMenuW(menu, MF_STRING, IDM_SCROLL_CAPTURE, wide(&scroll_label).as_ptr());
    SetMenuDefaultItem(menu, IDM_CAPTURE as u32, 0);
    let set_count = strip::snapshot_count();
    if set_count > 0 {
        let lbl = format!("Show screenshot set ({})", set_count);
        AppendMenuW(menu, MF_STRING, IDM_SHOW_SET, wide(&lbl).as_ptr());
    }
    AppendMenuW(menu, MF_STRING, IDM_OPTIONS, wide("Options...").as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    AppendMenuW(menu, MF_STRING, IDM_EXIT, wide("Exit").as_ptr());

    let mut pt = POINT::default();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
        pt.x,
        pt.y,
        0,
        hwnd,
        ptr::null(),
    );
    DestroyMenu(menu);

    match cmd as usize {
        IDM_CAPTURE => {
            PostMessageW(hwnd, WM_APP_CAPTURE, 0, 0);
        }
        IDM_MULTI_CAPTURE => {
            PostMessageW(hwnd, WM_APP_CAPTURE, 1, 0);
        }
        IDM_SCROLL_CAPTURE => {
            PostMessageW(hwnd, WM_APP_CAPTURE, 2, 0);
        }
        IDM_SHOW_SET => {
            strip::show_if_nonempty();
        }
        IDM_OPTIONS => {
            let _ = open_options_dialog(hwnd, false);
        }
        IDM_EXIT => {
            PostMessageW(hwnd, WM_CLOSE, 0, 0);
        }
        _ => {}
    }
}

unsafe extern "system" fn main_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => {
            if !options::is_recording_hotkey() && !overlay::is_overlay_open() && !scroll::is_scroll_active() {
                if wparam as i32 == HOTKEY_ID {
                    start_capture(hwnd, false);
                } else if wparam as i32 == MULTI_HOTKEY_ID {
                    start_capture(hwnd, true);
                } else if wparam as i32 == SCROLL_HOTKEY_ID {
                    start_scroll(hwnd);
                }
            }
            0
        }
        WM_APP_CAPTURE => {
            if wparam == 2 {
                start_scroll(hwnd);
            } else {
                start_capture(hwnd, wparam != 0);
            }
            0
        }
        WM_APP_SCROLL_STATUS => {
            scroll::update_status_bar(wparam as i32, lparam as u32);
            0
        }
        WM_APP_SCROLL_DONE => {
            scroll::finish_session_ui();
            let cfg = get_config();
            let _ = apply_hotkey(hwnd, &cfg);
            if let Some(res) = scroll::take_finished_payload() {
                match res {
                    Ok(payload) => {
                        let (w, h) = (payload.width, payload.height);
                        let capped = scroll::last_capture_capped();
                        strip::add_snapshot(payload);
                        let body = if capped {
                            format!("Added {}×{} px lossless capture to Shot set (reached safety limit)", w, h)
                        } else {
                            format!("Added {}×{} px lossless capture to Shot set", w, h)
                        };
                        notify_balloon(
                            "Cishot long screenshot".into(),
                            body,
                            NIIF_INFO,
                        );
                    }
                    Err(e) if e != "Cancelled" => {
                        strip::show_if_nonempty();
                        notify_balloon_raw("Cishot long screenshot failed".into(), e, NIIF_WARNING);
                    }
                    Err(_) => {
                        strip::show_if_nonempty();
                    }
                }
            }
            0
        }
        WM_TRAYICON => {
            let ev = (lparam & 0xFFFF) as u32;
            if ev == WM_LBUTTONUP {
                PostMessageW(hwnd, WM_APP_CAPTURE, 0, 0);
            } else if ev == WM_RBUTTONUP {
                show_tray_menu(hwnd);
            }
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            scroll::finish_session_ui();
            strip::destroy_strip();
            preview::close_preview();
            suspend_register_hotkeys(hwnd);
            let prev_hook = kb_hook();
            if prev_hook != 0 {
                UnhookWindowsHookEx(prev_hook);
                set_kb_hook(0);
            }
            remove_tray_icon(hwnd);
            let icon = tray_icon();
            if icon != 0 {
                DestroyIcon(icon);
                set_tray_icon(0);
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn run_selftest(owner_hwnd: HWND) -> Result<String, String> {
    use crate::capture::{
        encode_bgra_to_png_hglobal, save_bgra_to_file_with_quality, Annotation, DesktopCapture,
    };
    use crate::clipboard::copy_bgra_reliable;

    let cap = DesktopCapture::capture_virtual_screen(true)?;
    let mut lines = vec![format!(
        "CAPTURE OK (cursor=true): vx={} vy={} size={}x{} bytes={}",
        cap.vx,
        cap.vy,
        cap.width,
        cap.height,
        cap.pixels.len()
    )];

    let cw = cap.width.min(320);
    let ch = cap.height.min(200);
    let sel = RECT::new(0, 0, cw, ch);
    let anns = vec![
        Annotation::Pen {
            points: vec![(10.0, 10.0), (40.0, 30.0), (70.0, 20.0)],
            color: 0xFFFF_3B30,
            width: 6.0,
        },
        Annotation::Marker {
            points: vec![(20.0, 52.0), (140.0, 52.0)],
            color: 0xFFFF_CC00,
            width: 28.0,
        },
        Annotation::Line {
            start: (10.0, 88.0),
            end: (120.0, 116.0),
            color: 0xFF34_C759,
            width: 6.0,
        },
        Annotation::Arrow {
            start: (130.0, 24.0),
            end: (265.0, 92.0),
            color: 0xFF00_7AFF,
            width: 6.0,
        },
        Annotation::Rect {
            start: (150.0, 114.0),
            end: (292.0, 184.0),
            color: 0xFFAF_52DE,
            width: 6.0,
        },
        Annotation::Text {
            pos: (20.0, 130.0),
            text: "Cishot OK".into(),
            color: 0xFFFF_FFFF,
            size: 28.0,
        },
    ];

    let (bgra, w, h) = cap.compose_region(sel, &anns)?;
    lines.push(format!("COMPOSE OK: {}x{} bytes={}", w, h, bgra.len()));

    unsafe {
        let h_png = encode_bgra_to_png_hglobal(&bgra, w, h)?;
        let sz = GlobalSize(h_png);
        let p = GlobalLock(h_png) as *const u8;
        if p.is_null() || sz < 8 {
            if !p.is_null() {
                GlobalUnlock(h_png);
            }
            GlobalFree(h_png);
            return Err(format!("PNG HGLOBAL invalid: size={}", sz));
        }
        let magic = std::slice::from_raw_parts(p, 8);
        let valid_png = magic == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        GlobalUnlock(h_png);
        GlobalFree(h_png);
        if !valid_png {
            return Err("PNG stream magic header mismatch".into());
        }
        lines.push(format!("PNG_STREAM OK: bytes={} magic=PNG", sz));
    }

    let png_path = std::env::temp_dir().join("cishot_selftest.png");
    let png_str = png_path.to_string_lossy().to_string();
    save_bgra_to_file_with_quality(&bgra, w, h, &png_str, 100)?;
    let png_bytes = fs::read(&png_path).map_err(|e| format!("read saved png failed: {}", e))?;
    if png_bytes.len() < 8 || &png_bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return Err("Saved PNG header invalid".into());
    }
    lines.push(format!("SAVE_PNG OK: {} bytes={}", png_str, png_bytes.len()));

    let jpg_low_path = std::env::temp_dir().join("cishot_selftest_q20.jpg");
    let jpg_high_path = std::env::temp_dir().join("cishot_selftest_q95.jpg");
    save_bgra_to_file_with_quality(&bgra, w, h, &jpg_low_path.to_string_lossy(), 20)?;
    save_bgra_to_file_with_quality(&bgra, w, h, &jpg_high_path.to_string_lossy(), 95)?;
    let low_bytes = fs::read(&jpg_low_path).map_err(|e| format!("read jpg q20 failed: {}", e))?;
    let high_bytes = fs::read(&jpg_high_path).map_err(|e| format!("read jpg q95 failed: {}", e))?;
    if low_bytes.len() < 3 || &low_bytes[..2] != b"\xFF\xD8" {
        return Err("Saved JPEG q20 header invalid".into());
    }
    if high_bytes.len() < 3 || &high_bytes[..2] != b"\xFF\xD8" {
        return Err("Saved JPEG q95 header invalid".into());
    }
    if high_bytes.len() <= low_bytes.len() {
        return Err(format!(
            "JPEG quality param did not affect size: q20={} q95={}",
            low_bytes.len(),
            high_bytes.len()
        ));
    }
    lines.push(format!(
        "SAVE_JPEG_QUALITY OK: q20={}B q95={}B",
        low_bytes.len(),
        high_bytes.len()
    ));

    let rep = copy_bgra_reliable(owner_hwnd, &bgra, w, h)?;
    unsafe {
        let cf_png = RegisterClipboardFormatW(wide("PNG").as_ptr());
        let cf_hist = RegisterClipboardFormatW(wide("CanIncludeInClipboardHistory").as_ptr());
        let has_dib = IsClipboardFormatAvailable(CF_DIB) != 0;
        let has_png = cf_png != 0 && IsClipboardFormatAvailable(cf_png) != 0;
        let has_hist = cf_hist != 0 && IsClipboardFormatAvailable(cf_hist) != 0;
        let mut hist_val: Option<u32> = None;
        if has_hist && OpenClipboard(owner_hwnd) != 0 {
            let hmem = GetClipboardData(cf_hist);
            if hmem != 0 && GlobalSize(hmem) >= 4 {
                let p = GlobalLock(hmem) as *const u8;
                if !p.is_null() {
                    let b = std::slice::from_raw_parts(p, 4);
                    hist_val = Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
                    GlobalUnlock(hmem);
                }
            }
            CloseClipboard();
        }
        if !has_dib || !has_png || !has_hist || hist_val != Some(1) {
            return Err(format!(
                "Clipboard readback missing format: has_dib={} has_png={} has_hist={} hist_val={:?}",
                has_dib, has_png, has_hist, hist_val
            ));
        }
        lines.push(format!(
            "CLIPBOARD OK: attempts={} wrote_dib={} wrote_png={} history_opt_in={} png={}B seq={}->{} avail_dib={} avail_png={} avail_hist={} hist_val=1",
            rep.attempts, rep.wrote_dib, rep.wrote_png, rep.history_opt_in, rep.png_bytes, rep.seq_before, rep.seq_after, has_dib, has_png, has_hist
        ));
    }

    {
        let pw = 680i32;
        let ph = 320i32;
        let mut preview_bgra = vec![0u8; (pw * ph * 4) as usize];
        for y in 0..ph {
            for x in 0..pw {
                let idx = ((y * pw + x) * 4) as usize;
                let checker = ((x / 20) + (y / 20)) % 2 == 0;
                let base: u8 = if y < ph / 2 {
                    if checker { 236 } else { 218 }
                } else if checker {
                    44
                } else {
                    62
                };
                preview_bgra[idx] = base;
                preview_bgra[idx + 1] = base;
                preview_bgra[idx + 2] = base;
                preview_bgra[idx + 3] = 255;
            }
        }
        unsafe {
            let mut bmp: *mut GpBitmap = ptr::null_mut();
            if GdipCreateBitmapFromScan0(
                pw,
                ph,
                pw * 4,
                PixelFormat32bppARGB,
                preview_bgra.as_mut_ptr(),
                &mut bmp,
            ) == 0
                && !bmp.is_null()
            {
                let mut g: *mut GpGraphics = ptr::null_mut();
                if GdipGetImageGraphicsContext(bmp, &mut g) == 0 && !g.is_null() {
                    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
                    GdipSetTextRenderingHint(g, TextRenderingHintAntiAlias);
                    let drawn_rc = crate::capture::draw_text_pill(g, (28.0, 24.0), "Outlined text", 0xFFFF_3B30, 28.0, None);
                    let measured_rc = crate::capture::measure_text_pill_rect(g, (28.0, 24.0), "Outlined text", 28.0);
                    let diff = (drawn_rc.0 - measured_rc.0).abs()
                        + (drawn_rc.1 - measured_rc.1).abs()
                        + (drawn_rc.2 - measured_rc.2).abs()
                        + (drawn_rc.3 - measured_rc.3).abs();
                    if diff > 0.01 {
                        return Err(format!("TEXT_BOUNDS_MISMATCH: drawn={:?} measured={:?}", drawn_rc, measured_rc));
                    }
                    lines.push(format!("TEXT_BOUNDS_MATCH OK: {:?}", measured_rc));
                    let caret_start = Some(crate::capture::TextEdit { cursor_byte: Some(0), show_caret: true });
                    let caret_end = Some(crate::capture::TextEdit { cursor_byte: Some(21), show_caret: true });
                    crate::capture::draw_text_pill(g, (28.0, 92.0), "Black ink outline", 0xFF1C_1C1E, 24.0, None);
                    crate::capture::draw_text_pill(g, (380.0, 24.0), "", 0xFFFF_3B30, 28.0, caret_start);
                    crate::capture::draw_text_pill(g, (28.0, 180.0), "", 0xFFFF_CC00, 28.0, caret_start);
                    crate::capture::draw_text_pill(g, (290.0, 180.0), "Line 1\nLine 2 editing", 0xFF32_ADE6, 26.0, caret_end);
                    let arrow_demo = [
                        Annotation::Arrow { start: (500.0, 196.0), end: (648.0, 248.0), color: 0xFF00_7AFF, width: 6.0 },
                        Annotation::Rect { start: (500.0, 262.0), end: (640.0, 304.0), color: 0xFF34_C759, width: 6.0 },
                    ];
                    crate::capture::render_annotations(g, &arrow_demo, 0.0, 0.0);
                    GdipDeleteGraphics(g);
                }
                GdipDisposeImage(bmp);
            }
        }
        let prev_path = std::env::temp_dir().join("cishot_text_preview.png");
        save_bgra_to_file_with_quality(&preview_bgra, pw, ph, &prev_path.to_string_lossy(), 100)?;
        lines.push(format!("TEXT_PREVIEW OK: {}", prev_path.to_string_lossy()));
    }

    {
        let pw = 860i32;
        let ph = 280i32;
        let mut tt_bgra = vec![0u8; (pw * ph * 4) as usize];
        for y in 0..ph {
            for x in 0..pw {
                let idx = ((y * pw + x) * 4) as usize;
                let base: u8 = if y < ph / 2 { 242 } else { 36 };
                tt_bgra[idx] = base;
                tt_bgra[idx + 1] = base;
                tt_bgra[idx + 2] = base;
                tt_bgra[idx + 3] = 255;
            }
        }
        unsafe {
            let mut bmp: *mut GpBitmap = ptr::null_mut();
            if GdipCreateBitmapFromScan0(
                pw,
                ph,
                pw * 4,
                PixelFormat32bppARGB,
                tt_bgra.as_mut_ptr(),
                &mut bmp,
            ) == 0
                && !bmp.is_null()
            {
                let mut g: *mut GpGraphics = ptr::null_mut();
                if GdipGetImageGraphicsContext(bmp, &mut g) == 0 && !g.is_null() {
                    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
                    let (fam, font) = crate::capture::create_geist_font(17.0, true);
                    let mut key_font: *mut GpFont = ptr::null_mut();
                    if !fam.is_null() {
                        let _ = GdipCreateFont(fam, 14.0, FontStyleBold, UnitPixel, &mut key_font);
                    }
                    let fmt = crate::capture::create_typographic_format();
                    if !fmt.is_null() {
                        GdipSetStringFormatAlign(fmt, StringAlignmentCenter);
                        GdipSetStringFormatLineAlign(fmt, StringAlignmentCenter);
                    }
                    let kv = |items: &[&str]| items.iter().map(|v| (*v).to_string()).collect();
                    let row_a = [
                        crate::overlay::TooltipSpec { label: "Copy", keys: kv(&["Ctrl", "C"]), swatch: None },
                        crate::overlay::TooltipSpec { label: "Save", keys: kv(&["Ctrl", "S"]), swatch: None },
                        crate::overlay::TooltipSpec { label: "Close", keys: kv(&["Esc"]), swatch: None },
                        crate::overlay::TooltipSpec { label: "Undo", keys: kv(&["Ctrl", "Z"]), swatch: None },
                        crate::overlay::TooltipSpec { label: "Rectangle", keys: Vec::new(), swatch: None },
                    ];
                    let row_b = [
                        crate::overlay::TooltipSpec { label: "Decrease size", keys: kv(&["Ctrl", "−"]), swatch: None },
                        crate::overlay::TooltipSpec { label: "Increase size", keys: kv(&["Ctrl", "+"]), swatch: None },
                        crate::overlay::TooltipSpec { label: "Color", keys: Vec::new(), swatch: Some(0xFFFF_3B30) },
                        crate::overlay::TooltipSpec { label: "White", keys: Vec::new(), swatch: Some(0xFFFF_FFFF) },
                    ];
                    let tt_fonts = crate::overlay::TooltipFonts { label: font, key: key_font, fmt };
                    let draw_row = |specs: &[crate::overlay::TooltipSpec], y: i32, hint: i32| {
                        let mut x = 24;
                        for spec in specs {
                            let (tw, th) = crate::overlay::measure_tooltip_on_graphics(g, font, key_font, fmt, spec, hint);
                            crate::overlay::draw_tooltip_pill(g, tt_fonts, RECT::new(x, y, x + tw, y + th), spec, 1.0, hint);
                            x += tw + 16;
                        }
                    };
                    draw_row(&row_a, 24, TextRenderingHintAntiAliasGridFit);
                    draw_row(&row_b, 80, TextRenderingHintAntiAliasGridFit);
                    draw_row(&row_a, 164, TextRenderingHintAntiAliasGridFit);
                    draw_row(&row_b, 220, TextRenderingHintAntiAliasGridFit);
                    if !fmt.is_null() { GdipDeleteStringFormat(fmt); }
                    if !key_font.is_null() { GdipDeleteFont(key_font); }
                    if !font.is_null() { GdipDeleteFont(font); }
                    if !fam.is_null() { GdipDeleteFontFamily(fam); }
                    GdipDeleteGraphics(g);
                }
                GdipDisposeImage(bmp);
            }
        }
        let tt_path = std::env::temp_dir().join("cishot_tooltip_preview.png");
        save_bgra_to_file_with_quality(&tt_bgra, pw, ph, &tt_path.to_string_lossy(), 100)?;
        lines.push(format!("TOOLTIP_PREVIEW OK: {}", tt_path.to_string_lossy()));
    }

    {
        let preview_cfg = Config {
            show_notifications: true,
            keep_selection: false,
            capture_cursor: false,
            prioritize_screenshot: false,
            hotkey_enabled: true,
            hotkey_mods: 0,
            hotkey_vk: VK_F1,
            save_format: config::SaveFormat::Png,
            save_dir: r"C:\Users\User\Pictures\Cishot".into(),
            ..Default::default()
        };
        let opt_path = std::env::temp_dir().join("cishot_options_preview.png");
        options::render_options_preview(&opt_path.to_string_lossy(), &preview_cfg, true, false, false, 1.25)?;
        lines.push(format!("OPTIONS_PREVIEW OK: {}", opt_path.to_string_lossy()));
        let opt_info_path = std::env::temp_dir().join("cishot_options_info_preview.png");
        options::render_options_preview(&opt_info_path.to_string_lossy(), &preview_cfg, true, true, false, 1.25)?;
        lines.push(format!("OPTIONS_INFO_PREVIEW OK: {}", opt_info_path.to_string_lossy()));
        let opt_upd_path = std::env::temp_dir().join("cishot_options_update_preview.png");
        options::render_options_update_preview(&opt_upd_path.to_string_lossy(), &preview_cfg, 1.25)?;
        lines.push(format!("OPTIONS_UPDATE_PREVIEW OK: {}", opt_upd_path.to_string_lossy()));
        let opt_updated_path = std::env::temp_dir().join("cishot_options_updated_preview.png");
        options::render_options_updated_preview(&opt_updated_path.to_string_lossy(), &preview_cfg, "0.2.4", updater::CURRENT_VERSION, 1.25)?;
        lines.push(format!("OPTIONS_UPDATED_PREVIEW OK: {}", opt_updated_path.to_string_lossy()));
        let mut sc_cfg = preview_cfg.clone();
        sc_cfg.multi_hotkey_enabled = true;
        sc_cfg.multi_hotkey_mods = MOD_CONTROL | MOD_SHIFT;
        sc_cfg.multi_hotkey_vk = 'D' as u32;
        sc_cfg.scroll_hotkey_enabled = true;
        sc_cfg.scroll_hotkey_mods = MOD_CONTROL | MOD_ALT;
        sc_cfg.scroll_hotkey_vk = 'S' as u32;
        sc_cfg.toolbar_shortcuts.set(
            config::ToolbarAction::Rect,
            Some(config::Hotkey::new(MOD_CONTROL, 'D' as u32)),
        );
        sc_cfg.toolbar_shortcuts.set(
            config::ToolbarAction::AddToSet,
            Some(config::Hotkey::new(MOD_CONTROL | MOD_SHIFT, 'M' as u32)),
        );
        let opt_sc_path = std::env::temp_dir().join("cishot_options_shortcuts_preview.png");
        options::render_options_shortcuts_preview(&opt_sc_path.to_string_lossy(), &sc_cfg, 1.25)?;
        lines.push(format!("OPTIONS_SHORTCUTS_PREVIEW OK: {}", opt_sc_path.to_string_lossy()));
        let scroll_bar_path = std::env::temp_dir().join("cishot_scroll_bar_preview.png");
        scroll::render_scroll_bar_preview(&scroll_bar_path.to_string_lossy())?;
        lines.push(format!("SCROLL_BAR_PREVIEW OK: {}", scroll_bar_path.to_string_lossy()));
        let tb_path = std::env::temp_dir().join("cishot_toolbar_preview.png");
        overlay::render_toolbar_preview(&tb_path.to_string_lossy())?;
        lines.push(format!("TOOLBAR_PREVIEW OK: {}", tb_path.to_string_lossy()));
        let strip_path = std::env::temp_dir().join("cishot_strip_preview.png");
        strip::render_strip_preview(&strip_path.to_string_lossy())?;
        lines.push(format!("STRIP_PREVIEW OK: {}", strip_path.to_string_lossy()));
        let prev_mock_path = std::env::temp_dir().join("cishot_preview_mock.png");
        preview::render_preview_mock(&prev_mock_path.to_string_lossy())?;
        lines.push(format!("PREVIEW_MOCK OK: {}", prev_mock_path.to_string_lossy()));
        let inst_path = std::env::temp_dir().join("cishot_instruction_preview.png");
        overlay::render_instruction_handle_preview(&inst_path.to_string_lossy())?;
        lines.push(format!("INSTRUCTION_PREVIEW OK: {}", inst_path.to_string_lossy()));
        let toast_path = std::env::temp_dir().join("cishot_update_toast_preview.png");
        toast::render_toast_preview(&toast_path.to_string_lossy(), "0.2.4", updater::CURRENT_VERSION)?;
        lines.push(format!("UPDATE_TOAST_PREVIEW OK: {}", toast_path.to_string_lossy()));
        let live_toast = toast::verify_live_toast(app_hinst(), owner_hwnd, "0.2.4", updater::CURRENT_VERSION)?;
        lines.push(format!("UPDATE_TOAST_LIVE OK: {}", live_toast));
        let fade_ok = options::verify_layered_fade(app_hinst())?;
        lines.push(format!("OPTIONS_FADE_PROBE OK: {}", fade_ok));
    }

    lines.push(format!(
        "HOTKEY_FORMAT OK: F1='{}' CSS='{}'",
        format_hotkey(0, VK_F1),
        format_hotkey(MOD_CONTROL | MOD_SHIFT, VK_S)
    ));

    Ok(lines.join("\n"))
}

fn main() {
    let selftest = std::env::args().any(|a| a == "--selftest");
    let no_elevate = std::env::args().any(|a| a == "--no-elevate");
    let restart = std::env::args().any(|a| a == "--restart");
    let first_run = !selftest && !config::has_existing_config();
    let cfg = if selftest { Config::default() } else { load_config() };
    unsafe {
        // Self-elevate only when "Prioritize screenshot" is enabled
        if !selftest && !no_elevate && cfg.prioritize_screenshot && !is_process_elevated() {
            let verb = wide("runas");
            let file = wide(&exe_path());
            let args = wide("--no-elevate");
            let rc = ShellExecuteW(0, verb.as_ptr(), file.as_ptr(), args.as_ptr(), ptr::null(), SW_SHOW);
            if rc > 32 {
                return;
            }
        }

        // Per-Monitor DPI Awareness V2 for crisp 1:1 pixels across mixed-DPI 3-monitor setups
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

        // Initialize STA COM for GetSaveFileNameW shell dialog and OLE/clipboard interop
        let hr_com = CoInitializeEx(ptr::null_mut(), COINIT_APARTMENTTHREADED);
        let com_init_ok = hr_com == 0 || hr_com == 1;

        // Single-instance guard (skip during --selftest; wait briefly on --restart)
        if !selftest {
            let mutex_name = wide("Local\\CishotSingleInstance");
            let mut m = 0;
            let attempts = if restart { 30 } else { 1 };
            for i in 0..attempts {
                m = CreateMutexW(ptr::null(), 1, mutex_name.as_ptr());
                if GetLastError() != ERROR_ALREADY_EXISTS {
                    break;
                }
                if m != 0 {
                    CloseHandle(m);
                    m = 0;
                }
                if i + 1 < attempts {
                    Sleep(100);
                }
            }
            if m == 0 {
                if com_init_ok {
                    CoUninitialize();
                }
                return;
            }
            INSTANCE_MUTEX.with(|c| c.set(m));
        }

        let gdi_in = GdiplusStartupInput {
            GdiplusVersion: 1,
            DebugEventCallback: ptr::null(),
            SuppressBackgroundThread: 0,
            SuppressExternalCodecs: 0,
        };
        let mut gdi_token: usize = 0;
        if GdiplusStartup(&mut gdi_token, &gdi_in, ptr::null_mut()) != 0 {
            if com_init_ok {
                CoUninitialize();
            }
            return;
        }

        let hinst = GetModuleHandleW(ptr::null());
        set_app_hinst(hinst);

        let cname = wide(MAIN_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: main_proc,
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
        overlay::register_overlay_class(hinst);
        options::register_options_class(hinst);
        scroll::register_scroll_classes(hinst);
        strip::register_strip_class(hinst);
        preview::register_preview_class(hinst);
        toast::register_toast_class(hinst);

        let title = wide("Cishot");
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            cname.as_ptr(),
            title.as_ptr(),
            WS_POPUP,
            0, 0, 0, 0,
            0, 0, hinst, ptr::null_mut(),
        );
        if hwnd == 0 {
            GdiplusShutdown(gdi_token);
            if com_init_ok {
                CoUninitialize();
            }
            return;
        }
        set_main_hwnd(hwnd);
        if !selftest {
            session::cleanup_stale_sessions();
            strip::init_strip(
                hinst,
                cfg.sheet_layout,
                strip::StripCallbacks {
                    owner_hwnd: hwnd,
                    on_new_capture: on_strip_new_capture,
                    get_save_cfg,
                    get_auto_close: get_auto_close_shot_set,
                    on_layout_changed: on_sheet_layout_changed,
                    on_notify: notify_balloon,
                },
            );
        }

        if selftest {
            let log_path = std::env::temp_dir().join("cishot_selftest.log");
            let code = match run_selftest(hwnd) {
                Ok(report) => {
                    let _ = fs::write(&log_path, format!("PASS\n{}\n", report));
                    0
                }
                Err(e) => {
                    let _ = fs::write(&log_path, format!("FAIL\n{}\n", e));
                    1
                }
            };
            DestroyWindow(hwnd);
            capture::shutdown_fonts();
            GdiplusShutdown(gdi_token);
            if com_init_ok {
                CoUninitialize();
            }
            std::process::exit(code);
        }

        // Upgrade legacy HKCU\...\Run autostart entry when Prioritize screenshot is enabled
        if cfg.prioritize_screenshot && is_process_elevated() && run_key_enabled() && !schtask_exists() {
            set_autostart(true, true);
        }

        set_config(cfg.clone());
        let mut icon = options::create_app_icon(32);
        if icon == 0 {
            icon = create_tray_icon();
        }
        set_tray_icon(icon);
        add_tray_icon(hwnd, icon, &cfg);

        let post_update_from = cfg
            .pending_update_from
            .clone()
            .filter(|v| !v.is_empty() && v != updater::CURRENT_VERSION);

        if cfg.hotkey_enabled
            || (cfg.multi_hotkey_enabled && cfg.multi_hotkey_vk > 0)
            || (cfg.scroll_hotkey_enabled && cfg.scroll_hotkey_vk > 0)
        {
            let (cap_ok, multi_ok, scroll_ok) = apply_hotkey(hwnd, &cfg);
            if !cap_ok {
                let hk_name = format_hotkey(cfg.hotkey_mods, cfg.hotkey_vk);
                notify_balloon_raw(
                    "Cishot hotkey conflict".into(),
                    format!("{} is busy (e.g. Lightshot/Snipaste). Open Tray > Options... to pick another hotkey.", hk_name),
                    NIIF_WARNING,
                );
            } else if !multi_ok {
                let hk_name = format_hotkey(cfg.multi_hotkey_mods, cfg.multi_hotkey_vk);
                notify_balloon_raw(
                    "Cishot multi hotkey conflict".into(),
                    format!("{} is busy or matches another global hotkey. Open Tray > Options... to pick another.", hk_name),
                    NIIF_WARNING,
                );
            } else if !scroll_ok {
                let hk_name = format_hotkey(cfg.scroll_hotkey_mods, cfg.scroll_hotkey_vk);
                notify_balloon_raw(
                    "Cishot long screenshot hotkey conflict".into(),
                    format!("{} is busy or matches another global hotkey. Open Tray > Options... to pick another.", hk_name),
                    NIIF_WARNING,
                );
            } else if post_update_from.is_none() && !first_run && cfg.hotkey_enabled {
                let hk_name = format_hotkey(cfg.hotkey_mods, cfg.hotkey_vk);
                notify_balloon(
                    "Cishot ready".into(),
                    format!("Press {} to capture all monitors. Reliable DIB+PNG clipboard enabled.", hk_name),
                    NIIF_INFO,
                );
            }
        }

        if first_run {
            persist_config(&cfg);
        }

        if cfg.pending_update_from.is_some() {
            let mut cleared = get_config();
            cleared.pending_update_from = None;
            persist_config(&cleared);
            set_config(cleared);
        }

        if first_run {
            let _ = open_options_dialog(hwnd, false);
        } else if let Some(from_ver) = post_update_from {
            PENDING_UPDATE_TOAST.with(|c| *c.borrow_mut() = Some(from_ver));
            let opts_hwnd = open_options_dialog(hwnd, true);
            if opts_hwnd == 0 {
                show_pending_update_toast(0);
            }
        }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        capture::shutdown_fonts();
        GdiplusShutdown(gdi_token);
        release_instance_mutex();
        if com_init_ok {
            CoUninitialize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_priority_rules_cover_options_recording_and_overlay() {
        // Fires even when Options window is open (recording=false)
        assert!(hotkey_should_capture(true, 0, VK_F1, false, false, VK_F1, 0));
        // Yields only while recording a new shortcut in Options
        assert!(!hotkey_should_capture(true, 0, VK_F1, true, false, VK_F1, 0));
        // Ignores while overlay is already open
        assert!(!hotkey_should_capture(true, 0, VK_F1, false, true, VK_F1, 0));
        // Requires exact modifiers
        assert!(!hotkey_should_capture(true, 0, VK_F1, false, false, VK_F1, MOD_CONTROL));
        // Disabled hotkey does not fire
        assert!(!hotkey_should_capture(false, 0, VK_F1, false, false, VK_F1, 0));
    }

    #[test]
    fn merge_options_cfg_preserves_live_runtime_fields() {
        let old = Config {
            last_sel: Some(RECT::new(10, 20, 300, 400)),
            sheet_layout: config::SheetLayout::Horizontal,
            draw_color: 0xFF00_7AFF,
            text_size: 40,
            stroke_size: 10,
            marker_size: 36,
            instruction_size: 52,
            pending_update_from: Some("0.2.4".into()),
            auto_close_shot_set: false,
            ..Default::default()
        };
        let incoming = Config {
            auto_close_shot_set: true,
            capture_cursor: true,
            last_sel: None,
            sheet_layout: config::SheetLayout::Auto,
            draw_color: 0xFFFF_3B30,
            text_size: 28,
            stroke_size: 6,
            marker_size: 28,
            instruction_size: 40,
            pending_update_from: None,
            ..Default::default()
        };
        let merged = merge_options_cfg(&old, incoming);
        assert!(merged.auto_close_shot_set);
        assert!(merged.capture_cursor);
        assert_eq!(merged.last_sel.map(|r| (r.left, r.top, r.right, r.bottom)), Some((10, 20, 300, 400)));
        assert_eq!(merged.sheet_layout, config::SheetLayout::Horizontal);
        assert_eq!(merged.draw_color, 0xFF00_7AFF);
        assert_eq!(merged.text_size, 40);
        assert_eq!(merged.stroke_size, 10);
        assert_eq!(merged.marker_size, 36);
        assert_eq!(merged.instruction_size, 52);
        assert_eq!(merged.pending_update_from.as_deref(), Some("0.2.4"));
    }
}
