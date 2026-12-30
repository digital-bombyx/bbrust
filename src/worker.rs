//! The cleaning engine.
//!
//! Unlike BleachBit, which drives a generator from the GTK idle loop on the main
//! thread (the root cause of the UI freezing), this worker runs on its own
//! [`std::thread`] and streams [`WorkerEvent`]s back over a channel. The UI (or
//! CLI) consumes events without ever blocking, and can request abort at any time
//! via a shared [`AtomicBool`].

use std::collections::{BTreeMap, HashMap};
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::actions::file::is_real_dir;
use crate::actions::system::{self, disk_len};
use crate::actions::{Action, Command};
use crate::cleaner::Backends;
use crate::guard::{self, Excludes};
use crate::risk::Risk;
use crate::util::path_size;

/// Folders are measured and deleted by this many threads. Measured on an SSD with 8000 files:
/// 1.75 s with one thread, 1.1 s with two, 0.65 s with four.
const THREADS: usize = 4;

/// A user selection: clean `option` within `cleaner`.
#[derive(Debug, Clone)]
pub struct Selection {
    pub cleaner: String,
    pub option: String,
}

/// A selection paired with a cheap clone of its actions. The expensive part —
/// expanding actions into commands, which walks the filesystem — is deferred to
/// the worker thread so the UI thread never blocks.
pub struct OpSpec {
    pub cleaner: String,
    pub option: String,
    pub label: String,
    pub actions: Vec<Action>,
    pub risk: Risk,
    /// Process names of the program, to tell whether it is open.
    pub processes: Vec<String>,
}

/// How to run.
#[derive(Clone, Default)]
pub struct Mode {
    /// False for a preview.
    pub delete: bool,
    pub excludes: Excludes,
    /// Move [`Risk::Personal`] files to the recycle bin instead of deleting them.
    pub trash_personal: bool,
}

/// Why something was left behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailKind {
    /// Open in some program.
    Busy,
    /// Needs administrator rights.
    Denied,
    Other,
}

#[derive(Debug, Clone)]
pub struct Fail {
    pub kind: FailKind,
    pub path: PathBuf,
    /// The error in the words of the system.
    pub text: String,
}

impl Fail {
    fn new(path: &Path, e: std::io::Error) -> Self {
        let kind = match e.raw_os_error() {
            Some(32 | 33) => FailKind::Busy,
            Some(5) => FailKind::Denied,
            _ => FailKind::Other,
        };
        Fail { kind, path: path.to_path_buf(), text: e.to_string() }
    }

    fn other(path: &Path, text: impl Into<String>) -> Self {
        let text = text.into();
        let kind = if text.contains("locked") { FailKind::Busy } else { FailKind::Other };
        Fail { kind, path: path.to_path_buf(), text }
    }
}

/// The outcome of a run.
#[derive(Debug, Clone, Default)]
pub struct Totals {
    pub bytes: u64,
    pub files: u64,
    pub special: u64,
    pub busy: u64,
    pub denied: u64,
    pub other: u64,
    /// Programs that kept files busy.
    pub holders: Vec<String>,
    /// Free space before and after, summed over the drives that were cleaned.
    pub free: Option<(u64, u64)>,
    pub aborted: bool,
}

impl Totals {
    pub fn errors(&self) -> u64 {
        self.busy + self.denied + self.other
    }
}

/// Messages streamed from the worker thread to the UI/CLI.
#[derive(Debug, Clone)]
pub enum WorkerEvent {
    /// Overall progress in `0.0..=1.0`.
    Progress(f32),
    /// The option being worked on ("Firefox — Cache").
    Status(String),
    /// Something was (or would be) done.
    Line(Line),
    /// Something that could not be deleted.
    Fail(Fail),
    /// Final size attributed to one option, for the tree display.
    ItemSize {
        cleaner: String,
        option: String,
        size: u64,
    },
    /// The run finished (or was aborted).
    Done(Totals),
}

/// Pair each selection with a clone of its actions. Cheap: clones action metadata
/// (no filesystem access), which then runs on the worker thread.
pub fn collect(backends: &Backends, selections: &[Selection]) -> Vec<OpSpec> {
    let mut ops = Vec::new();
    for sel in selections {
        let Some(cleaner) = backends.get(&sel.cleaner) else {
            continue;
        };
        let Some(option) = cleaner.option(&sel.option) else {
            continue;
        };
        ops.push(OpSpec {
            cleaner: sel.cleaner.clone(),
            option: sel.option.clone(),
            label: format!("{} — {}", cleaner.name, option.name),
            actions: option.actions.clone(),
            risk: option.risk,
            processes: cleaner.processes.clone(),
        });
    }
    // Empty the recycle bin first, or it would take along what this run puts there.
    ops.sort_by_key(|op| !op.actions.iter().any(|a| matches!(a, Action::RecycleBin)));
    ops
}

/// Handle to a running worker: event stream, abort switch, and thread join handle.
pub struct RunningWorker {
    pub events: Receiver<WorkerEvent>,
    pub abort: Arc<AtomicBool>,
    pub handle: JoinHandle<()>,
}

/// Spawn the worker thread.
pub fn spawn(ops: Vec<OpSpec>, mode: Mode) -> RunningWorker {
    let (tx, rx) = mpsc::channel();
    let abort = Arc::new(AtomicBool::new(false));
    let abort_thread = Arc::clone(&abort);

    let handle = std::thread::spawn(move || {
        let send = |event| {
            let _ = tx.send(event);
        };
        let abort = &*abort_thread;
        let mut totals = Totals::default();
        // Drive root -> free space before anything on it was deleted.
        let mut drives: BTreeMap<PathBuf, u64> = BTreeMap::new();
        let running = system::running_programs();

        let total_ops = ops.len().max(1);
        for (i, op) in ops.iter().enumerate() {
            if abort.load(Ordering::Relaxed) {
                break;
            }
            send(WorkerEvent::Progress(i as f32 / total_ops as f32));
            send(WorkerEvent::Status(op.label.clone()));

            // Expand actions into commands here, on the worker thread (this walks
            // the filesystem and must not run on the UI thread).
            let commands: Vec<Command> = op.actions.iter().flat_map(|a| a.commands()).collect();
            let mut cx = Context {
                delete: mode.delete,
                excludes: &mode.excludes,
                how: if mode.trash_personal && op.risk == Risk::Personal { How::Trash } else { How::Delete },
                open: op.processes.iter().any(|p| running.contains(p)),
                abort,
                failed: Vec::new(),
                parents: Parents::default(),
                size: 0,
            };
            if mode.delete {
                for path in commands.iter().filter_map(target) {
                    cx.parents.remember(path);
                    if let Some(root) = path.ancestors().last() {
                        if !drives.contains_key(root) {
                            drives.insert(root.to_path_buf(), system::free_space(root).unwrap_or(0));
                        }
                    }
                }
            }

            let mut op_size: u64 = 0;
            let mut busy = Vec::new();
            let sizes = if mode.delete { Vec::new() } else { measure(&commands, &mode.excludes, abort) };
            for (n, cmd) in commands.iter().enumerate() {
                // Abort can also land in the middle of a folder delete.
                if abort.load(Ordering::Relaxed) {
                    break;
                }
                cx.size = sizes.get(n).copied().unwrap_or(0);
                match run_command(cmd, &mut cx) {
                    Ok(Some(line)) => {
                        op_size += line.size;
                        totals.files += line.files;
                        totals.special += line.special as u64;
                        send(WorkerEvent::Line(line));
                    }
                    Ok(None) => {}
                    Err(e) => cx.failed.push(e),
                }
                for fail in cx.failed.drain(..) {
                    match fail.kind {
                        FailKind::Busy => {
                            totals.busy += 1;
                            busy.push(fail.path.clone());
                        }
                        FailKind::Denied => totals.denied += 1,
                        FailKind::Other => totals.other += 1,
                    }
                    send(WorkerEvent::Fail(fail));
                }
            }
            // A few files are enough to name the program.
            busy.truncate(50);
            if !busy.is_empty() {
                for name in system::holders(&busy) {
                    if !totals.holders.contains(&name) {
                        totals.holders.push(name);
                    }
                }
            }
            totals.bytes += op_size;
            send(WorkerEvent::ItemSize {
                cleaner: op.cleaner.clone(),
                option: op.option.clone(),
                size: op_size,
            });
        }

        totals.aborted = abort.load(Ordering::Relaxed);
        if !drives.is_empty() {
            let after = drives.keys().filter_map(|d| system::free_space(d)).sum();
            totals.free = Some((drives.values().sum(), after));
        }
        send(WorkerEvent::Progress(1.0));
        send(WorkerEvent::Done(totals));
    });

    RunningWorker {
        events: rx,
        abort,
        handle,
    }
}

/// One line of result to surface to the UI/CLI.
#[derive(Debug, Clone)]
pub struct Line {
    pub size: u64,
    /// What was done, in English; the GUI translates it.
    pub label: String,
    pub path: String,
    /// How many files were deleted.
    files: u64,
    /// Counts toward special operations (registry, vacuum, etc.).
    special: bool,
}

/// Everything a command needs to know about the option it belongs to.
struct Context<'a> {
    delete: bool,
    excludes: &'a Excludes,
    how: How,
    /// The program is running, so its settings must not be edited behind its back.
    open: bool,
    abort: &'a AtomicBool,
    failed: Vec<Fail>,
    parents: Parents,
    /// In a preview, what [`measure`] found out for the current command.
    size: u64,
}

/// Sizes of everything a preview would delete, in the order of `commands`. Several
/// threads, because the time goes into opening thousands of small folders.
fn measure(commands: &[Command], excludes: &Excludes, abort: &AtomicBool) -> Vec<u64> {
    let size = |cmd: &Command| match cmd {
        Command::Delete { path, meta: Some(m), .. } if !m.is_dir() => disk_len(path, m),
        Command::Delete { path, .. } if !guard::protected(path) => path_size(path, excludes),
        _ => 0,
    };
    let sizes: Vec<AtomicU64> = commands.iter().map(|_| AtomicU64::new(0)).collect();
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..THREADS.min(commands.len()) {
            scope.spawn(|| {
                while !abort.load(Ordering::Relaxed) {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    let Some(cmd) = commands.get(n) else { break };
                    sizes[n].store(size(cmd), Ordering::Relaxed);
                }
            });
        }
    });
    sizes.into_iter().map(AtomicU64::into_inner).collect()
}

/// What to do with a single file.
#[derive(Clone, Copy, PartialEq)]
enum How {
    Delete,
    Shred,
    Trash,
}

/// Remembers where the folders of the found files really are, and holds the current one
/// in place while something in it is deleted. Otherwise a folder swapped for a link
/// between the search and the delete would lead us elsewhere.
#[derive(Default)]
struct Parents {
    real: HashMap<PathBuf, PathBuf>,
    held: Option<(PathBuf, Option<File>)>,
}

impl Parents {
    fn remember(&mut self, path: &Path) {
        if let Some(dir) = path.parent() {
            if !self.real.contains_key(dir) {
                if let Ok(real) = dir.canonicalize() {
                    self.real.insert(dir.to_path_buf(), real);
                }
            }
        }
    }

    fn hold(&mut self, path: &Path) -> std::io::Result<()> {
        let Some(dir) = path.parent() else {
            return Ok(());
        };
        if self.held.as_ref().is_some_and(|(held, _)| held == dir) {
            return Ok(());
        }
        self.held = None;
        // The folder may be a link the user made (e.g. a cache moved to another
        // drive), so the real one is held.
        let Some(real) = self.real.get(dir) else {
            return Ok(());
        };
        let lock = guard::lock_dir(real)?;
        if dir.canonicalize()? != *real {
            return Err(std::io::Error::other("the folder was replaced by another one"));
        }
        self.held = Some((dir.to_path_buf(), lock));
        Ok(())
    }
}

/// The file or folder a command changes.
fn target(cmd: &Command) -> Option<&Path> {
    match cmd {
        Command::Delete { path, .. }
        | Command::RemoveEmptyDir { path }
        | Command::Truncate { path }
        | Command::Vacuum { path }
        | Command::Json { path, .. }
        | Command::Ini { path, .. }
        | Command::Office { path } => Some(path),
        _ => None,
    }
}

/// Run (or preview) a single command. `Ok(None)` means "nothing to report".
/// Failures inside a deleted folder go to `cx.failed`; the rest of it is still cleaned.
fn run_command(cmd: &Command, cx: &mut Context) -> Result<Option<Line>, Fail> {
    if let Some(path) = target(cmd) {
        if cx.excludes.covers(path) {
            return Ok(None);
        }
        if guard::protected(path) {
            return Err(Fail::other(path, "protected, not deleted"));
        }
        if cx.delete {
            cx.parents.hold(path).map_err(|e| Fail::new(path, e))?;
        }
    }
    match cmd {
        Command::Delete { path, shred, .. } => {
            let how = if *shred { How::Shred } else { cx.how };
            let line = |size, files, label: &str| {
                Ok(Some(Line {
                    size,
                    label: label.to_string(),
                    path: path.display().to_string(),
                    files,
                    special: false,
                }))
            };
            if !cx.delete {
                return line(cx.size, 0, "To be deleted");
            }
            let done = if how == How::Trash { "To recycle bin" } else { "Deleted" };
            let whole = how == How::Trash && !cx.excludes.any_in(path);
            if is_real_dir(path) && !whole {
                let stats = delete_tree(path, how, cx.excludes, cx.abort, THREADS);
                cx.failed.extend(stats.failed);
                if stats.files == 0 && !stats.removed {
                    return Ok(None);
                }
                // An empty folder still counts as one deleted item.
                return line(stats.bytes, stats.files.max(1), done);
            }
            let size = path_size(path, cx.excludes);
            delete_file(path, how).map_err(|e| Fail::new(path, e))?;
            line(size, 1, done)
        }
        Command::RemoveEmptyDir { path } => {
            if cx.delete {
                // Not empty means something in it was spared.
                let _ = std::fs::remove_dir(path);
            }
            Ok(None)
        }
        Command::Truncate { path } => {
            let size = path_size(path, cx.excludes);
            if cx.delete {
                OpenOptions::new()
                    .write(true)
                    .open(path)
                    .and_then(|f| f.set_len(0))
                    .map_err(|e| Fail::new(path, e))?;
            }
            Ok(Some(Line {
                size,
                label: "Truncate".to_string(),
                path: path.display().to_string(),
                files: cx.delete as u64,
                special: false,
            }))
        }
        Command::Vacuum { path } => {
            file_mutation(path, cx, "Vacuum", |p| crate::actions::special::vacuum(p))
        }
        Command::Json { path, address } => file_mutation(path, cx, "Clean file", |p| {
            crate::actions::special::clean_json(p, address)
        }),
        Command::Ini {
            path,
            section,
            parameter,
        } => file_mutation(path, cx, "Clean file", |p| {
            crate::actions::special::clean_ini(p, section, parameter.as_deref())
        }),
        Command::Office { path } => file_mutation(path, cx, "Clean file", |p| {
            crate::actions::special::clean_office_registrymodifications(p)
        }),
        Command::Process { cmd, wait, measure } => {
            let measured = || measure.as_ref().map_or(0, |dir| path_size(dir, &Excludes::default()));
            let mut size = measured();
            if cx.delete {
                crate::actions::special::run_process(cmd, *wait)
                    .map_err(|e| Fail::other(Path::new(cmd), e))?;
                size = size.saturating_sub(measured());
            }
            Ok(Some(Line {
                size,
                label: format!("Run external command: {cmd}"),
                path: String::new(),
                files: 0,
                special: true,
            }))
        }
        Command::Clipboard => {
            if cx.delete {
                system::empty_clipboard().map_err(|e| Fail::other(Path::new("clipboard"), e))?;
            }
            Ok(Some(Line {
                size: 0,
                label: "Clipboard".to_string(),
                path: String::new(),
                files: 0,
                special: true,
            }))
        }
        Command::RecycleBin => {
            let size = system::recycle_bin_size();
            if cx.delete {
                system::empty_recycle_bin().map_err(|e| Fail::other(Path::new("recycle bin"), e))?;
            }
            Ok(Some(Line {
                size,
                label: if cx.delete { "Emptied recycle bin" } else { "Empty recycle bin" }.to_string(),
                path: String::new(),
                files: 0,
                special: true,
            }))
        }
        Command::Winreg { keyname, valuename } => run_winreg(keyname, valuename, cx.delete)
            .map_err(|e| Fail::other(Path::new(keyname), e)),
        Command::ShellNotify => {
            if cx.delete {
                crate::actions::winreg::shell_change_notify();
            }
            Ok(None) // hidden operation; nothing to list
        }
    }
}

/// Perform an in-place file mutation and report the bytes recovered
/// (size before − size after). Previews report nothing, matching BleachBit's
/// `Command.Function` which has no preview for these.
fn file_mutation<F>(path: &Path, cx: &Context, label: &str, op: F) -> Result<Option<Line>, Fail>
where
    F: FnOnce(&Path) -> Result<(), String>,
{
    if !cx.delete {
        return Ok(None);
    }
    if cx.open {
        return Err(Fail {
            kind: FailKind::Busy,
            path: path.to_path_buf(),
            text: "the program is running".to_string(),
        });
    }
    let size = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
    let oldsize = size(path);
    op(path).map_err(|e| Fail::other(path, e))?;
    Ok(Some(Line {
        size: oldsize.saturating_sub(size(path)),
        label: label.to_string(),
        path: path.display().to_string(),
        files: 0,
        special: true,
    }))
}

fn run_winreg(keyname: &str, valuename: &str, delete: bool) -> Result<Option<Line>, String> {
    use crate::actions::winreg;
    let (display, affected) = if !valuename.is_empty() {
        let affected = if delete {
            winreg::delete_value(keyname, valuename)?
        } else {
            winreg::value_exists(keyname, valuename)
        };
        (format!("{keyname}<{valuename}>"), affected)
    } else {
        let affected = if delete {
            winreg::delete_key(keyname)?
        } else {
            winreg::key_exists(keyname)
        };
        (keyname.to_string(), affected)
    };
    Ok(affected.then(|| Line {
        size: 0,
        label: "Delete registry key".to_string(),
        path: display,
        files: 0,
        special: true,
    }))
}

/// What [`delete_tree`] managed to do.
#[derive(Default)]
struct TreeStats {
    files: u64,
    bytes: u64,
    /// One entry per file or folder that could not be removed.
    failed: Vec<Fail>,
    /// Whether the directory itself was removed.
    removed: bool,
    /// Something stays in the directory.
    kept: bool,
}

impl TreeStats {
    fn add(&mut self, other: TreeStats) {
        self.files += other.files;
        self.bytes += other.bytes;
        self.failed.extend(other.failed);
        self.kept |= other.kept;
    }
}

/// Delete a directory with everything in it, skipping entries that cannot be
/// removed. `std::fs::remove_dir_all` is not used because it stops at the first
/// file in use, leaving most of a running app's cache behind. Links are removed,
/// never followed.
fn delete_tree(
    dir: &Path,
    how: How,
    excludes: &Excludes,
    abort: &AtomicBool,
    threads: usize,
) -> TreeStats {
    let mut stats = TreeStats::default();
    let listed = guard::lock_dir(dir)
        .and_then(|lock| Ok((lock, std::fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?)));
    let (lock, entries) = match listed {
        Ok(listed) => listed,
        Err(e) => {
            stats.failed.push(Fail::new(dir, e));
            stats.kept = true;
            return stats;
        }
    };

    let delete_entry = |entry: std::fs::DirEntry, threads: usize| -> TreeStats {
        let mut stats = TreeStats::default();
        let path = entry.path();
        if abort.load(Ordering::Relaxed) || excludes.covers(&path) {
            stats.kept = true;
            return stats;
        }
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            stats = delete_tree(&path, how, excludes, abort, threads);
            stats.kept = !stats.removed;
            return stats;
        }
        let size = entry.metadata().map_or(0, |m| disk_len(&path, &m));
        match delete_file(&path, how) {
            Ok(()) => {
                stats.files = 1;
                stats.bytes = size;
            }
            Err(e) => {
                stats.failed.push(Fail::new(&path, e));
                stats.kept = true;
            }
        }
        stats
    };

    // Split the work at the first level that has enough of it.
    if threads > 1 && entries.len() >= threads * 2 {
        let queue = Mutex::new(entries.into_iter());
        let next = || queue.lock().unwrap().next();
        let work = || {
            let mut stats = TreeStats::default();
            while let Some(entry) = next() {
                stats.add(delete_entry(entry, 1));
            }
            stats
        };
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
            for worker in workers {
                stats.add(worker.join().expect("delete thread"));
            }
        });
    } else {
        for entry in entries {
            stats.add(delete_entry(entry, threads));
        }
    }

    drop(lock);
    // A folder that still holds something was already explained by its contents.
    if !stats.kept {
        match std::fs::remove_dir(dir) {
            Ok(()) => stats.removed = true,
            Err(e) => {
                stats.failed.push(Fail::new(dir, e));
                stats.kept = true;
            }
        }
    }
    stats
}

/// Delete a file or symlink. [`How::Shred`] overwrites a regular file's contents with
/// zeros first; that removes the data path but is not a forensic-grade wipe.
fn delete_file(path: &Path, how: How) -> std::io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    let ft = meta.file_type();

    match how {
        How::Trash if !ft.is_symlink() => return system::to_recycle_bin(path),
        How::Shred if ft.is_file() => overwrite_zeros(path, meta.len())?,
        _ => {}
    }

    // Files and symlinks (including directory symlinks on Windows) go here.
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(_) if ft.is_symlink() => std::fs::remove_dir(path),
        Err(e) => Err(e),
    }
}

fn overwrite_zeros(path: &Path, len: u64) -> std::io::Result<()> {
    let mut f = OpenOptions::new().write(true).open(path)?;
    f.seek(SeekFrom::Start(0))?;
    let zeros = [0u8; 64 * 1024];
    let mut remaining = len;
    while remaining > 0 {
        let chunk = remaining.min(zeros.len() as u64) as usize;
        f.write_all(&zeros[..chunk])?;
        remaining -= chunk as u64;
    }
    f.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleaner::cleanerml::parse_str;
    use std::os::windows::fs::OpenOptionsExt;

    /// An empty folder for one test.
    fn fixture(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("bbrust_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn put(path: PathBuf) -> PathBuf {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, [0u8; 10]).unwrap();
        path
    }

    /// Run one `<action>` on real files. Returns the totals and the measured size.
    fn run(action: &str, mode: Mode) -> Totals {
        let xml = format!(
            "<cleaner id='t'><label>T</label><description>d</description><option id='cache'>\
             <label>O</label><description>d</description>{action}</option></cleaner>"
        );
        let backends = Backends { cleaners: vec![parse_str(&xml).unwrap()] };
        let sel = Selection { cleaner: "t".into(), option: "cache".into() };
        let running = spawn(collect(&backends, &[sel]), mode);
        let done = running.events.iter().find_map(|e| match e {
            WorkerEvent::Done(t) => Some(t),
            _ => None,
        });
        done.unwrap()
    }

    fn clean() -> Mode {
        Mode { delete: true, ..Default::default() }
    }

    #[test]
    fn folder_delete_skips_file_in_use() {
        let root = fixture("tree");
        for d in ["a", "b", "c"] {
            for n in 0..30 {
                put(root.join(d).join(n.to_string()));
            }
        }
        // A read-only file must not get in the way.
        let ro = root.join("a").join("0");
        let mut perm = std::fs::metadata(&ro).unwrap().permissions();
        perm.set_readonly(true);
        std::fs::set_permissions(&ro, perm).unwrap();

        let busy = root.join("b").join("1");
        let handle = OpenOptions::new().read(true).share_mode(0).open(&busy).unwrap();

        let action = format!("<action command='delete' search='file' path='{}'/>", root.display());
        let t = run(&action, clean());
        assert_eq!((t.files, t.bytes, t.busy, t.errors()), (89, 890, 1, 1));
        assert_eq!(t.holders.len(), 1, "{:?}", t.holders);
        assert!(t.free.is_some());
        assert!(busy.exists() && !root.join("a").exists() && !root.join("c").exists());

        drop(handle);
        let t = run(&action, clean());
        assert_eq!((t.files, t.bytes, t.errors()), (1, 10, 0));
        assert!(!root.exists());
    }

    #[test]
    fn preview_counts_nested_folders_once_and_deletes_nothing() {
        let root = fixture("nested");
        put(root.join("a/b/c/1"));
        put(root.join("a/2"));
        for search in ["walk.all", "walk.top", "walk.files"] {
            let action = format!("<action command='delete' search='{search}' path='{}'/>", root.display());
            assert_eq!(run(&action, Mode::default()).bytes, 20, "{search}");
        }
        assert!(root.join("a/b/c/1").exists());
        let action = format!("<action command='delete' search='walk.all' path='{}'/>", root.display());
        assert_eq!(run(&action, clean()).files, 2);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
        std::fs::remove_dir(&root).unwrap();
    }

    #[test]
    fn excluded_and_filtered_files_survive() {
        let root = fixture("keep");
        let keep = put(root.join("a/keep/1"));
        let memory = put(root.join("p/memory/note.md"));
        let gone = put(root.join("a/2"));
        let gone_too = put(root.join("p/chat"));
        let mode = Mode {
            excludes: Excludes::new(&[root.join("a/keep").display().to_string()]),
            ..clean()
        };
        // Excluded folder inside a folder that is deleted as a whole.
        let action = format!("<action command='delete' search='walk.all' path='{}\\a'/>", root.display());
        let t = run(&action, mode);
        assert_eq!((t.files, t.errors()), (1, 0));
        assert!(keep.exists() && !gone.exists());
        // A folder matched by the walk must not take filtered files along.
        let action = format!(
            "<action command='delete' search='walk.all' path='{}\\p' nwholeregex='[\\\\/]memory[\\\\/]'/>",
            root.display()
        );
        assert_eq!(run(&action, clean()).errors(), 0);
        assert!(memory.exists() && !gone_too.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn age_limit_and_database_journals() {
        let root = fixture("age");
        let fresh = put(root.join("fresh.tmp"));
        let journal = put(root.join("db/000003.log"));
        put(root.join("db/CURRENT"));
        let log = put(root.join("db/app.log"));
        // An old date from an archive does not make a just created file old.
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(1_000_000);
        File::options().write(true).open(&fresh).unwrap().set_modified(old).unwrap();
        let action = |hours| {
            format!("<action command='delete' search='walk.files' path='{}' regex='tmp$' older_than_hours='{hours}'/>", root.display())
        };
        assert_eq!(run(&action(24), clean()).files, 0);
        assert_eq!(run(&action(0), clean()).files, 1);
        let action = format!("<action command='delete' search='glob' path='{}\\db\\*.log'/>", root.display());
        assert_eq!(run(&action, clean()).files, 1);
        assert!(journal.exists() && !log.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn swapped_folder_is_not_followed() {
        let root = fixture("swap");
        let precious = put(root.join("precious/file"));
        let found = put(root.join("cache/file"));
        let abort = AtomicBool::new(false);
        let excludes = Excludes::default();
        let mut cx = Context {
            delete: true,
            excludes: &excludes,
            how: How::Delete,
            open: false,
            abort: &abort,
            failed: Vec::new(),
            parents: Parents::default(),
            size: 0,
        };
        cx.parents.remember(&found);
        // Between the search and the delete the folder turns into a link elsewhere.
        std::fs::rename(root.join("cache"), root.join("moved")).unwrap();
        let link = system::hidden("cmd")
            .args(["/c", "mklink", "/J"])
            .args([root.join("cache"), root.join("precious")])
            .output()
            .unwrap();
        assert!(link.status.success());
        let cmd = Command::Delete { path: found, shred: false, meta: None };
        assert!(run_command(&cmd, &mut cx).is_err());
        // A link found inside a deleted folder is removed, not followed.
        let stats = delete_tree(&root.join("cache"), How::Delete, &excludes, &abort, 1);
        assert_eq!((stats.files, stats.failed.len()), (0, 1));
        assert!(precious.exists());
        std::fs::remove_dir(root.join("cache")).unwrap();
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn protected_paths_are_refused() {
        let t = run("<action command='delete' search='file' path='%USERPROFILE%\\Documents'/>", Mode::default());
        assert_eq!((t.bytes, t.other), (0, 1));
        let t = run("<action command='delete' search='walk.all' path='%USERPROFILE%'/>", Mode::default());
        assert_eq!((t.bytes, t.errors()), (0, 0));
    }
}
