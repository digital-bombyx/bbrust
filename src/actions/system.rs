//! Native Windows calls: emptying the clipboard and the recycle bin (which CleanerML
//! cannot express with file or registry actions), and what the engine asks the system
//! about running programs, busy files and free space.
//!
//! Ports `Windows.empty_recycle_bin` / `get_clipboard_paths`-style clearing from
//! BleachBit's `System` cleaner (which are Python `Command.Function`s upstream).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS};
use windows::Win32::Storage::FileSystem::{GetCompressedFileSizeW, GetDiskFreeSpaceExW, GetLongPathNameW};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::RestartManager::{
    RmEndSession, RmGetList, RmRegisterResources, RmStartSession, CCH_RM_SESSION_KEY,
    RM_PROCESS_INFO,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::{
    IsUserAnAdmin, SHEmptyRecycleBinW, SHFileOperationW, SHQueryRecycleBinW, ShellExecuteW,
    FOF_ALLOWUNDO, FOF_NO_UI, FOF_WANTNUKEWARNING, FO_DELETE, SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND,
    SHFILEOPSTRUCTW, SHQUERYRBINFO,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// Empty the desktop clipboard. Mirrors BleachBit clearing the clipboard's
/// contents so copied text/files no longer linger in memory.
pub fn empty_clipboard() -> Result<(), String> {
    unsafe {
        OpenClipboard(None).map_err(|e| format!("OpenClipboard: {e}"))?;
        let res = EmptyClipboard().map_err(|e| format!("EmptyClipboard: {e}"));
        let _ = CloseClipboard();
        res
    }
}

/// Bytes currently held in the recycle bin across all drives (preview size).
/// Returns 0 if the query fails (e.g. nothing recycled).
pub fn recycle_bin_size() -> u64 {
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    // PCWSTR::null() => query every drive's recycle bin.
    let hr = unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) };
    if hr.is_ok() && info.i64Size > 0 {
        info.i64Size as u64
    } else {
        0
    }
}

/// Empty the recycle bin on all drives, silently. An "already empty" result is
/// not treated as an error.
pub fn empty_recycle_bin() -> Result<(), String> {
    let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
    match unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), flags) } {
        Ok(()) => Ok(()),
        // E_UNEXPECTED (0x8000FFFF) is returned when the bin is already empty.
        Err(e) if e.code().0 as u32 == 0x8000_FFFF => Ok(()),
        Err(e) => Err(format!("SHEmptyRecycleBin failed: {e}")),
    }
}

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// Move a file or folder to the recycle bin.
pub fn to_recycle_bin(path: &Path) -> std::io::Result<()> {
    let mut from = wide(path.as_os_str());
    from.push(0); // a list of paths, closed by an empty one
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(from.as_ptr()),
        // Windows asks before deleting for good what does not fit into the bin.
        fFlags: (FOF_ALLOWUNDO | FOF_NO_UI | FOF_WANTNUKEWARNING).0 as u16,
        ..Default::default()
    };
    match unsafe { SHFileOperationW(&mut op) } {
        0 if !op.fAnyOperationsAborted.as_bool() && std::fs::symlink_metadata(path).is_err() => Ok(()),
        0 => Err(std::io::Error::other("could not be moved to the recycle bin")),
        code => Err(std::io::Error::from_raw_os_error(code)),
    }
}

/// Lowercase file names of the programs running now, e.g. `telegram.exe`.
pub fn running_programs() -> HashSet<String> {
    let mut names = HashSet::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return names;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            names.insert(from_wide(&entry.szExeFile).to_lowercase());
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    names
}

fn from_wide(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())])
}

/// Names of the programs that hold any of `files` open (Windows Restart Manager).
pub fn holders(files: &[PathBuf]) -> Vec<String> {
    let mut names = Vec::new();
    let paths: Vec<Vec<u16>> = files.iter().map(|f| wide(f.as_os_str())).collect();
    let paths: Vec<PCWSTR> = paths.iter().map(|p| PCWSTR(p.as_ptr())).collect();
    unsafe {
        let mut session = 0;
        let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
        if RmStartSession(&mut session, 0, PWSTR(key.as_mut_ptr())) != ERROR_SUCCESS {
            return names;
        }
        if RmRegisterResources(session, Some(&paths), None, None) == ERROR_SUCCESS {
            let mut apps = vec![RM_PROCESS_INFO::default(); 32];
            let (mut needed, mut count, mut reason) = (0, apps.len() as u32, 0);
            let rc = RmGetList(session, &mut needed, &mut count, Some(apps.as_mut_ptr()), &mut reason);
            if rc == ERROR_SUCCESS {
                for app in &apps[..count as usize] {
                    let name = from_wide(&app.strAppName);
                    if !name.is_empty() && !names.contains(&name) {
                        names.push(name);
                    }
                }
            }
        }
        let _ = RmEndSession(session);
    }
    names
}

/// Free bytes on the drive that holds `path`.
pub fn free_space(path: &Path) -> Option<u64> {
    let mut free = 0u64;
    let path = wide(path.as_os_str());
    unsafe { GetDiskFreeSpaceExW(PCWSTR(path.as_ptr()), Some(&mut free), None, None) }.ok()?;
    Some(free)
}

/// The path without shortened names such as `PROGRA~1`; `None` if there is no such path.
pub fn long_path(path: &str) -> Option<String> {
    let path = wide(path.as_ref());
    let mut long = vec![0u16; 1024];
    let len = unsafe { GetLongPathNameW(PCWSTR(path.as_ptr()), Some(&mut long)) } as usize;
    (len > 0 && len < long.len()).then(|| String::from_utf16_lossy(&long[..len]))
}

/// Bytes a file takes on disk. Compressed and sparse files take less than their length.
pub fn disk_len(path: &Path, meta: &std::fs::Metadata) -> u64 {
    use std::os::windows::fs::MetadataExt;
    const SPARSE_OR_COMPRESSED: u32 = 0x200 | 0x800;
    if meta.file_attributes() & SPARSE_OR_COMPRESSED == 0 {
        return meta.len();
    }
    let name = wide(path.as_os_str());
    let mut high = 0u32;
    let low = unsafe { GetCompressedFileSizeW(PCWSTR(name.as_ptr()), Some(&mut high)) };
    if low == u32::MAX {
        return meta.len();
    }
    (u64::from(high) << 32 | u64::from(low)).min(meta.len())
}

pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() }.as_bool()
}

/// Start another copy of this program as administrator (Windows asks the user).
pub fn relaunch_as_admin() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let exe = wide(exe.as_os_str());
    let result = unsafe {
        ShellExecuteW(None, w!("runas"), PCWSTR(exe.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL)
    };
    result.0 as usize > 32
}

/// Local time as `2026-12-30 15:32`.
pub fn local_time() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{}-{:02}-{:02} {:02}:{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute)
}

/// A child process without a console window flashing up.
pub fn hidden(program: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = std::process::Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_running_programs_and_file_holders() {
        let me = std::env::current_exe().unwrap();
        let name = me.file_name().unwrap().to_string_lossy().to_lowercase();
        assert!(running_programs().contains(&name));

        let file = std::env::temp_dir().join(format!("bbrust_held_{}", std::process::id()));
        std::fs::write(&file, b"x").unwrap();
        let handle = std::fs::File::open(&file).unwrap();
        assert!(!holders(&[file.clone()]).is_empty());
        drop(handle);
        assert!(holders(&[file.clone()]).is_empty());
        std::fs::remove_file(&file).unwrap();
        assert!(free_space(&std::env::temp_dir()).unwrap() > 0);
    }
}
