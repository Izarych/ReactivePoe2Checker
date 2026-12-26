//! A short-lived snapshot for the game's Ctrl+C. Never used for chat or for
//! deliberate copies from the overlay (seller names and trade links).
use std::{
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{
        DataExchange::{GetClipboardFormatNameW, RegisterClipboardFormatW},
        Memory::*,
        Ole::*,
    },
    UI::WindowsAndMessaging::GetWindowThreadProcessId,
};

#[cfg(test)]
mod tests;
#[cfg(test)]
use tests::clipboard::*;
#[cfg(not(test))]
use windows_sys::Win32::System::DataExchange::*;

const SAVE_ERROR: &str = "Не удалось сохранить буфер обмена. Прайс-чек отменён.";
const RESTORE_ERROR: &str = "Не удалось восстановить буфер обмена.";

struct Open;

impl Open {
    fn acquire(window: HWND) -> Result<Self, String> {
        let start = Instant::now();
        while unsafe { OpenClipboard(window) } == 0 {
            if start.elapsed() >= Duration::from_millis(150) {
                return Err("Буфер обмена занят. Повторите проверку.".into());
            }
            thread::sleep(Duration::from_millis(4));
        }
        Ok(Self)
    }

    fn text(&self) -> Option<String> {
        unsafe {
            let handle = GetClipboardData(CF_UNICODETEXT.into());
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

    fn snapshot(&self) -> Result<Vec<Block>, String> {
        let mut blocks = Vec::new();
        let mut remaining = 64 * 1024 * 1024usize;
        let mut bitmap = false;
        let mut id = 0;
        loop {
            unsafe { SetLastError(ERROR_SUCCESS) };
            id = unsafe { EnumClipboardFormats(id) };
            if id == 0 {
                if unsafe { GetLastError() } != ERROR_SUCCESS {
                    return Err(SAVE_ERROR.into());
                }
                break;
            }
            // Windows can synthesize CF_TEXT/OEMTEXT from Unicode and
            // CF_BITMAP from DIB. Never duplicate private or GDI handles.
            match id as u16 {
                CF_UNICODETEXT | CF_HDROP => (),
                CF_DIB | CF_DIBV5 if !bitmap => bitmap = true,
                0xc000.. if portable_format(id) => (),
                _ => continue,
            }
            unsafe {
                let source = GetClipboardData(id);
                if source.is_null() {
                    return Err(SAVE_ERROR.into());
                }
                let size = GlobalSize(source);
                if size == 0 || size > remaining {
                    return Err(SAVE_ERROR.into());
                }
                remaining -= size;
                let data = OleDuplicateData(source, id as u16, GMEM_MOVEABLE);
                if data.is_null() {
                    return Err(SAVE_ERROR.into());
                }
                blocks.push(Block { id, data });
            }
        }
        // A clipboard containing only a proprietary object cannot be safely
        // replaced. Fail before sending Ctrl+C instead of losing that object.
        if blocks.is_empty() && unsafe { CountClipboardFormats() } != 0 {
            return Err(SAVE_ERROR.into());
        }
        Ok(blocks)
    }

    fn restore(&self, blocks: Vec<Block>) -> Result<(), String> {
        if unsafe { EmptyClipboard() } == 0 {
            return Err(RESTORE_ERROR.into());
        }
        if !blocks.is_empty() {
            // Do not re-publish the user's restored content to clipboard
            // history or cloud sync, even if it originally came from a vault.
            let id = unsafe {
                RegisterClipboardFormatW(windows_sys::w!(
                    "ExcludeClipboardContentFromMonitorProcessing"
                ))
            };
            let data = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4) };
            if !data.is_null() {
                let marker = Block { id, data };
                if id != 0 {
                    marker.publish();
                }
            }
        }
        let mut ok = true;
        for block in blocks {
            ok &= block.publish();
        }
        if !ok {
            return Err(RESTORE_ERROR.into());
        }
        Ok(())
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

fn portable_format(id: u32) -> bool {
    let mut name = [0; 128];
    let len = unsafe { GetClipboardFormatNameW(id, name.as_mut_ptr(), name.len() as i32) };
    matches!(
        String::from_utf16_lossy(&name[..len as usize]).as_str(),
        "HTML Format"
            | "Rich Text Format"
            | "PNG"
            | "image/png"
            | "image/svg+xml"
            | "Preferred DropEffect"
            | "Shell IDList Array"
            | "UniformResourceLocatorW"
            | "CanIncludeInClipboardHistory"
            | "CanUploadToCloudClipboard"
    )
}

// All saved formats use HGLOBAL. On success SetClipboardData takes ownership;
// on cancellation, timeout or failure free the copy ourselves.
struct Block {
    id: u32,
    data: HGLOBAL,
}

impl Block {
    fn publish(self) -> bool {
        if unsafe { SetClipboardData(self.id, self.data) }.is_null() {
            return false;
        }
        std::mem::forget(self);
        true
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        unsafe { GlobalFree(self.data) };
    }
}

fn process(window: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    pid
}

pub(super) fn copy_item(
    game: HWND,
    overlay: HWND,
    copy: impl FnOnce() -> Result<(), String>,
) -> Result<Option<String>, String> {
    let game_pid = process(game);
    let (saved, before) = {
        let clipboard = Open::acquire(overlay)?;
        (clipboard.snapshot()?, unsafe {
            GetClipboardSequenceNumber()
        })
    };
    if unsafe { GetClipboardSequenceNumber() } != before {
        return Ok(None);
    }
    copy()?;
    let start = Instant::now();
    while unsafe { GetClipboardSequenceNumber() } == before {
        if start.elapsed() >= Duration::from_millis(650) {
            return Err("Игра не скопировала предмет. Наведите мышь на него и повторите.".into());
        }
        thread::sleep(Duration::from_millis(4));
    }
    // Keep the clipboard locked from the owner check through restoration.
    // If the user copied something else, leave that newer content alone.
    let clipboard = Open::acquire(overlay)?;
    let owner = unsafe { GetClipboardOwner() };
    if !owner.is_null() && process(owner) != game_pid {
        return Ok(None);
    }
    let Some(text) = clipboard.text().filter(|s| crate::item::has_item_header(s)) else {
        return Ok(None);
    };
    clipboard.restore(saved)?;
    Ok(Some(text))
}
