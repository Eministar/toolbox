//! Alles, was direkt mit Windows redet: Textbausteine, Tastenkürzel, Zwischenablage.
use crate::data::{self, STORE};
use std::ptr::{null, null_mut};
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Fenster der Toolbox.
pub static WINDOW: AtomicIsize = AtomicIsize::new(0);

/// Die zuletzt getippten Zeichen und das Fenster, in dem getippt wurde.
static TYPED: Mutex<(String, isize)> = Mutex::new((String::new(), 0));

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

const TRAY_CLASS: &str = "ToolboxTray";
/// Nachricht vom Symbol neben der Uhr.
const WM_TRAY: u32 = WM_APP + 1;
/// Bitte eines zweiten Starts, das Fenster zu zeigen.
const WM_SHOW: u32 = WM_APP + 2;
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

pub fn icon_path() -> std::path::PathBuf {
    data::folder().join("toolbox.ico")
}

pub fn show() {
    let window = WINDOW.load(Ordering::Relaxed) as HWND;
    if !window.is_null() {
        unsafe {
            ShowWindow(window, if IsIconic(window) != 0 { SW_RESTORE } else { SW_SHOW });
            SetForegroundWindow(window);
        }
    }
}

pub fn is_visible() -> bool {
    let window = WINDOW.load(Ordering::Relaxed) as HWND;
    !window.is_null() && unsafe { IsWindowVisible(window) != 0 }
}

/// Schließen versteckt das Fenster nur, damit Textbausteine und Verlauf weiterlaufen.
/// Muss auf dem UI-Thread aufgerufen werden.
pub fn adopt_window(window: HWND, hidden: bool) {
    WINDOW.store(window as isize, Ordering::Relaxed);
    unsafe {
        SetWindowSubclass(window, Some(hide_on_close), 1, 0);
        if hidden {
            ShowWindow(window, SW_HIDE);
        }
    }
}

unsafe extern "system" fn hide_on_close(
    window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize,
) -> LRESULT {
    unsafe {
        if message == WM_CLOSE {
            ShowWindow(window, SW_HIDE);
            return 0;
        }
        DefSubclassProc(window, message, wparam, lparam)
    }
}

fn tray_data(window: HWND) -> NOTIFYICONDATAW {
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window;
    data.uID = 1;
    data
}

unsafe fn add_tray_icon(window: HWND) {
    let mut data = tray_data(window);
    data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    data.uCallbackMessage = WM_TRAY;
    let path = wide(&icon_path().to_string_lossy());
    unsafe {
        data.hIcon = LoadImageW(null_mut(), path.as_ptr(), IMAGE_ICON, 32, 32, LR_LOADFROMFILE);
        if data.hIcon.is_null() {
            data.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
        }
        for (slot, unit) in data.szTip.iter_mut().zip(wide("Toolbox")) {
            *slot = unit;
        }
        Shell_NotifyIconW(NIM_ADD, &data);
    }
}

pub fn remove_tray_icon() {
    let class = wide(TRAY_CLASS);
    unsafe {
        let window = FindWindowW(class.as_ptr(), null());
        if !window.is_null() {
            Shell_NotifyIconW(NIM_DELETE, &tray_data(window));
        }
    }
}

unsafe fn tray_menu(window: HWND) {
    unsafe {
        let menu = CreatePopupMenu();
        AppendMenuW(menu, MF_STRING, 1, wide("Öffnen").as_ptr());
        AppendMenuW(menu, MF_STRING, 2, wide("Beenden").as_ptr());
        let mut point = POINT { x: 0, y: 0 };
        GetCursorPos(&mut point);
        SetForegroundWindow(window);
        let choice = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            point.x, point.y, 0, window, null());
        DestroyMenu(menu);
        match choice {
            1 => show(),
            2 => {
                let _ = crate::recorder::stop();
                remove_tray_icon();
                std::process::exit(0);
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn tray(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        match message {
            WM_TRAY => match lparam as u32 {
                WM_LBUTTONUP => show(),
                WM_RBUTTONUP => tray_menu(window),
                _ => {}
            },
            WM_SHOW => show(),
            // Der Explorer wurde neu gestartet: Symbol wieder anlegen.
            m if m == TASKBAR_CREATED.load(Ordering::Relaxed) => add_tray_icon(window),
            _ => return DefWindowProcW(window, message, wparam, lparam),
        }
        0
    }
}

unsafe fn create_tray(module: HINSTANCE) {
    let class = wide(TRAY_CLASS);
    unsafe {
        TASKBAR_CREATED.store(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()), Ordering::Relaxed);
        let mut info: WNDCLASSW = std::mem::zeroed();
        info.lpfnWndProc = Some(tray);
        info.hInstance = module;
        info.lpszClassName = class.as_ptr();
        RegisterClassW(&info);
        let window = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0,
            null_mut(), null_mut(), module, null());
        add_tray_icon(window);
    }
}

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

pub fn autostart() -> bool {
    let (key, name) = (wide(RUN_KEY), wide("Toolbox"));
    unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ,
            null_mut(), null_mut(), null_mut()) == ERROR_SUCCESS
    }
}

pub fn set_autostart(on: bool) -> bool {
    let (key, name) = (wide(RUN_KEY), wide("Toolbox"));
    let result = if on {
        let Ok(exe) = std::env::current_exe() else { return false };
        let command = wide(&format!("\"{}\" --hidden", exe.display()));
        unsafe {
            RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ,
                command.as_ptr().cast(), (command.len() * 2) as u32)
        }
    } else {
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) }
    };
    result == ERROR_SUCCESS
}

/// `false`, wenn die Toolbox schon läuft; dann wird deren Fenster gezeigt.
pub fn first_instance() -> bool {
    let name = wide("Local\\ToolboxSingleInstance");
    // Der Mutex bleibt bis zum Prozessende offen.
    unsafe {
        CreateMutexW(null(), 0, name.as_ptr());
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return true;
        }
        let window = FindWindowW(wide(TRAY_CLASS).as_ptr(), null());
        if !window.is_null() {
            let mut process = 0;
            GetWindowThreadProcessId(window, &mut process);
            AllowSetForegroundWindow(process);
            PostMessageW(window, WM_SHOW, 0, 0);
        }
        false
    }
}

/// Passwort-Manager markieren geheime Inhalte; die kommen nicht in den Verlauf.
pub fn clipboard_is_secret() -> bool {
    let name = wide("ExcludeClipboardContentFromMonitorProcessing");
    unsafe { IsClipboardFormatAvailable(RegisterClipboardFormatW(name.as_ptr())) != 0 }
}

/// Zeitstempel für Dateinamen.
pub fn timestamp() -> String {
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    format!("{}-{:02}-{:02} {:02}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// Verschiebt eine Datei in den Papierkorb.
pub fn recycle(path: &std::path::Path) -> bool {
    // Die Liste braucht zwei Nullen am Ende.
    let mut from = wide(&path.to_string_lossy());
    from.push(0);
    unsafe {
        let mut operation: SHFILEOPSTRUCTW = std::mem::zeroed();
        operation.wFunc = FO_DELETE;
        operation.pFrom = from.as_ptr();
        operation.fFlags = (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI) as u16;
        SHFileOperationW(&mut operation) == 0
    }
}

pub fn clipboard_version() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// Startet den Thread für Tasten, Tastenkürzel und das Symbol neben der Uhr.
pub fn start_hooks() {
    std::thread::spawn(|| unsafe {
        let module = GetModuleHandleW(null());
        create_tray(module);
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0);
        SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), module, 0);
        RegisterHotKey(null_mut(), 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, VK_SPACE as u32);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.message == WM_HOTKEY {
                show();
            } else {
                DispatchMessageW(&msg);
            }
        }
    });
}

unsafe extern "system" fn mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wparam as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
        TYPED.lock().unwrap().0.clear();
    }
    unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn keyboard(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    unsafe {
        if code >= 0 && matches!(wparam as u32, WM_KEYDOWN | WM_SYSKEYDOWN) {
            let key = &*(lparam as *const KBDLLHOOKSTRUCT);
            if key.flags & LLKHF_INJECTED == 0 && on_key(key) {
                return 1; // letztes Zeichen des Kürzels verschlucken
            }
        }
        CallNextHookEx(null_mut(), code, wparam, lparam)
    }
}

fn down(vk: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

unsafe fn on_key(key: &KBDLLHOOKSTRUCT) -> bool {
    let vk = key.vkCode as VIRTUAL_KEY;
    let window = unsafe { GetForegroundWindow() };
    let mut process = 0;
    let thread = unsafe { GetWindowThreadProcessId(window, &mut process) };

    let mut typed = TYPED.lock().unwrap();
    if typed.1 != window as isize {
        *typed = (String::new(), window as isize);
    }
    // In der Toolbox selbst nichts ersetzen, sonst kann man keine Kürzel eintippen.
    if process == unsafe { GetCurrentProcessId() } {
        return false;
    }

    match vk {
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT | VK_CONTROL | VK_LCONTROL | VK_RCONTROL | VK_MENU
        | VK_LMENU | VK_RMENU | VK_CAPITAL => return false,
        VK_BACK => {
            typed.0.pop();
            return false;
        }
        VK_RETURN | VK_TAB | VK_ESCAPE | VK_DELETE | VK_PRIOR | VK_NEXT | VK_END | VK_HOME
        | VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN => {
            typed.0.clear();
            return false;
        }
        _ => {}
    }

    let alt_gr = down(VK_RMENU);
    if down(VK_LWIN) || down(VK_RWIN) || (down(VK_CONTROL) && !alt_gr) {
        typed.0.clear();
        return false;
    }

    let mut state = [0u8; 256];
    if down(VK_SHIFT) {
        state[VK_SHIFT as usize] = 0x80;
    }
    if alt_gr {
        state[VK_CONTROL as usize] = 0x80;
        state[VK_MENU as usize] = 0x80;
    }
    state[VK_CAPITAL as usize] = (unsafe { GetKeyState(VK_CAPITAL as i32) } & 1) as u8;

    let mut buffer = [0u16; 8];
    // Flag 4: Tastaturzustand nicht verändern (wichtig für ´ ` ^).
    let count = unsafe {
        ToUnicodeEx(key.vkCode, key.scanCode, state.as_ptr(), buffer.as_mut_ptr(), 8, 4,
            GetKeyboardLayout(thread))
    };
    if count <= 0 {
        return false;
    }
    typed.0.push_str(&String::from_utf16_lossy(&buffer[..count as usize]));
    let excess = typed.0.chars().count().saturating_sub(64);
    if excess > 0 {
        typed.0 = typed.0.chars().skip(excess).collect();
    }

    let hit = STORE.lock().unwrap().snippets.iter()
        .find(|s| s.trigger.chars().count() >= 2 && typed.0.ends_with(&s.trigger))
        .cloned();
    let Some(snippet) = hit else { return false };
    typed.0.clear();

    let backspaces = snippet.trigger.chars().count() - 1;
    let text = fill(&snippet.text);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(10));
        replace(backspaces, &text);
    });
    true
}

fn fill(text: &str) -> String {
    let t = unsafe {
        let mut t = std::mem::zeroed();
        GetLocalTime(&mut t);
        t
    };
    text.replace("{datum}", &format!("{:02}.{:02}.{}", t.wDay, t.wMonth, t.wYear))
        .replace("{zeit}", &format!("{:02}:{:02}", t.wHour, t.wMinute))
}

fn replace(backspaces: usize, text: &str) {
    let input = |vk: VIRTUAL_KEY, scan: u16, flags: u32| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 },
        },
    };
    let mut inputs = Vec::new();
    for _ in 0..backspaces {
        inputs.push(input(VK_BACK, 0, 0));
        inputs.push(input(VK_BACK, 0, KEYEVENTF_KEYUP));
    }
    for unit in text.encode_utf16() {
        inputs.push(input(0, unit, KEYEVENTF_UNICODE));
        inputs.push(input(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
    }
    unsafe {
        SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32);
    }
}
