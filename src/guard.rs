//! What must never be deleted, whatever a rule says.
//!
//! - [`protected`]: drive roots, Windows and the main user folders. Guards against a
//!   mistake in a (custom) cleaner.
//! - [`Excludes`]: files and folders the user chose to keep.
//! - [`lock_dir`]: holds a folder in place while its contents are deleted, so it cannot
//!   be swapped for a link to somewhere else in the meantime.

use std::fs::{File, OpenOptions};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use std::sync::OnceLock;

const REPARSE_POINT: u32 = 0x400;

/// Lowercase, backslashes only, no `\\?\` prefix and no trailing separator.
fn norm(path: &Path) -> String {
    let s = path.to_string_lossy().replace('/', "\\").to_lowercase();
    let s = s.strip_prefix("\\\\?\\").unwrap_or(&s);
    s.trim_end_matches('\\').to_string()
}

/// Whether `inner` is `outer` or lies in it. Compares whole path components, so
/// `c:\foo` does not contain `c:\foobar`.
fn contains(outer: &str, inner: &str) -> bool {
    inner
        .strip_prefix(outer)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
}

/// `(folders kept themselves, folders kept with everything in them)`.
fn lists() -> &'static (Vec<String>, Vec<String>) {
    static LISTS: OnceLock<(Vec<String>, Vec<String>)> = OnceLock::new();
    LISTS.get_or_init(|| {
        let expand = |raw: &[&str]| -> Vec<String> {
            raw.iter()
                .filter_map(|p| crate::util::expand_path(p))
                .map(|p| norm(&p))
                .collect()
        };
        (
            expand(&[
                "%WINDIR%\\System32",
                "%WINDIR%\\SysWOW64",
                "%WINDIR%\\Fonts",
                "%WINDIR%\\SoftwareDistribution",
                "%ProgramFiles%",
                "%ProgramFiles(x86)%",
                "%ProgramData%\\Microsoft\\Windows",
                "%APPDATA%\\Microsoft\\Windows",
                "%LOCALAPPDATA%\\Microsoft\\Windows",
                "%LOCALAPPDATA%\\Packages",
                "%LOCALAPPDATA%\\Programs",
                "%USERPROFILE%\\AppData\\LocalLow",
                "%USERPROFILE%\\Desktop",
                "%USERPROFILE%\\Downloads",
                "%USERPROFILE%\\Pictures",
                "%USERPROFILE%\\Music",
                "%USERPROFILE%\\Videos",
                "%USERPROFILE%\\OneDrive",
                "%USERPROFILE%\\Documents",
                "%Documents%",
            ]),
            expand(&[
                "%WINDIR%\\WinSxS",
                "%WINDIR%\\Installer",
                "%WINDIR%\\System32\\config",
                "%USERPROFILE%\\.ssh",
            ]),
        )
    })
}

/// True for paths no rule may delete: relative ones, drive roots, system and user
/// folders together with everything above them.
pub fn protected(path: &Path) -> bool {
    let p = norm(path);
    let bytes = p.as_bytes();
    let on_drive = bytes.len() > 3 && bytes[1] == b':' && bytes[2] == b'\\';
    let on_share = p.starts_with("\\\\") && p.split('\\').count() > 4;
    if !(on_drive || on_share) || p.split('\\').any(|part| part == ".." || part == ".") {
        return true;
    }
    let (kept, sealed) = lists();
    kept.iter().chain(sealed).any(|k| contains(&p, k)) || sealed.iter().any(|k| contains(k, &p))
}

/// Files and folders the user never wants cleaned.
#[derive(Debug, Default, Clone)]
pub struct Excludes(Vec<String>);

impl Excludes {
    pub fn new(paths: &[String]) -> Self {
        Excludes(
            paths
                .iter()
                // A folder may really be called "100%": then it is taken as it is.
                .map(|p| crate::util::expand_path(p.trim()).unwrap_or_else(|| p.trim().into()))
                .map(|p| norm(&p))
                .filter(|p| !p.is_empty())
                .collect(),
        )
    }

    /// `path` is excluded itself or lies in an excluded folder.
    pub fn covers(&self, path: &Path) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let p = norm(path);
        self.0.iter().any(|e| contains(e, &p))
    }

    /// Something excluded lies in `dir`.
    pub fn any_in(&self, dir: &Path) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let d = norm(dir);
        self.0.iter().any(|e| contains(&d, e))
    }
}

/// A LevelDB journal (`000123.log` next to `CURRENT`) looks like a log but holds data
/// of Chromium and Electron apps.
pub fn is_leveldb_log(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    name.strip_suffix(".log")
        .is_some_and(|n| n.len() >= 6 && n.bytes().all(|b| b.is_ascii_digit()))
        && path.with_file_name("CURRENT").exists()
}

/// Open a folder so that nobody can rename, delete or replace it (or any folder above
/// it) until the handle is dropped. Fails when it is a link.
pub fn lock_dir(dir: &Path) -> std::io::Result<Option<File>> {
    const SHARE_READ_WRITE: u32 = 0x1 | 0x2;
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const SHARING_VIOLATION: i32 = 32;
    let opened = OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ_WRITE)
        .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
        .open(dir);
    let (file, meta) = match opened {
        Ok(f) => {
            let meta = f.metadata()?;
            (Some(f), meta)
        }
        // Somebody already holds it with the right to delete: check without a lock.
        Err(e) if e.raw_os_error() == Some(SHARING_VIOLATION) => {
            (None, std::fs::symlink_metadata(dir)?)
        }
        Err(e) => return Err(e),
    };
    if meta.file_attributes() & REPARSE_POINT != 0 {
        return Err(std::io::Error::other("the folder was replaced by a link"));
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(raw: &str) -> bool {
        protected(&crate::util::expand_path(raw).unwrap())
    }

    #[test]
    fn system_and_user_folders_are_protected() {
        for raw in [
            "", "foo\\bar", "$XDG_CACHE_HOME/x", "C:", "C:\\", "d:/", "%WINDIR%", "%WINDIR%\\System32\\",
            "%WINDIR%\\WinSxS\\x\\y.dll", "%WINDIR%\\Installer\\1.msi", "%USERPROFILE%", "C:\\Users",
            "%APPDATA%", "%LOCALAPPDATA%\\", "%USERPROFILE%/AppData", "%USERPROFILE%\\Documents",
            "%USERPROFILE%\\.ssh\\id_rsa", "%TEMP%\\..\\..", "\\\\server\\share",
        ] {
            assert!(p(raw), "{raw} must be protected");
        }
        for raw in [
            "%TEMP%", "%TEMP%\\a.tmp", "%WINDIR%\\Temp", "%WINDIR%\\a.log", "%WINDIR%\\MEMORY.DMP",
            "%WINDIR%\\SoftwareDistribution\\Download", "%USERPROFILE%\\.cargo\\registry\\cache",
            "%APPDATA%\\discord\\Cache", "F:\\Telegram Desktop\\tdata\\user_data\\cache",
        ] {
            assert!(!p(raw), "{raw} must be allowed");
        }
    }

    #[test]
    fn excludes_compare_whole_components() {
        let ex = Excludes::new(&["C:\\Foo\\".into(), "c:/bar/keep.txt".into()]);
        assert!(ex.covers(Path::new("c:\\foo")) && ex.covers(Path::new("C:\\FOO\\a\\b")));
        assert!(!ex.covers(Path::new("C:\\Foobar")));
        assert!(ex.any_in(Path::new("C:\\Bar")) && !ex.any_in(Path::new("C:\\Ba")));
        // Shortened names in %TEMP% must not get in the way.
        let temp = crate::util::expand_path("%TEMP%").unwrap();
        let picked = temp.canonicalize().unwrap().join("keep").display().to_string();
        assert!(Excludes::new(&[picked]).covers(&temp.join("keep\\a")));
        // Not a variable, just a strange name.
        assert!(Excludes::new(&["C:\\50%off%".into()]).covers(Path::new("C:\\50%off%\\a")));
        assert!(!Excludes::new(&["  ".into()]).covers(Path::new("C:\\x")));
    }
}
