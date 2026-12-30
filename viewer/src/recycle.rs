//! In den Papierkorb verschieben.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::core::PCWSTR;
use windows::Win32::UI::Shell::{SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_WANTNUKEWARNING, FO_DELETE, SHFILEOPSTRUCTW};

/// false, wenn nichts gelöscht wurde.
pub fn recycle(path: &Path) -> bool {
    // Die Liste endet mit zwei Nullzeichen.
    let from: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        // WANTNUKEWARNING: Windows fragt, falls es keinen Papierkorb gibt (z. B. Netzlaufwerk).
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING).0 as u16,
        ..Default::default()
    };
    // SAFETY: `from` lebt bis zum Ende des Aufrufs.
    let code = unsafe { SHFileOperationW(&mut op) };
    code == 0 && !op.fAnyOperationsAborted.as_bool()
}
