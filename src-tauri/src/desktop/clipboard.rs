use std::{mem::size_of, os::windows::ffi::OsStrExt, path::Path};
use windows_sys::Win32::{
    Foundation::{GlobalFree, HGLOBAL, HWND},
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
        },
        Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
    },
    UI::Shell::{DragQueryFileW, DROPFILES, HDROP},
};

const CF_HDROP: u32 = 15;

// File objects in WebView2 omit native paths. Read Explorer's file list only
// for a file paste, without moving large recordings over the JSON bridge.
pub(super) fn files() -> Result<Vec<String>, String> {
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return Err("Clipboard is busy. Try pasting again.".into());
        }
        let result = file_names(GetClipboardData(CF_HDROP));
        CloseClipboard();
        result
    }
}

unsafe fn file_names(drop: HDROP) -> Result<Vec<String>, String> {
    if drop.is_null() {
        return Ok(Vec::new());
    }
    let count = DragQueryFileW(drop, u32::MAX, std::ptr::null_mut(), 0);
    if count > 8 {
        return Err("Attach up to eight files per message.".into());
    }
    (0..count)
        .map(|i| {
            let len = DragQueryFileW(drop, i, std::ptr::null_mut(), 0);
            if len == 0 || len > 32767 {
                return Err("Invalid clipboard file path.".into());
            }
            let mut path = vec![0; len as usize + 1];
            if DragQueryFileW(drop, i, path.as_mut_ptr(), len + 1) != len {
                return Err("Could not read the copied file.".into());
            }
            String::from_utf16(&path[..len as usize]).map_err(|e| e.to_string())
        })
        .collect()
}

struct FileDrop(HGLOBAL);

impl Drop for FileDrop {
    fn drop(&mut self) {
        // The allocation belongs to us until SetClipboardData succeeds.
        unsafe {
            GlobalFree(self.0);
        }
    }
}

impl FileDrop {
    fn new(path: &Path) -> Result<Self, String> {
        let names: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
        let header = DROPFILES {
            pFiles: size_of::<DROPFILES>() as u32,
            fWide: 1,
            ..Default::default()
        };
        // DROPFILES followed by a double-NUL-terminated UTF-16 file list.
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, size_of::<DROPFILES>() + names.len() * 2);
            if memory.is_null() {
                return Err("Could not allocate clipboard data.".into());
            }
            let drop = Self(memory);
            let data = GlobalLock(memory).cast::<DROPFILES>();
            if data.is_null() {
                return Err("Could not prepare clipboard data.".into());
            }
            data.write(header);
            data.add(1)
                .cast::<u16>()
                .copy_from_nonoverlapping(names.as_ptr(), names.len());
            GlobalUnlock(memory);
            Ok(drop)
        }
    }
}

pub(super) fn copy(owner: HWND, path: &Path) -> Result<(), String> {
    let data = FileDrop::new(path)?;
    // Clipboard ownership transfers only on success. Always close on this thread.
    unsafe {
        if OpenClipboard(owner) == 0 {
            return Err("Clipboard is busy. Try copying again.".into());
        }
        let copied = EmptyClipboard() != 0 && !SetClipboardData(CF_HDROP, data.0).is_null();
        CloseClipboard();
        if !copied {
            return Err("Windows could not copy the file.".into());
        }
        std::mem::forget(data);
    }
    Ok(())
}

#[test]
fn explorer_reads_the_original_file_name() {
    let path = r"C:\Test folder\工作\Review B.zip";
    let data = FileDrop::new(Path::new(path)).unwrap();
    let mut name = [0; 260];
    unsafe {
        assert_eq!(file_names(data.0).unwrap(), [path]);
        assert_eq!(DragQueryFileW(data.0, u32::MAX, std::ptr::null_mut(), 0), 1);
        let len = DragQueryFileW(data.0, 0, name.as_mut_ptr(), name.len() as u32);
        assert_eq!(String::from_utf16(&name[..len as usize]).unwrap(), path);
    }
}
