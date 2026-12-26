use super::*;
use std::ptr::null_mut;

// Keep the interactive clipboard completely out of tests. Only the clipboard
// store is local: allocation, format names and OLE duplication use Windows.
#[allow(non_snake_case)]
pub(super) mod clipboard {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Store {
        open: bool,
        sequence: u32,
        blocks: Vec<Block>,
    }

    thread_local! { static STORE: RefCell<Store> = RefCell::default(); }

    pub unsafe fn OpenClipboard(_: HWND) -> i32 {
        STORE.with_borrow_mut(|s| {
            assert!(!s.open);
            s.open = true;
            1
        })
    }

    pub unsafe fn CloseClipboard() {
        STORE.with_borrow_mut(|s| {
            assert!(s.open);
            s.open = false;
        });
    }

    pub unsafe fn EmptyClipboard() -> i32 {
        STORE.with_borrow_mut(|s| {
            assert!(s.open);
            s.blocks.clear();
            s.sequence += 1;
            1
        })
    }

    pub unsafe fn CountClipboardFormats() -> i32 {
        STORE.with_borrow(|s| s.blocks.len() as i32)
    }

    pub unsafe fn EnumClipboardFormats(id: u32) -> u32 {
        let next = STORE.with_borrow(|s| {
            let mut ids = s.blocks.iter().map(|b| b.id);
            if id != 0 {
                ids.find(|&v| v == id).unwrap();
            }
            ids.next().unwrap_or(0)
        });
        unsafe { SetLastError(ERROR_SUCCESS) };
        next
    }

    pub unsafe fn GetClipboardData(id: u32) -> HGLOBAL {
        STORE.with_borrow(|s| {
            assert!(s.open);
            s.blocks
                .iter()
                .find(|b| b.id == id)
                .map_or(null_mut(), |b| b.data)
        })
    }

    pub unsafe fn SetClipboardData(id: u32, data: HGLOBAL) -> HGLOBAL {
        STORE.with_borrow_mut(|s| {
            assert!(s.open);
            s.blocks.push(Block { id, data });
            s.sequence += 1;
            data
        })
    }

    pub unsafe fn GetClipboardSequenceNumber() -> u32 {
        STORE.with_borrow(|s| s.sequence)
    }

    pub unsafe fn GetClipboardOwner() -> HWND {
        null_mut()
    }
}

fn block(id: u32, bytes: &[u8]) -> Block {
    unsafe {
        let data = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        assert!(!data.is_null());
        let ptr = GlobalLock(data).cast::<u8>();
        assert!(!ptr.is_null());
        ptr.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
        GlobalUnlock(data);
        Block { id, data }
    }
}

fn text(value: &str) -> Block {
    let bytes = value
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    block(CF_UNICODETEXT.into(), &bytes)
}

#[test]
fn private_clipboard_round_trip() {
    let hwnd = null_mut();
    assert_eq!(unsafe { CountClipboardFormats() }, 0);
    let write = |blocks: Vec<Block>| {
        let _lock = Open::acquire(hwnd).unwrap();
        assert_ne!(unsafe { EmptyClipboard() }, 0);
        for b in blocks {
            assert!(b.publish());
        }
        Ok(())
    };
    let input = include_str!("../../../examples/chronal-sceptre.txt");
    let game_copy = || write(vec![text(input)]);
    let check = || {
        assert_eq!(
            copy_item(hwnd, hwnd, game_copy).unwrap().as_deref(),
            Some(input)
        )
    };
    check();
    assert_eq!(unsafe { CountClipboardFormats() }, 0);
    let html = unsafe { RegisterClipboardFormatW(windows_sys::w!("HTML Format")) };
    let original = "Скопированный текст 🐶\r\n第二行";
    write(vec![text(original), block(html, b"<b>test</b>\0")]).unwrap();
    check();
    check();
    assert_eq!(
        Open::acquire(hwnd).unwrap().text().as_deref(),
        Some(original)
    );
    {
        let _lock = Open::acquire(hwnd).unwrap();
        assert!(!unsafe { GetClipboardData(html) }.is_null());
    }
    assert!(copy_item(hwnd, hwnd, || Err("lost focus".into())).is_err());
    assert_eq!(
        Open::acquire(hwnd).unwrap().text().as_deref(),
        Some(original)
    );
    assert!(
        copy_item(hwnd, hwnd, || write(vec![text("new copy")]))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        Open::acquire(hwnd).unwrap().text().as_deref(),
        Some("new copy")
    );
    // 1x1 32-bit BI_RGB DIB, including its 40-byte BITMAPINFOHEADER.
    let mut image = [0u8; 44];
    image[0] = 40;
    image[4] = 1;
    image[8] = 1;
    image[12] = 1;
    image[14] = 32;
    image[40..].copy_from_slice(&[42, 127, 200, 255]);
    write(vec![block(CF_DIB.into(), &image)]).unwrap();
    check();
    let _lock = Open::acquire(hwnd).unwrap();
    unsafe {
        let data = GetClipboardData(CF_DIB.into());
        assert!(GlobalSize(data) >= image.len());
        let pixels = GlobalLock(data).cast::<u8>();
        assert!(!pixels.is_null());
        assert_eq!(std::slice::from_raw_parts(pixels, image.len()), image);
        GlobalUnlock(data);
    }
}
