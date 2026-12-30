//! File-based actions: `delete`, `shred`, `truncate`.
//!
//! Ports `FileActionProvider` and its `Delete`/`Shred`/`Truncate` subclasses from
//! BleachBit's `Action.py`, including the searchers
//! (`file`, `glob`, `walk.all`, `walk.files`, `walk.top`) and the
//! `regex` / `nregex` / `wholeregex` / `nwholeregex` / `type` filters.

use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use regex::Regex;
use walkdir::WalkDir;

use super::Command;
use crate::guard;
use crate::util::has_glob;

/// Which file command an action emits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Delete,
    Shred,
    Truncate,
}

impl FileKind {
    pub fn from_command(command: &str) -> Option<Self> {
        match command {
            "delete" => Some(FileKind::Delete),
            "shred" => Some(FileKind::Shred),
            "truncate" => Some(FileKind::Truncate),
            _ => None,
        }
    }
}

/// A path and, when the search already knows it, its metadata. Asking Windows for the
/// metadata of a single file is some 20 times slower than reading it from the listing.
pub type Found = (PathBuf, Option<Metadata>);

/// The path-finding half of a file action: a searcher plus optional filters.
///
/// Shared by [`FileAction`] and the special file actions (sqlite vacuum, json,
/// ini, office), which all locate files the same way and then do different work.
#[derive(Debug, Clone)]
pub struct Searcher {
    /// Searcher: `file`, `glob`, `walk.all`, `walk.files`, `walk.top`.
    pub search: String,
    /// Expanded raw paths (may still contain glob wildcards).
    pub paths: Vec<PathBuf>,
    /// Match against the basename; keep only matches.
    pub regex: Option<Regex>,
    /// Match against the basename; drop matches.
    pub nregex: Option<Regex>,
    /// Match against the whole path; keep only matches.
    pub wholeregex: Option<Regex>,
    /// Match against the whole path; drop matches.
    pub nwholeregex: Option<Regex>,
    /// `f` to keep only files, `d` to keep only directories.
    pub object_type: Option<char>,
    /// `older_than_hours` (our extension): spare anything created or changed later.
    pub min_age: Option<Duration>,
}

impl Searcher {
    /// Build a [`Searcher`] from the attributes of an `<action>` and its expanded paths.
    /// Invalid regexes are reported and skipped.
    pub fn new<'a>(get: impl Fn(&str) -> &'a str, paths: Vec<PathBuf>) -> Self {
        Searcher {
            search: get("search").to_string(),
            paths,
            regex: compile(get("regex")),
            nregex: compile(get("nregex")),
            wholeregex: compile(get("wholeregex")),
            nwholeregex: compile(get("nwholeregex")),
            object_type: get("type").chars().next(),
            min_age: get("older_than_hours")
                .parse()
                .ok()
                .map(|hours: u64| Duration::from_secs(hours * 3600)),
        }
    }

    fn unfiltered(&self) -> bool {
        self.object_type.is_none()
            && self.regex.is_none()
            && self.nregex.is_none()
            && self.wholeregex.is_none()
            && self.nwholeregex.is_none()
            && self.min_age.is_none()
    }

    /// Resolve and filter the paths this searcher matches.
    pub fn find(&self) -> Vec<PathBuf> {
        self.find_known().into_iter().map(|(path, _)| path).collect()
    }

    fn find_known(&self) -> Vec<Found> {
        let mut found = Vec::new();
        for input in &self.paths {
            self.search_one(input, &mut found);
        }
        if !self.unfiltered() {
            found.retain(|(path, meta)| self.passes_filters(path, meta.as_ref()));
        }
        // A mask for logs must not catch database journals.
        if self.search == "glob" || self.regex.is_some() || self.wholeregex.is_some() {
            found.retain(|(path, _)| !guard::is_leveldb_log(path));
        }
        found
    }

    /// Whether there is anything at all where this searcher looks.
    pub fn is_present(&self) -> bool {
        self.paths.iter().any(|input| {
            let pattern = input.to_string_lossy();
            symlink_exists(input)
                || (has_glob(&pattern)
                    && glob::glob(&pattern.replace('\\', "/")).is_ok_and(|mut p| p.any(|e| e.is_ok())))
        })
    }

    fn search_one(&self, input: &Path, out: &mut Vec<Found>) {
        match self.search.as_str() {
            // A glob here comes from a `<var>` such as "Profile *".
            "file" if has_glob(&input.to_string_lossy()) && !symlink_exists(input) => {
                out.extend(glob_expand(input).into_iter().map(|p| (p, None)))
            }
            "file" => {
                if symlink_exists(input) {
                    out.push((input.to_path_buf(), None));
                }
            }
            "glob" => {
                let mut paths = Vec::new();
                glob_into(input, &mut paths);
                out.extend(paths.into_iter().map(|p| (p, None)));
            }
            "walk.all" | "walk.files" | "walk.top" => {
                for top in glob_expand(input) {
                    if guard::protected(&top) && self.regex.is_none() && self.wholeregex.is_none() {
                        log::warn!("refusing to clean all of {}", top.display());
                        continue;
                    }
                    self.walk(top, out);
                }
            }
            other => {
                log::warn!("invalid search='{other}'");
            }
        }
    }

    fn walk(&self, top: PathBuf, out: &mut Vec<Found>) {
        let whole = self.unfiltered();
        match self.search.as_str() {
            // Whole folders are deleted (and measured) in one go.
            "walk.top" if whole => out.push((top, None)),
            "walk.all" if whole => {
                if let Ok(entries) = std::fs::read_dir(&top) {
                    out.extend(entries.flatten().map(|e| (e.path(), e.metadata().ok())));
                }
            }
            "walk.files" => children_in_directory(&top, false, out),
            "walk.all" => children_in_directory(&top, true, out),
            _ => {
                children_in_directory(&top, true, out);
                out.push((top, None));
            }
        }
    }

    fn passes_filters(&self, path: &Path, meta: Option<&Metadata>) -> bool {
        let basename = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let whole = path.to_string_lossy();

        if let Some(re) = &self.regex {
            if !re.is_match(&basename) {
                return false;
            }
        }
        if let Some(re) = &self.nregex {
            if re.is_match(&basename) {
                return false;
            }
        }
        if let Some(re) = &self.wholeregex {
            if !re.is_match(&whole) {
                return false;
            }
        }
        if let Some(re) = &self.nwholeregex {
            if re.is_match(&whole) {
                return false;
            }
        }
        match self.object_type {
            Some('f') if !path.is_file() => return false,
            Some('d') if !path.is_dir() => return false,
            _ => {}
        }
        self.min_age.is_none_or(|age| old_enough(path, meta, age))
    }
}

/// Neither created nor changed within `age`. Both are checked: an unpacked file keeps
/// the old modification date from its archive.
fn old_enough(path: &Path, known: Option<&Metadata>, age: Duration) -> bool {
    let Some(meta) = known.cloned().or_else(|| std::fs::symlink_metadata(path).ok()) else {
        return false;
    };
    [meta.modified(), meta.created()].into_iter().all(|time| {
        time.is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|passed| passed >= age))
    })
}

/// A `delete`/`shred`/`truncate` action: a [`Searcher`] plus which command to emit.
#[derive(Debug, Clone)]
pub struct FileAction {
    pub kind: FileKind,
    pub searcher: Searcher,
}

impl FileAction {
    /// Expand into concrete commands.
    pub fn commands(&self) -> Vec<Command> {
        // Folders found by a filtered walk go only when empty: the filter may have
        // spared something inside.
        let spare_dirs = self.searcher.search.starts_with("walk.") && !self.searcher.unfiltered();
        self.searcher
            .find_known()
            .into_iter()
            .map(|(path, meta)| match self.kind {
                FileKind::Truncate => Command::Truncate { path },
                _ if spare_dirs && meta.as_ref().map_or_else(|| is_real_dir(&path), Metadata::is_dir) => Command::RemoveEmptyDir { path },
                kind => Command::Delete { path, shred: kind == FileKind::Shred, meta },
            })
            .collect()
    }
}

/// True for an actual directory, false for files and for links to directories.
pub fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// CleanerML scans paths case-insensitively; BleachBit uses Python's `re.IGNORECASE`.
fn compile(pattern: &str) -> Option<Regex> {
    if pattern.is_empty() {
        return None;
    }
    match Regex::new(&format!("(?i){pattern}")) {
        Ok(re) => Some(re),
        Err(e) => {
            log::warn!("invalid regex '{pattern}': {e}");
            None
        }
    }
}

/// Like `os.path.lexists`: true if the path exists, even as a broken symlink.
fn symlink_exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// Expand a possibly-glob path into matching paths. A non-glob path is returned
/// as-is when it exists.
fn glob_expand(input: &Path) -> Vec<PathBuf> {
    let s = input.to_string_lossy();
    if has_glob(&s) {
        let mut out = Vec::new();
        glob_into(input, &mut out);
        out
    } else if input.exists() {
        vec![input.to_path_buf()]
    } else {
        Vec::new()
    }
}

fn glob_into(input: &Path, out: &mut Vec<PathBuf>) {
    // The `glob` crate treats `\` as an escape character, not a path separator,
    // so on Windows it never matches backslash patterns. Normalize to `/`, which
    // it matches correctly (and std::fs accepts on Windows).
    let pattern = input.to_string_lossy().replace('\\', "/");
    match glob::glob(&pattern) {
        Ok(paths) => {
            for entry in paths.flatten() {
                out.push(entry);
            }
        }
        Err(e) => log::warn!("bad glob '{pattern}': {e}"),
    }
}

/// Iterate files and, optionally, subdirectories inside `top` (not `top` itself).
///
/// Directories are emitted after their children so a later delete pass removes
/// them only once empty. Symlinked directories are not traversed (matching the
/// Windows junction/symlink guard in BleachBit's `children_in_directory`).
fn children_in_directory(top: &Path, list_directories: bool, out: &mut Vec<Found>) {
    if !top.is_dir() {
        return;
    }
    let walker = WalkDir::new(top)
        .follow_links(false)
        .contents_first(true)
        .into_iter()
        .filter_entry(|e| {
            // Skip the symlinked directory's contents, but the entry itself is
            // still yielded by WalkDir so it can be deleted as a link.
            !(e.file_type().is_symlink() && e.path() != top)
        });

    for entry in walker.flatten() {
        let path = entry.path();
        if path == top {
            // Never emit the top directory here; walk.top adds it separately.
            continue;
        }
        let is_dir = entry.file_type().is_dir();
        if is_dir && !list_directories {
            continue;
        }
        let meta = entry.metadata().ok();
        out.push((entry.into_path(), meta));
    }
}
