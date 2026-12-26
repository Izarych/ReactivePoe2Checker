//! All keyboard and clipboard access is scoped to an explicit action.
use crate::config::{Corner, Shortcut};
use eframe::egui;
use std::{
    cell::Cell,
    ptr::null_mut,
    sync::{Arc, Mutex, mpsc::Sender},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{DataExchange::*, Memory::*, Threading::*},
    UI::{
        Accessibility::*,
        Input::KeyboardAndMouse::*,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

pub enum Action {
    Settings,
    Text(String),
    Error(String),
    Checked {
        result: Result<Option<crate::update::Release>, String>,
        notify: bool,
    },
    Downloaded(Result<crate::update::Prepared, String>),
    Quit,
}

#[derive(Clone)]
pub struct Window {
    pub handle: isize,
    pub ctx: egui::Context,
    pub tx: Sender<Action>,
}

// Windows delivers low-level mouse callbacks on the registering UI thread.
// Only watch button presses while the price check is open. An outside click
// must also dismiss it when the game kept keyboard focus.
thread_local! {
    static CLICK_AWAY: Cell<(HWND, HHOOK)> = const { Cell::new((null_mut(), null_mut())) };
}

unsafe extern "system" fn outside_click(code: i32, msg: WPARAM, data: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32
            && matches!(
                msg as u32,
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
            )
        {
            let (hwnd, _) = CLICK_AWAY.get();
            let mut bounds = RECT::default();
            if !hwnd.is_null()
                && GetWindowRect(hwnd, &mut bounds) != 0
                && PtInRect(&bounds, (*(data as *const MSLLHOOKSTRUCT)).pt) == 0
            {
                PostMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
        CallNextHookEx(null_mut(), code, msg, data)
    }
}

// Make the custom header a native title bar. Store only its physical size in
// the subclass data so the handler never borrows egui state during a move.
unsafe extern "system" fn caption_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    size: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(caption_proc), id);
        }
        let hit = DefSubclassProc(hwnd, msg, wparam, lparam);
        if msg == WM_NCHITTEST && hit == HTCLIENT as LRESULT {
            let mut point = POINT {
                x: lparam as i16 as i32,
                y: (lparam >> 16) as i16 as i32,
            };
            if ScreenToClient(hwnd, &mut point) != 0
                && (0..(size & 0xffff) as i32).contains(&point.x)
                && (0..(size >> 16) as i32).contains(&point.y)
            {
                return HTCAPTION as LRESULT;
            }
        }
        hit
    }
}

impl Window {
    pub fn dismiss_on_outside_click(&self, enable: bool) {
        let (_, hook) = CLICK_AWAY.get();
        unsafe {
            if enable && hook.is_null() {
                let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(outside_click), null_mut(), 0);
                CLICK_AWAY.set((self.handle as HWND, hook));
            } else if !enable && !hook.is_null() {
                CLICK_AWAY.set((null_mut(), null_mut()));
                UnhookWindowsHookEx(hook);
            }
        }
    }

    pub fn set_caption(&self, width: u16, height: u16) -> bool {
        let size = width as usize | ((height as usize) << 16);
        unsafe { SetWindowSubclass(self.handle as HWND, Some(caption_proc), 1, size) != 0 }
    }

    pub fn send(&self, action: Action) {
        let background = matches!(action, Action::Checked { .. });
        let available = matches!(
            action,
            Action::Checked {
                result: Ok(Some(_)),
                notify: true
            }
        );
        let show = !matches!(action, Action::Quit);
        if self.tx.send(action).is_ok() {
            let hwnd = self.handle as HWND;
            // A hidden viewport may not get redraws from winit until shown.
            unsafe {
                if background {
                    // Never move focus away from the game for an update.
                    if available && IsWindowVisible(hwnd) == 0 && game_window().is_none() {
                        ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
                    }
                } else {
                    ShowWindowAsync(hwnd, if show { SW_SHOW } else { SW_SHOWNOACTIVATE });
                    if show {
                        SetForegroundWindow(hwnd);
                    }
                }
            }
            self.ctx.request_repaint();
        }
    }

    pub fn hide(&self) {
        unsafe {
            ShowWindow(self.handle as HWND, SW_HIDE);
        }
    }

    pub fn position(&self, corner: Option<Corner>) {
        let hwnd = self.handle as HWND;
        let mut cursor = POINT::default();
        let mut bounds = RECT::default();
        let mut screen = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            if GetCursorPos(&mut cursor) == 0 || GetWindowRect(hwnd, &mut bounds) == 0 {
                return;
            }
            let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(monitor, &mut screen) == 0 {
                return;
            }
            let rect = screen.rcWork;
            let w = bounds.right - bounds.left;
            let h = bounds.bottom - bounds.top;
            let (x, y) = if let Some(corner) = corner {
                let (dx, dy) =
                    corner.offset(rect.right - rect.left - w, rect.bottom - rect.top - h);
                (rect.left + dx, rect.top + dy)
            } else {
                (
                    (rect.left + rect.right - w) / 2,
                    (rect.top + rect.bottom - h) / 2,
                )
            };
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                x.min(rect.right - w).max(rect.left),
                y.min(rect.bottom - h).max(rect.top),
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

pub fn message(text: &str) {
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        MessageBoxW(
            null_mut(),
            text.as_ptr(),
            windows_sys::w!("Reactive PoE2 Checker"),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

pub struct Instance(HANDLE);

impl Instance {
    pub fn acquire() -> Option<Self> {
        unsafe {
            let handle = CreateMutexW(null_mut(), 0, windows_sys::w!("Local\\ReactivePoe2Checker"));
            if handle.is_null() {
                return None;
            }
            let guard = Self(handle);
            (GetLastError() != ERROR_ALREADY_EXISTS).then_some(guard)
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn game_window() -> Option<HWND> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return None;
    }
    let mut title = [0u16; 128];
    let len = unsafe { GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32) };
    if String::from_utf16_lossy(&title[..len as usize]).trim() != "Path of Exile 2" {
        return None;
    }
    // Verify the executable independently of the launcher. Only the image path
    // is queried; no memory read or write access is requested.
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&path[..len as usize]).to_ascii_lowercase();
        let exe = path.rsplit('\\').next()?;
        (exe.starts_with("pathofexile") && exe.ends_with(".exe")).then_some(hwnd)
    }
}

fn input(key: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: scan,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

fn press(key: u16) -> [INPUT; 2] {
    [input(key, 0, 0), input(key, 0, KEYEVENTF_KEYUP)]
}

fn send(hwnd: HWND, events: &[INPUT]) -> Result<(), String> {
    if unsafe { GetForegroundWindow() } != hwnd {
        return Err("Игра потеряла фокус".into());
    }
    let count = events.len() as u32;
    if unsafe { SendInput(count, events.as_ptr(), size_of::<INPUT>() as i32) } != count {
        return Err("Windows не передала нажатие. Проверьте права запуска игры и оверлея.".into());
    }
    Ok(())
}

fn held(key: u16) -> bool {
    unsafe { GetAsyncKeyState(key as i32) < 0 }
}

fn activate(hwnd: HWND, binding: &Shortcut) -> Result<Option<String>, String> {
    let start = Instant::now();
    while held(VK_SHIFT) || held(VK_MENU) || (binding.command.is_some() && held(VK_CONTROL)) {
        if start.elapsed() > Duration::from_secs(1) {
            return Err("Отпустите клавиши и повторите".into());
        }
        thread::sleep(Duration::from_millis(8));
    }
    if let Some(command) = &binding.command {
        let mut events = press(VK_RETURN).to_vec();
        for ch in command.encode_utf16() {
            events.push(input(0, ch, KEYEVENTF_UNICODE));
            events.push(input(0, ch, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
        }
        events.extend(press(VK_RETURN));
        send(hwnd, &events)?;
        return Ok(None);
    }
    let before = unsafe { GetClipboardSequenceNumber() };
    let mut copy = press(b'C' as u16).to_vec();
    if !held(VK_CONTROL) {
        copy.insert(0, input(VK_CONTROL, 0, 0));
        copy.push(input(VK_CONTROL, 0, KEYEVENTF_KEYUP));
    }
    send(hwnd, &copy)?;
    let now = Instant::now();
    while now.elapsed() < Duration::from_millis(650) {
        if unsafe { GetForegroundWindow() } != hwnd {
            return Ok(None);
        }
        // Wait for a new sequence number; read the actual text at most once.
        if unsafe { GetClipboardSequenceNumber() } != before
            && unsafe { OpenClipboard(null_mut()) } != 0
        {
            let text = clipboard_text();
            unsafe {
                CloseClipboard();
            }
            return text
                .map(Some)
                .ok_or_else(|| "В буфере нет текста предмета".into());
        }
        thread::sleep(Duration::from_millis(8));
    }
    Err("Игра не скопировала предмет. Наведите мышь на него и повторите.".into())
}

/// Caller has opened the clipboard. Bound the allocation before dereferencing
/// and release the lock even for invalid UTF-16.
fn clipboard_text() -> Option<String> {
    unsafe {
        let handle = GetClipboardData(13); // CF_UNICODETEXT
        if handle.is_null() {
            return None;
        }
        let len = GlobalSize(handle) / 2;
        if !(1..=65536).contains(&len) {
            return None;
        }
        let ptr = GlobalLock(handle).cast::<u16>();
        if ptr.is_null() {
            return None;
        }
        let buf = std::slice::from_raw_parts(ptr, len);
        let end = buf.iter().position(|&n| n == 0).unwrap_or(len);
        let result = String::from_utf16(&buf[..end]).ok();
        GlobalUnlock(handle);
        result
    }
}

unsafe extern "system" fn foreground_changed(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    // Out-of-context events are delivered to the hook owner's message queue.
    unsafe {
        PostThreadMessageW(GetCurrentThreadId(), WM_APP, 0, 0);
    }
}

pub type Bindings = Arc<Mutex<Vec<Shortcut>>>;

pub fn listen(window: Window, bindings: Bindings) {
    thread::spawn(move || unsafe {
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            null_mut(),
            Some(foreground_changed),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        if hook.is_null() {
            window.send(Action::Error("Не удалось подключить хоткеи Windows".into()));
            return;
        }
        let mut active: Vec<Shortcut> = Vec::new();
        let mut failed = Vec::new();
        let mut msg = MSG::default();
        PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
        PostThreadMessageW(GetCurrentThreadId(), WM_APP, 0, 0);
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            match msg.message {
                WM_APP => {
                    for i in 0..active.len() {
                        UnregisterHotKey(null_mut(), i as i32);
                    }
                    active.clear();
                    if game_window().is_none() {
                        continue;
                    }
                    let mut unavailable = vec![];
                    for key in bindings.lock().unwrap().iter() {
                        if RegisterHotKey(
                            null_mut(),
                            active.len() as i32,
                            key.modifiers | MOD_NOREPEAT,
                            key.key,
                        ) != 0
                        {
                            active.push(key.clone());
                        } else {
                            unavailable.push(key.label.clone());
                        }
                    }
                    if unavailable != failed && !unavailable.is_empty() {
                        window.send(Action::Error(format!(
                            "Сочетания заняты: {}. Проверьте другие оверлеи.",
                            unavailable.join(", ")
                        )));
                    }
                    failed = unavailable;
                }
                WM_HOTKEY => {
                    if let (Some(hwnd), Some(binding)) = (game_window(), active.get(msg.wParam)) {
                        match activate(hwnd, binding) {
                            Ok(Some(text)) => window.send(Action::Text(text)),
                            Ok(None) => {}
                            Err(error) => window.send(Action::Error(error)),
                        }
                    }
                }
                _ => {
                    DispatchMessageW(&msg);
                }
            }
        }
        UnhookWinEvent(hook);
    });
}
