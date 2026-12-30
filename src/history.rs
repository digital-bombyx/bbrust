//! The record of past cleanings: one JSON object per line in
//! `%APPDATA%\bbrust\history.jsonl`.

use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::worker::Totals;

/// Older records are dropped once the file holds twice as many.
const KEEP: usize = 200;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Entry {
    /// Local time, `2026-12-30 15:32`.
    pub time: String,
    pub bytes: u64,
    pub files: u64,
    pub errors: u64,
    /// `cleaner.option` ids that were cleaned.
    pub what: Vec<String>,
}

/// Remember a finished cleaning.
pub fn record(totals: &Totals, what: Vec<String>) {
    let entry = Entry {
        time: crate::actions::system::local_time(),
        bytes: totals.bytes,
        files: totals.files,
        errors: totals.errors(),
        what,
    };
    let dir = crate::config::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    append(&dir.join("history.jsonl"), &entry);
}

/// Past cleanings, newest first.
pub fn load() -> Vec<Entry> {
    let mut all = read(&crate::config::config_dir().join("history.jsonl"));
    all.reverse();
    all.truncate(KEEP);
    all
}

fn read(path: &Path) -> Vec<Entry> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

fn append(path: &Path, entry: &Entry) {
    let mut all = read(path);
    let to_line = |e: &Entry| serde_json::to_string(e).unwrap_or_default() + "\n";
    if all.len() >= KEEP * 2 {
        all.drain(..all.len() - KEEP);
        let _ = std::fs::write(path, all.iter().map(to_line).collect::<String>());
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(to_line(entry).as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_and_trims() {
        let path = std::env::temp_dir().join(format!("bbrust_hist_{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut e = Entry { time: "t".into(), bytes: 0, files: 1, errors: 0, what: vec!["a.b".into()] };
        for n in 0..(KEEP as u64 * 2 + 1) {
            e.bytes = n;
            append(&path, &e);
        }
        let all = read(&path);
        assert_eq!(all.len(), KEEP + 1);
        assert_eq!(all.last(), Some(&e));
        let _ = std::fs::remove_file(&path);
    }
}
