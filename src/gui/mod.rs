//! The egui/eframe graphical interface.
//!
//! The whole point of the fork: cleaning runs on the [`crate::worker`] thread and
//! streams events over a channel, which this UI drains once per frame. The UI
//! thread therefore never blocks — no more "виснет".

#[cfg(test)]
mod shot;
mod theme;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;

use crate::category::{self, Category};
use crate::cleaner::Backends;
use crate::guard::Excludes;
use crate::history;
use crate::i18n::{size_text, t, tr_cleaner, Key, Lang};
use crate::risk::{self, Risk};
use crate::schedule::{self, Schedule};
use crate::worker::{self, FailKind, Mode, Selection, Totals, WorkerEvent};

/// Identifier of one selectable option: `(cleaner_id, option_id)`.
type OptKey = (String, String);

/// A category and the cleaners under it (display-ready, built once at startup).
struct CategoryView {
    category: Category,
    cleaners: Vec<CleanerView>,
}

/// A flattened, display-ready view of a cleaner, built once at startup so the
/// tree can be drawn without borrowing `backends` while mutating selection state.
struct CleanerView {
    id: String,
    name: String,
    processes: Vec<String>,
    options: Vec<OptView>,
}

struct OptView {
    id: String,
    name: String,
    description: String,
    warning: Option<String>,
    risk: Risk,
    admin: bool,
}

impl OptView {
    /// What the option removes, in plain words.
    fn explain<'a>(&'a self, lang: Lang, cleaner: &str) -> &'a str {
        risk::explain(lang, cleaner, &self.id).unwrap_or_else(|| tr_cleaner(lang, &self.description))
    }
}

/// What the main area shows.
#[derive(Clone, Copy, PartialEq)]
enum View {
    All,
    Category(Category),
    Log,
    Settings,
}

/// Outcome of the last finished run, shown above the list.
struct Summary {
    totals: Totals,
    deleted: bool,
}

/// One line of the action log, tagged so errors can be coloured and filtered.
struct LogLine {
    text: String,
    error: bool,
}

/// Flatten loaded cleaners into category-grouped views for rendering. Options
/// with no runnable actions and empty categories are dropped.
/// `hidden`: ids of the cleaners to leave out.
fn build_tree(backends: &Backends, hidden: &HashSet<String>) -> Vec<CategoryView> {
    let mut tree: Vec<CategoryView> = Category::ALL
        .into_iter()
        .map(|category| CategoryView { category, cleaners: Vec::new() })
        .collect();
    for c in backends.cleaners.iter().filter(|c| !hidden.contains(&c.id)) {
        let options: Vec<OptView> = c
            .options
            .iter()
            .filter(|o| !o.actions.is_empty())
            .map(|o| OptView {
                id: o.id.clone(),
                name: o.name.clone(),
                description: o.description.clone(),
                // The explanation says the same.
                warning: o.warning.clone().filter(|_| o.id != "passwords"),
                risk: o.risk,
                admin: o.admin,
            })
            .collect();
        if options.is_empty() {
            continue;
        }
        let category = category::for_id(&c.id);
        if let Some(group) = tree.iter_mut().find(|g| g.category == category) {
            group.cleaners.push(CleanerView {
                id: c.id.clone(),
                name: c.name.clone(),
                processes: c.processes.clone(),
                options,
            });
        }
    }
    tree.retain(|g| !g.cleaners.is_empty());
    tree
}

pub fn run(explicit_dir: Option<PathBuf>) -> eframe::Result<()> {
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size([1040.0, 720.0])
        .with_min_inner_size([760.0, 480.0]);
    // Window/taskbar icon for the running app (separate from the .exe icon).
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon.png")) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "bbrust",
        options,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            let mut app = BbApp::new(explicit_dir);
            app.logo = theme::logo(&cc.egui_ctx);
            app.search_absent(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
}

struct BbApp {
    backends: Backends,
    /// Explicit `--cleaners-dir` override (rare); `None` uses the embedded set.
    explicit_dir: Option<PathBuf>,
    /// The user's custom cleaners directory (overlays the embedded set by id).
    custom_dir: PathBuf,
    /// Pre-flattened, category-grouped tree for rendering.
    tree: Vec<CategoryView>,
    lang: Lang,
    /// Set when settings change so they get saved at the end of the frame.
    dirty: bool,
    selected: BTreeSet<OptKey>,
    /// Per-option recovered size from the last preview.
    sizes: HashMap<OptKey, u64>,
    log: Vec<LogLine>,
    /// Substring filter for the log (case-insensitive); empty shows everything.
    log_filter: String,
    /// When set, only error lines are shown.
    errors_only: bool,
    status: String,
    progress: f32,
    really_delete: bool,
    confirm_clean: bool,
    view: View,
    /// Ids of the cleaners whose options are unfolded.
    open: HashSet<String>,
    /// Category cards the user folded; all are unfolded at first.
    folded: HashSet<u8>,
    summary: Option<Summary>,
    /// Ids of what is being cleaned, for the history.
    run_what: Vec<String>,
    /// Files and folders that are never cleaned.
    exclude: Vec<String>,
    personal_for_good: bool,
    /// Asked from the Task Scheduler when the settings are first opened.
    schedule: Option<Schedule>,
    is_admin: bool,
    /// Ticked programs that were open when the confirm dialog came up: `(id, name)`.
    open_now: Vec<(String, String)>,
    skip_open: bool,
    /// Past cleanings; loaded when first shown.
    history: Option<Vec<history::Entry>>,
    show_history: bool,
    logo: Option<eframe::egui::TextureHandle>,
    /// Cleaners of programs that are not on this computer; found in the background.
    absent: HashSet<String>,
    absent_search: Option<Receiver<HashSet<String>>>,
    show_absent: bool,
    /// How adding a custom cleaner went, shown in the settings.
    custom_note: Option<Key>,
    schedule_failed: bool,

    // Live worker handles (None when idle).
    events: Option<Receiver<WorkerEvent>>,
    abort: Option<Arc<AtomicBool>>,
    handle: Option<JoinHandle<()>>,
}

impl BbApp {
    /// Build the registry: embedded default set as the base, plus the custom dir
    /// (and an explicit `--cleaners-dir` override if one was given).
    fn load(explicit_dir: &Option<PathBuf>, custom_dir: &Path) -> Backends {
        let mut overlay: Vec<PathBuf> = Vec::new();
        if let Some(dir) = explicit_dir {
            overlay.push(dir.clone());
        }
        overlay.push(custom_dir.to_path_buf());
        Backends::load_default(&overlay)
    }

    fn new(explicit_dir: Option<PathBuf>) -> Self {
        let custom_dir = crate::config::custom_cleaners_dir();
        let cfg = crate::config::Config::load();
        let lang = crate::config::lang_from_str(&cfg.language);

        let backends = Self::load(&explicit_dir, &custom_dir);
        let count = backends.cleaners.len();
        let tree = build_tree(&backends, &HashSet::new());

        // Restore remembered selections, keeping only ones that still exist.
        let mut selected = BTreeSet::new();
        for sel in &cfg.selected {
            let option = backends.get(&sel.cleaner).and_then(|c| c.option(&sel.option));
            if option.is_some_and(|o| {
                !o.actions.is_empty() && (cfg.version >= crate::config::VERSION || !o.risk.by_hand())
            }) {
                selected.insert((sel.cleaner.clone(), sel.option.clone()));
            }
        }

        BbApp {
            backends,
            explicit_dir,
            custom_dir,
            tree,
            lang,
            dirty: false,
            selected,
            sizes: HashMap::new(),
            log: Vec::new(),
            log_filter: String::new(),
            errors_only: false,
            status: format!("{count} {}", t(lang, Key::CleanersLoaded)),
            progress: 0.0,
            really_delete: false,
            confirm_clean: false,
            view: View::All,
            open: HashSet::new(),
            folded: HashSet::new(),
            summary: None,
            run_what: Vec::new(),
            exclude: cfg.exclude,
            personal_for_good: cfg.personal_for_good,
            schedule: None,
            is_admin: crate::actions::system::is_admin(),
            open_now: Vec::new(),
            skip_open: false,
            history: None,
            show_history: false,
            logo: None,
            absent: HashSet::new(),
            absent_search: None,
            show_absent: false,
            custom_note: None,
            schedule_failed: false,
            events: None,
            abort: None,
            handle: None,
        }
    }

    /// Reload cleaners from disk (bundled + custom) and rebuild the tree,
    /// preserving the current selection.
    fn reload(&mut self) {
        self.backends = Self::load(&self.explicit_dir, &self.custom_dir);
        self.absent.clear();
        self.rebuild_tree();
        self.selected.retain(|(c, o)| {
            self.backends
                .get(c)
                .and_then(|cl| cl.option(o))
                .is_some()
        });
    }

    fn rebuild_tree(&mut self) {
        let nothing = HashSet::new();
        let hidden = if self.show_absent { &nothing } else { &self.absent };
        self.tree = build_tree(&self.backends, hidden);
        if let View::Category(c) = self.view {
            if self.tree.iter().all(|g| g.category != c) {
                self.view = View::All;
            }
        }
    }

    /// Look in the background which programs are on this computer. The user's own
    /// cleaners are always shown.
    fn search_absent(&mut self, ctx: &eframe::egui::Context) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.absent_search = Some(rx);
        let cleaners = self.backends.cleaners.clone();
        let custom = self.custom_dir.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let own = Backends::load_from_dir(&custom);
            let absent = cleaners.iter().filter(|c| own.get(&c.id).is_none() && !c.is_present());
            let _ = tx.send(absent.map(|c| c.id.clone()).collect());
            ctx.request_repaint();
        });
    }

    /// Save language + selections to the config file.
    fn save_config(&self) {
        let cfg = crate::config::Config {
            language: crate::config::lang_to_str(self.lang).to_string(),
            exclude: self.exclude.clone(),
            personal_for_good: self.personal_for_good,
            version: crate::config::VERSION,
            selected: self
                .selected
                .iter()
                .map(|(c, o)| crate::config::Sel {
                    cleaner: c.clone(),
                    option: o.clone(),
                })
                .collect(),
        };
        cfg.save();
    }

    /// Let the user pick a CleanerML `.xml`, validate it, copy it into the custom
    /// cleaners directory, and reload. Custom cleaners can delete arbitrary files,
    /// hence the warning shown next to the button.
    fn add_custom_cleaner(&mut self, ctx: &eframe::egui::Context) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("CleanerML", &["xml"])
            .pick_file()
        else {
            return;
        };
        let usable = crate::cleaner::cleanerml::parse_file(&path).is_ok_and(|c| c.is_usable());
        let name = path.file_name().unwrap_or("custom.xml".as_ref());
        let added = usable
            && std::fs::create_dir_all(&self.custom_dir).is_ok()
            && std::fs::copy(&path, self.custom_dir.join(name)).is_ok();
        if added {
            self.reload();
            self.search_absent(ctx);
        }
        self.custom_note = Some(if added { Key::CustomAdded } else { Key::CustomInvalid });
    }

    /// Open the custom cleaners folder in Explorer.
    fn open_custom_folder(&self) {
        let _ = std::fs::create_dir_all(&self.custom_dir);
        let _ = std::process::Command::new(crate::util::expand_env_command("%WINDIR%\\explorer.exe"))
            .arg(&self.custom_dir)
            .spawn();
    }

    fn running(&self) -> bool {
        self.events.is_some()
    }

    fn tr(&self, key: Key) -> &'static str {
        t(self.lang, key)
    }

    /// Begin a preview or clean of the current selection. A preview with nothing ticked
    /// measures everything in the current view.
    fn start_run(&mut self, really_delete: bool) {
        let mut keys: Vec<OptKey> = self.ticked().collect();
        if really_delete && self.skip_open {
            keys.retain(|(c, _)| !self.open_now.iter().any(|(open, _)| open == c));
        }
        if !really_delete && keys.is_empty() {
            let view = if self.view == View::Log { View::All } else { self.view };
            keys = self.options_in(view).map(|(key, _)| key).collect();
        }
        let selections: Vec<Selection> = keys
            .into_iter()
            .map(|(cleaner, option)| Selection { cleaner, option })
            .collect();

        let ops = worker::collect(&self.backends, &selections);
        if ops.is_empty() {
            self.status = self.tr(Key::NothingSelected).to_string();
            return;
        }

        self.really_delete = really_delete;
        self.log.clear();
        self.summary = None;
        self.progress = 0.0;
        if really_delete {
            self.sizes.retain(|(c, o), _| !ops.iter().any(|op| op.cleaner == *c && op.option == *o));
        }
        self.run_what = ops.iter().map(|op| format!("{}.{}", op.cleaner, op.option)).collect();

        let mode = Mode {
            delete: really_delete,
            excludes: Excludes::new(&self.exclude),
            trash_personal: !self.personal_for_good,
        };
        let running = worker::spawn(ops, mode);
        self.events = Some(running.events);
        self.abort = Some(running.abort);
        self.handle = Some(running.handle);
    }

    /// Every ticked option, without those of programs that are not shown.
    fn ticked(&self) -> impl Iterator<Item = OptKey> + '_ {
        self.options_in(View::All).map(|(key, _)| key).filter(|key| self.selected.contains(key))
    }

    /// Every option listed in `view`, with its risk.
    fn options_in(&self, view: View) -> impl Iterator<Item = (OptKey, Risk)> + '_ {
        self.tree
            .iter()
            .filter(move |c| shows(view, c.category))
            .flat_map(|c| &c.cleaners)
            .flat_map(|c| c.options.iter().map(|o| ((c.id.clone(), o.id.clone()), o.risk)))
    }

    /// Show the confirm dialog, with the ticked programs that are open right now.
    fn ask_to_clean(&mut self) {
        let running = crate::actions::system::running_programs();
        self.open_now = self
            .tree
            .iter()
            .flat_map(|c| &c.cleaners)
            .filter(|c| self.selected.iter().any(|(id, _)| *id == c.id))
            .filter(|c| c.processes.iter().any(|p| running.contains(p)))
            .map(|c| (c.id.clone(), tr_cleaner(self.lang, &c.name).to_string()))
            .collect();
        self.skip_open = false;
        self.confirm_clean = true;
    }

    fn request_abort(&self) {
        if let Some(flag) = &self.abort {
            flag.store(true, Ordering::Relaxed);
        }
    }

    /// Drain all pending worker events; return whether the run finished.
    fn pump_events(&mut self) -> bool {
        let mut batch = Vec::new();
        let mut finished = false;
        if let Some(rx) = &self.events {
            loop {
                match rx.try_recv() {
                    Ok(ev) => batch.push(ev),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        finished = true;
                        break;
                    }
                }
            }
        }
        for ev in batch {
            if self.handle_event(ev) {
                finished = true;
            }
        }
        finished
    }

    /// Apply one event to the UI state. Returns true on the terminal `Done` event.
    fn handle_event(&mut self, ev: WorkerEvent) -> bool {
        match ev {
            WorkerEvent::Progress(p) => self.progress = p,
            WorkerEvent::Status(label) => {
                let key = if self.really_delete { Key::Cleaning } else { Key::Previewing };
                self.status = format!("{}: {}", self.tr(key), self.localize_label(&label));
            }
            WorkerEvent::Line(line) => {
                let text = self.describe(&line);
                self.log.push(LogLine { text, error: false });
            }
            WorkerEvent::Fail(fail) => {
                let path = fail.path.display();
                let text = match fail.kind {
                    FailKind::Busy => format!("{}: {path}", self.tr(Key::Busy)),
                    FailKind::Denied => format!("{}: {path}", self.tr(Key::Denied)),
                    FailKind::Other => format!("{}: {path}: {}", self.tr(Key::OtherError), fail.text),
                };
                self.log.push(LogLine { text, error: true });
            }
            WorkerEvent::ItemSize {
                cleaner,
                option,
                size,
            } => {
                self.sizes.insert((cleaner, option), size);
            }
            WorkerEvent::Done(totals) => {
                self.append_summary(&totals);
                if self.really_delete {
                    history::record(&totals, std::mem::take(&mut self.run_what));
                    self.history = None;
                }
                self.summary = Some(Summary { totals, deleted: self.really_delete });
                self.progress = 1.0;
                self.status = self.tr(Key::Ready).to_string();
                return true;
            }
        }
        false
    }

    /// "Deleted 1.2 MB C:\..."
    fn describe(&self, line: &worker::Line) -> String {
        let (key, rest) = match line.label.as_str() {
            "To be deleted" => (Key::ToDelete, ""),
            "Deleted" | "Truncate" => (Key::Deleted, ""),
            "To recycle bin" => (Key::ToBin, ""),
            "Emptied recycle bin" => (Key::Emptied, ""),
            "Empty recycle bin" => (Key::ToEmpty, ""),
            "Delete registry key" => (Key::RegKey, ""),
            "Vacuum" => (Key::Compacted, ""),
            "Clean file" => (Key::FileCleaned, ""),
            "Clipboard" => (Key::ClipboardLine, ""),
            other => (Key::CommandLine, other.split_once(": ").map_or(other, |(_, cmd)| cmd)),
        };
        let mut text = self.tr(key).to_string();
        if line.size > 0 {
            text += &format!(" {}", size_text(self.lang, line.size));
        }
        for part in [rest, &line.path] {
            if !part.is_empty() {
                text += &format!("  {part}");
            }
        }
        text
    }

    /// Translate `<cleaner> — <option>` as sent by the worker.
    fn localize_label(&self, label: &str) -> String {
        let parts: Vec<&str> = label.split(" — ").map(|p| tr_cleaner(self.lang, p)).collect();
        parts.join(" — ")
    }

    /// "In use: 8 (Telegram) · Access denied: 2"
    fn describe_errors(&self, totals: &Totals) -> String {
        let mut parts = Vec::new();
        if totals.busy > 0 {
            let mut text = format!("{}: {}", self.tr(Key::Busy), totals.busy);
            if !totals.holders.is_empty() {
                text += &format!(" ({})", totals.holders.join(", "));
            }
            parts.push(text);
        }
        if totals.denied > 0 {
            parts.push(format!("{}: {}", self.tr(Key::Denied), totals.denied));
        }
        if totals.other > 0 {
            parts.push(format!("{}: {}", self.tr(Key::Errors), totals.other));
        }
        parts.join(" · ")
    }

    fn append_summary(&mut self, totals: &Totals) {
        let deleted = self.really_delete;
        let disk_key = if deleted { Key::DiskRecovered } else { Key::DiskToRecover };
        let mut lines = vec![
            (String::new(), false),
            (format!("{}: {}", self.tr(disk_key), size_text(self.lang, totals.bytes)), false),
        ];
        // A preview does not count the files inside whole folders.
        if deleted {
            lines.push((format!("{}: {}", self.tr(Key::FilesDeleted), totals.files), false));
        }
        if totals.special > 0 {
            lines.push((format!("{}: {}", self.tr(Key::SpecialOps), totals.special), false));
        }
        if totals.errors() > 0 {
            // Red too, so it shows under the "errors only" filter.
            lines.push((self.describe_errors(totals), true));
        }
        if totals.aborted {
            lines.push((self.tr(Key::Aborted).to_string(), false));
        }
        self.log.extend(lines.into_iter().map(|(text, error)| LogLine { text, error }));
    }

    fn finish(&mut self) {
        self.events = None;
        self.abort = None;
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }

    /// Leave ticked exactly the options of the current view that `wanted` accepts.
    fn select(&mut self, wanted: impl Fn(Risk) -> bool) {
        self.dirty = true;
        let options: Vec<_> = self.options_in(self.view).collect();
        for (key, risk) in options {
            if wanted(risk) {
                self.selected.insert(key);
            } else {
                self.selected.remove(&key);
            }
        }
    }
}

/// The options under one checkbox: those of a category or of a cleaner.
struct Group {
    /// What the checkbox ticks: everything but personal data (or everything, when a
    /// cleaner has nothing else).
    regular: Vec<OptKey>,
    personal: Vec<OptKey>,
    ticked: usize,
    all: bool,
    size: u64,
    lang: Lang,
}

impl Group {
    fn of<'a>(
        cleaners: impl ExactSizeIterator<Item = &'a CleanerView>,
        selected: &BTreeSet<OptKey>,
        sizes: &HashMap<OptKey, u64>,
        lang: Lang,
    ) -> Group {
        let single = cleaners.len() == 1;
        let (mut regular, mut personal) = (Vec::new(), Vec::new());
        for cleaner in cleaners {
            for o in &cleaner.options {
                let list = if o.risk.by_hand() { &mut personal } else { &mut regular };
                list.push((cleaner.id.clone(), o.id.clone()));
            }
        }
        if regular.is_empty() && single {
            std::mem::swap(&mut regular, &mut personal);
        }
        let keys = || regular.iter().chain(&personal);
        let ticked = keys().filter(|k| selected.contains(*k)).count();
        let size = keys().filter_map(|k| sizes.get(k)).sum();
        let all = !regular.is_empty() && regular.iter().all(|k| selected.contains(k));
        Group { regular, personal, ticked, all, size, lang }
    }

    fn partial(&self) -> bool {
        self.ticked > 0 && !self.all
    }

    /// Tick the regular options, or untick everything when they all are.
    fn toggle(&self, selected: &mut BTreeSet<OptKey>) {
        if self.all {
            selected.retain(|k| !self.regular.contains(k) && !self.personal.contains(k));
        } else {
            selected.extend(self.regular.iter().cloned());
        }
    }

    /// Size and `ticked/total` at the right edge of the row.
    fn draw_counts(&self, ui: &mut eframe::egui::Ui, size: f32) {
        use eframe::egui::{Align, Layout};
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let total = self.regular.len() + self.personal.len();
            ui.label(theme::small(format!("{}/{total}", self.ticked)));
            if self.size > 0 {
                ui.label(theme::strong(size_text(self.lang, self.size), size));
            }
        });
    }
}

/// Whether `category` is listed in `view`.
fn shows(view: View, category: Category) -> bool {
    match view {
        View::All => true,
        View::Category(c) => c == category,
        View::Log | View::Settings => false,
    }
}

impl eframe::App for BbApp {
    fn update(&mut self, ctx: &eframe::egui::Context, _frame: &mut eframe::Frame) {
        if let Some(Ok(absent)) = self.absent_search.as_ref().map(|rx| rx.try_recv()) {
            self.absent_search = None;
            self.absent = absent;
            self.rebuild_tree();
        }
        if self.running() {
            if self.pump_events() {
                self.finish();
            }
            // Keep the frame loop alive so we keep draining the channel.
            ctx.request_repaint();
        }

        self.draw(ctx);

        // Persist settings if anything changed this frame.
        if self.dirty {
            self.save_config();
            self.dirty = false;
        }
    }
}

impl BbApp {
    fn draw(&mut self, ctx: &eframe::egui::Context) {
        use eframe::egui::{self, Frame, Margin};

        egui::SidePanel::left("nav")
            .exact_width(224.0)
            .resizable(false)
            .frame(Frame::none().fill(theme::SIDEBAR).inner_margin(Margin::same(12.0)))
            .show(ctx, |ui| self.draw_sidebar(ui));

        egui::CentralPanel::default()
            .frame(Frame::none().fill(theme::BG).inner_margin(Margin {
                left: 24.0,
                right: 24.0,
                top: 18.0,
                bottom: 12.0,
            }))
            .show(ctx, |ui| self.draw_main(ui));

        // Confirmation modal for real deletion.
        if self.confirm_clean {
            self.draw_confirm(ctx);
        }
    }

    fn draw_sidebar(&mut self, ui: &mut eframe::egui::Ui) {
        use eframe::egui;
        egui::TopBottomPanel::bottom("nav_bottom")
            .frame(egui::Frame::none())
            .show_separator_line(false)
            .show_inside(ui, |ui| {
                ui.separator();
                let label = self.tr(Key::Settings);
                if theme::nav_item(ui, "🔧", label, None, self.view == View::Settings) {
                    self.view = View::Settings;
                }
            });

        ui.horizontal(|ui| {
            if let Some(logo) = &self.logo {
                ui.add(egui::Image::new(logo).fit_to_exact_size(egui::vec2(42.0, 42.0)));
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(theme::strong("bbrust", 19.0));
                ui.label(theme::small(concat!("v", env!("CARGO_PKG_VERSION"))));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for (lang, code) in [(Lang::En, "EN"), (Lang::Ru, "RU")] {
                    let current = self.lang == lang;
                    let link = theme::link(ui, code, current).on_hover_text(lang.name());
                    if link.clicked() && !current {
                        self.lang = lang;
                        self.dirty = true;
                    }
                }
            });
        });
        ui.add_space(12.0);

        ui.spacing_mut().item_spacing.y = 2.0;
        let badge = |n: usize| (n > 0).then(|| (n.to_string(), theme::MUTED));
        let mut view = self.view;
        egui::ScrollArea::vertical().show(ui, |ui| {
            let total = badge(self.ticked().count());
            if theme::nav_item(ui, "☰", self.tr(Key::All), total, view == View::All) {
                view = View::All;
            }
            for cat in &self.tree {
                let ticked = self
                    .selected
                    .iter()
                    .filter(|(id, _)| cat.cleaners.iter().any(|c| c.id == *id))
                    .count();
                let this = View::Category(cat.category);
                let label = cat.category.label(self.lang);
                if theme::nav_item(ui, cat.category.icon(), label, badge(ticked), view == this) {
                    view = this;
                }
            }
            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);
            let errors = self.summary.as_ref().map_or(0, |s| s.totals.errors());
            let badge = (errors > 0).then(|| (errors.to_string(), theme::ERROR));
            if theme::nav_item(ui, "📋", self.tr(Key::Log), badge, view == View::Log) {
                view = View::Log;
            }
        });
        self.view = view;
    }

    fn draw_main(&mut self, ui: &mut eframe::egui::Ui) {
        use eframe::egui;
        let (title, hint) = match self.view {
            View::All => (self.tr(Key::All), self.tr(Key::MainHint)),
            View::Category(c) => (c.label(self.lang), self.tr(Key::MainHint)),
            View::Log if self.show_history => (self.tr(Key::Log), self.tr(Key::HistoryHint)),
            View::Log => (self.tr(Key::Log), self.tr(Key::LogHint)),
            View::Settings => (self.tr(Key::Settings), self.tr(Key::SettingsHint)),
        };
        ui.label(theme::strong(title, 24.0));
        ui.label(theme::small(hint));
        ui.add_space(8.0);

        if self.view == View::Settings {
            let busy = self.running();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                ui.add_enabled_ui(!busy, |ui| self.draw_settings(ui));
            });
            return;
        }
        self.draw_actions(ui);
        ui.add_space(4.0);

        if self.view == View::Log {
            self.draw_log_view(ui);
        } else {
            let busy = self.running();
            egui::ScrollArea::vertical()
                // Keep a separate scroll position per category.
                .id_source(match self.view {
                    View::Category(c) => c as usize,
                    _ => usize::MAX,
                })
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_enabled_ui(!busy, |ui| {
                        self.draw_cards(ui);
                        self.draw_absent(ui);
                    });
                });
        }
    }

    /// The card with the main buttons, and below them progress or the last result.
    fn draw_actions(&mut self, ui: &mut eframe::egui::Ui) {
        use eframe::egui;
        let busy = self.running();
        theme::card().inner_margin(egui::Margin::same(14.0)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if busy {
                    let abort = theme::action(self.tr(Key::Abort), theme::TEXT);
                    if ui.add(abort).clicked() {
                        self.request_abort();
                    }
                } else {
                    let any = self.ticked().next().is_some();
                    let preview = theme::action(self.tr(Key::Preview), theme::TEXT);
                    if ui.add(preview).clicked() {
                        self.start_run(false);
                    }
                    let clean = theme::action(self.tr(Key::Clean), theme::ERROR);
                    if ui.add_enabled(any, clean).clicked() {
                        self.ask_to_clean();
                    }
                }
                ui.label(theme::small(format!("{}: {}", self.tr(Key::Selected), self.ticked().count())));
                if self.view != View::Log {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_enabled_ui(!busy, |ui| self.draw_presets(ui));
                    });
                }
            });

            if self.running() {
                ui.add_space(4.0);
                ui.add(
                    egui::ProgressBar::new(self.progress)
                        .desired_height(8.0)
                        .fill(theme::ACCENT)
                        .animate(true),
                );
                ui.label(theme::small(&self.status));
            } else if let Some(sum) = &self.summary {
                ui.add_space(4.0);
                let mut show_errors = false;
                let totals = &sum.totals;
                let human = |n: u64| size_text(self.lang, n);
                ui.horizontal(|ui| {
                    let key = if sum.deleted { Key::DiskRecovered } else { Key::DiskToRecover };
                    ui.label(theme::strong(human(totals.bytes), 24.0));
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(self.tr(key));
                        let mut detail = Vec::new();
                        if sum.deleted {
                            detail.push(format!("{}: {}", self.tr(Key::FilesDeleted), totals.files));
                        }
                        if let Some((before, after)) = totals.free {
                            let free = self.tr(Key::FreeSpace);
                            detail.push(format!("{free}: {} → {}", human(before), human(after)));
                        }
                        if totals.aborted {
                            detail.push(self.tr(Key::Aborted).to_string());
                        }
                        if !detail.is_empty() {
                            ui.label(theme::small(detail.join(" · ")));
                        }
                    });
                });
                if totals.errors() > 0 {
                    let text = egui::RichText::new(self.describe_errors(totals)).size(12.5);
                    show_errors = theme::link(ui, text.color(theme::ERROR), false).clicked();
                }
                if show_errors {
                    self.view = View::Log;
                    self.show_history = false;
                    self.errors_only = true;
                    self.log_filter.clear();
                }
            } else {
                ui.label(theme::small(&self.status));
            }
        });
    }

    /// Links that tick a whole set: safe, everything but personal, nothing.
    fn draw_presets(&mut self, ui: &mut eframe::egui::Ui) {
        // Known after a preview.
        let measured = |app: &Self, wanted: &dyn Fn(Risk) -> bool| -> u64 {
            app.options_in(app.view)
                .filter(|(_, risk)| wanted(*risk))
                .filter_map(|(key, _)| app.sizes.get(&key).copied())
                .sum()
        };
        type Preset = (Key, fn(Risk) -> bool);
        let presets: [Preset; 3] = [
            (Key::Nothing, |_| false),
            (Key::Everything, |r| !r.by_hand()),
            (Key::Safe, |r| r == Risk::Safe),
        ];
        // Laid out from right to left.
        for (key, wanted) in presets {
            let mut text = self.tr(key).to_string();
            let size = measured(self, &wanted);
            if size > 0 {
                text += &format!(" · {}", size_text(self.lang, size));
            }
            let mut link = theme::link(ui, text, false);
            if matches!(key, Key::Everything) {
                link = link.on_hover_text(self.tr(Key::EverythingHint));
            }
            if link.clicked() {
                self.select(wanted);
            }
            ui.add_space(8.0);
        }
    }

    /// One card per category: a header that ticks everything in it but personal data,
    /// then a row per cleaner. Clicking a header or a row folds what is under it.
    fn draw_cards(&mut self, ui: &mut eframe::egui::Ui) {
        use eframe::egui::{self, Align, CursorIcon, Label, Layout, Rect, Sense};
        // Split the borrow so the rendering closures can mutate `selected` without
        // conflicting with the immutable iteration over `tree`.
        let BbApp {
            tree,
            selected,
            sizes,
            lang,
            dirty,
            open,
            folded,
            view,
            is_admin,
            ..
        } = self;
        let lang = *lang;
        ui.style_mut().interaction.selectable_labels = false;

        // A row that is clickable as a whole. Registered before its contents, so
        // the checkbox on top still gets its own clicks.
        let row = |ui: &mut egui::Ui, id: egui::Id, height: f32| {
            let size = egui::vec2(ui.available_width(), height);
            let rect = Rect::from_min_size(ui.cursor().min, size);
            let resp = ui.interact(rect, id, Sense::click());
            if resp.hovered() {
                let rect = rect.expand2(egui::vec2(8.0, 0.0));
                ui.painter().rect_filled(rect, 6.0, theme::HOVER);
            }
            resp.on_hover_cursor(CursorIcon::PointingHand)
        };

        for cat in tree.iter().filter(|c| shows(*view, c.category)) {
            let cat_id = cat.category as u8;
            let is_folded = folded.contains(&cat_id);
            let group = Group::of(cat.cleaners.iter(), selected, sizes, lang);

            theme::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.0;
                if row(ui, ui.id().with(("cat", cat_id)), 34.0).clicked() {
                    if is_folded {
                        folded.remove(&cat_id);
                    } else {
                        folded.insert(cat_id);
                    }
                }
                ui.horizontal(|ui| {
                    ui.set_min_height(34.0);
                    theme::chevron(ui, !is_folded);
                    let label = cat.category.label(lang);
                    if theme::checkbox(ui, group.all, group.partial(), label).clicked() {
                        group.toggle(selected);
                        *dirty = true;
                    }
                    ui.label(egui::RichText::new(label).size(15.0));
                    group.draw_counts(ui, 15.0);
                });
                if is_folded {
                    return;
                }
                ui.separator();

                for cleaner in &cat.cleaners {
                    let group = Group::of(std::iter::once(cleaner), selected, sizes, lang);
                    let name = tr_cleaner(lang, &cleaner.name);
                    let is_open = open.contains(&cleaner.id);

                    if row(ui, ui.id().with(("row", &cleaner.id)), 32.0).clicked() {
                        if is_open {
                            open.remove(&cleaner.id);
                        } else {
                            open.insert(cleaner.id.clone());
                        }
                    }
                    ui.horizontal(|ui| {
                        ui.set_min_height(32.0);
                        ui.add_space(18.0);
                        theme::chevron(ui, is_open);
                        if theme::checkbox(ui, group.all, group.partial(), name).clicked() {
                            group.toggle(selected);
                            *dirty = true;
                        }
                        ui.label(name);
                        group.draw_counts(ui, 14.0);
                    });
                    if !is_open {
                        continue;
                    }

                    for opt in &cleaner.options {
                        let k = (cleaner.id.clone(), opt.id.clone());
                        let on = selected.contains(&k);
                        let label = tr_cleaner(lang, &opt.name);
                        let line = row(ui, ui.id().with((&cleaner.id, &opt.id)), 28.0);
                        let mut toggle = line.clicked();
                        let explain = opt.explain(lang, &cleaner.id);
                        let mut cut = false;
                        ui.horizontal(|ui| {
                            ui.set_min_height(28.0);
                            ui.add_space(68.0);
                            toggle |= theme::checkbox(ui, on, false, label).clicked();
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if let Some(size) = sizes.get(&k).filter(|s| **s > 0) {
                                    ui.label(theme::small(size_text(lang, *size)));
                                }
                                if opt.admin && !*is_admin {
                                    ui.label(theme::small(t(lang, Key::TagAdmin)));
                                }
                                match opt.risk {
                                    Risk::Safe => {}
                                    Risk::Refetch => {
                                        ui.label(theme::small(t(lang, Key::TagRefetch)));
                                    }
                                    Risk::Manual => {
                                        ui.label(theme::small(t(lang, Key::TagManual)));
                                    }
                                    Risk::Personal => {
                                        let tag = theme::small(t(lang, Key::TagPersonal));
                                        ui.label(tag.color(theme::WARN));
                                    }
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.label(label);
                                    let label = Label::new(theme::small(explain)).truncate();
                                    let (pos, galley, _) = label.layout_in_ui(ui);
                                    cut = galley.elided;
                                    ui.painter().galley(pos, galley, theme::MUTED);
                                });
                            });
                        });
                        // The whole text, wherever on the row the pointer is.
                        if cut {
                            line.on_hover_text(explain);
                        }
                        if let Some(w) = &opt.warning {
                            ui.horizontal_top(|ui| {
                                ui.add_space(94.0);
                                let text = theme::small(tr_cleaner(lang, w)).color(theme::WARN);
                                ui.add(Label::new(text).wrap());
                            });
                        }
                        if toggle {
                            if on {
                                selected.remove(&k);
                            } else {
                                selected.insert(k);
                            }
                            *dirty = true;
                        }
                    }
                    ui.add_space(4.0);
                }
            });
        }
    }

    /// Below the cards: how many cleaners are left out, and a link to see them.
    fn draw_absent(&mut self, ui: &mut eframe::egui::Ui) {
        let here = |id: &&String| shows(self.view, category::for_id(id));
        let count = self.absent.iter().filter(here).count();
        if count == 0 {
            return;
        }
        ui.horizontal(|ui| {
            ui.label(theme::small(format!("{}: {count}", self.tr(Key::NotFound))));
            let key = if self.show_absent { Key::Hide } else { Key::Show };
            if theme::link(ui, self.tr(key), false).clicked() {
                self.show_absent = !self.show_absent;
                self.rebuild_tree();
            }
        });
    }

    fn draw_settings(&mut self, ui: &mut eframe::egui::Ui) {
        let card = |ui: &mut eframe::egui::Ui, title: &str, hint: &str, body: &mut dyn FnMut(&mut eframe::egui::Ui)| {
            theme::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(eframe::egui::RichText::new(title).size(15.0));
                ui.label(theme::small(hint));
                body(ui);
            });
        };
        let lang = self.lang;

        card(ui, t(lang, Key::Excludes), t(lang, Key::ExcludesHint), &mut |ui| {
            let mut remove = None;
            for (i, path) in self.exclude.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(path);
                    ui.add_space(8.0);
                    if theme::link(ui, t(lang, Key::Remove), false).clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                self.exclude.remove(i);
                self.dirty = true;
            }
            ui.horizontal(|ui| {
                let mut picked = None;
                if theme::link(ui, t(lang, Key::AddFolder), false).clicked() {
                    picked = rfd::FileDialog::new().pick_folder();
                }
                ui.add_space(8.0);
                if theme::link(ui, t(lang, Key::AddFile), false).clicked() {
                    picked = rfd::FileDialog::new().pick_file();
                }
                if let Some(path) = picked.map(|p| p.display().to_string()) {
                    if !self.exclude.contains(&path) {
                        self.exclude.push(path);
                        self.dirty = true;
                    }
                }
            });
        });

        card(ui, t(lang, Key::Trash), t(lang, Key::TrashHint), &mut |ui| {
            let on = !self.personal_for_good;
            if theme::labelled_checkbox(ui, on, t(lang, Key::ToBin)) {
                self.personal_for_good = on;
                self.dirty = true;
            }
        });

        card(ui, t(lang, Key::Schedule), t(lang, Key::ScheduleHint), &mut |ui| {
            let now = *self.schedule.get_or_insert_with(schedule::current);
            ui.horizontal(|ui| {
                for (when, key) in [
                    (Schedule::Off, Key::Off),
                    (Schedule::Weekly, Key::Weekly),
                    (Schedule::Monthly, Key::Monthly),
                ] {
                    if theme::link(ui, t(lang, key), now == when).clicked() && now != when {
                        self.schedule_failed = schedule::set(when).is_err();
                        // Ask again: shows what is really set.
                        self.schedule = None;
                    }
                    ui.add_space(8.0);
                }
            });
            if self.schedule_failed {
                ui.label(theme::small(t(lang, Key::ScheduleFailed)).color(theme::ERROR));
            }
        });

        card(ui, t(lang, Key::CustomCleaners), t(lang, Key::CustomWarning), &mut |ui| {
            ui.horizontal(|ui| {
                if theme::link(ui, t(lang, Key::AddCustom), false).clicked() {
                    self.add_custom_cleaner(ui.ctx());
                }
                ui.add_space(8.0);
                if theme::link(ui, t(lang, Key::OpenFolder), false).clicked() {
                    self.open_custom_folder();
                }
            });
            if let Some(note) = self.custom_note {
                ui.label(theme::small(t(lang, note)));
            }
        });

        let hint = if self.is_admin { Key::AdminYes } else { Key::AdminNo };
        card(ui, t(lang, Key::Admin), t(lang, hint), &mut |ui| {
            if !self.is_admin
                && theme::link(ui, t(lang, Key::AdminRestart), false).clicked()
                && crate::actions::system::relaunch_as_admin()
            {
                ui.ctx().send_viewport_cmd(eframe::egui::ViewportCommand::Close);
            }
        });
    }

    /// Past cleanings. Hovering one lists what was cleaned.
    fn draw_history(&mut self, ui: &mut eframe::egui::Ui) {
        use eframe::egui;
        let entries = self.history.get_or_insert_with(history::load);
        if entries.is_empty() {
            ui.centered_and_justified(|ui| ui.label(theme::small(t(self.lang, Key::HistoryEmpty))));
            return;
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for e in entries.iter() {
                let mut detail = format!("{}: {}", t(self.lang, Key::FilesDeleted), e.files);
                if e.errors > 0 {
                    detail += &format!(" · {}: {}", t(self.lang, Key::Errors), e.errors);
                }
                let what: Vec<String> = e
                    .what
                    .iter()
                    .map(|id| {
                        let (cleaner, option) = id.split_once('.').unwrap_or((id, ""));
                        let found = self.backends.get(cleaner).and_then(|c| Some((c, c.option(option)?)));
                        found.map_or(id.clone(), |(c, o)| {
                            format!("{} — {}", tr_cleaner(self.lang, &c.name), tr_cleaner(self.lang, &o.name))
                        })
                    })
                    .collect();
                ui.horizontal(|ui| {
                    ui.label(theme::small(&e.time));
                    ui.add_space(8.0);
                    ui.label(theme::strong(size_text(self.lang, e.bytes), 14.0));
                    ui.add_space(8.0);
                    ui.label(theme::small(detail));
                })
                .response
                .on_hover_text(what.join("\n"));
            }
        });
    }

    fn draw_log_view(&mut self, ui: &mut eframe::egui::Ui) {
        use eframe::egui;
        ui.horizontal(|ui| {
            for (history, key) in [(false, Key::LastRun), (true, Key::History)] {
                if theme::link(ui, self.tr(key), self.show_history == history).clicked() {
                    self.show_history = history;
                }
                ui.add_space(8.0);
            }
        });
        if self.show_history {
            theme::card().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.set_height(ui.available_height());
                self.draw_history(ui);
            });
            return;
        }
        let filter_label = self.tr(Key::Filter);
        let errors_only_label = self.tr(Key::ErrorsOnly);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.log_filter)
                    .desired_width(260.0)
                    .margin(egui::Margin::symmetric(10.0, 7.0))
                    .hint_text(filter_label),
            );
            ui.add_space(4.0);
            if theme::labelled_checkbox(ui, self.errors_only, errors_only_label) {
                self.errors_only = !self.errors_only;
            }
        });
        theme::card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(ui.available_height());
            if self.log.is_empty() {
                ui.centered_and_justified(|ui| ui.label(theme::small(self.tr(Key::LogEmpty))));
            } else {
                self.draw_log(ui);
            }
        });
    }

    /// Render the action log: red error lines, filtered by substring and/or the
    /// "errors only" toggle. Rows are virtualised so a huge clean (thousands of
    /// deleted files) stays smooth.
    fn draw_log(&mut self, ui: &mut eframe::egui::Ui) {
        use eframe::egui;

        let needle = self.log_filter.to_lowercase();
        let visible: Vec<&LogLine> = self
            .log
            .iter()
            .filter(|l| !self.errors_only || l.error)
            .filter(|l| needle.is_empty() || l.text.to_lowercase().contains(&needle))
            .collect();

        let row_height = ui.text_style_height(&egui::TextStyle::Monospace);
        // Only stick to the bottom when viewing the full, unfiltered log — while
        // filtering the user is inspecting, so don't yank the scroll position.
        let stick = needle.is_empty() && !self.errors_only;

        // `both()` adds a horizontal scrollbar for long paths; rows stay
        // vertically virtualised via show_rows.
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .stick_to_bottom(stick)
            .show_rows(ui, row_height, visible.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for line in &visible[range] {
                    let mut text = egui::RichText::new(&line.text).monospace();
                    if line.error {
                        text = text.color(theme::ERROR);
                    }
                    ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend));
                }
            });
    }

    fn draw_confirm(&mut self, ctx: &eframe::egui::Context) {
        use eframe::egui;
        // Dim the window and swallow clicks meant for what is behind the dialog.
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("dim"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                ui.allocate_response(screen.size(), egui::Sense::click_and_drag());
                ui.painter()
                    .rect_filled(screen, 0.0, egui::Color32::from_black_alpha(150));
            });

        // Everything ticked that is not simply made again by itself.
        let mut warnings = Vec::new();
        let mut personal = false;
        for cleaner in self.tree.iter().flat_map(|c| &c.cleaners) {
            for opt in cleaner.options.iter().filter(|o| o.risk.by_hand()) {
                if self.selected.contains(&(cleaner.id.clone(), opt.id.clone())) {
                    personal |= opt.risk == Risk::Personal;
                    let name = tr_cleaner(self.lang, &cleaner.name);
                    let option = tr_cleaner(self.lang, &opt.name);
                    warnings.push(format!("{name} — {option}: {}", opt.explain(self.lang, &cleaner.id)));
                }
            }
        }
        // The ticks may be in categories that are not on the screen now.
        let mut size = 0;
        let mut places: Vec<&str> = Vec::new();
        for key in self.ticked() {
            size += self.sizes.get(&key).copied().unwrap_or(0);
            let place = category::for_id(&key.0).label(self.lang);
            if !places.contains(&place) {
                places.push(place);
            }
        }
        let mut what = format!("{}: {}", self.tr(Key::Selected), self.ticked().count());
        if size > 0 {
            what += &format!(" · {}", size_text(self.lang, size));
        }
        what += &format!(" · {}", places.join(", "));

        let body = if !personal || self.personal_for_good {
            Key::ConfirmBody
        } else {
            Key::ConfirmBodyTrash
        };

        egui::Window::new("confirm")
            .title_bar(false)
            .resizable(false)
            .order(egui::Order::Foreground)
            .frame(egui::Frame::window(&ctx.style()).inner_margin(egui::Margin::same(20.0)))
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.label(theme::strong(self.tr(Key::ConfirmTitle), 18.0));
                ui.label(self.tr(body));
                ui.label(theme::small(what));
                if !warnings.is_empty() {
                    ui.add_space(6.0);
                    ui.label(theme::strong(self.tr(Key::Attention), 14.0).color(theme::WARN));
                    egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                        for w in &warnings {
                            ui.label(theme::small(w));
                        }
                    });
                }
                if !self.open_now.is_empty() {
                    ui.add_space(6.0);
                    let names: Vec<&str> = self.open_now.iter().map(|(_, n)| n.as_str()).collect();
                    ui.label(format!("{}: {}", self.tr(Key::OpenNow), names.join(", ")));
                    ui.label(theme::small(self.tr(Key::OpenNowHint)));
                    let label = self.tr(Key::SkipOpen);
                    if theme::labelled_checkbox(ui, self.skip_open, label) {
                        self.skip_open = !self.skip_open;
                    }
                }
                ui.add_space(12.0);
                // Fixed height: a bare `with_layout` would stretch the dialog.
                let row = egui::vec2(ui.available_width(), 34.0);
                let layout = egui::Layout::right_to_left(egui::Align::Center);
                ui.allocate_ui_with_layout(row, layout, |ui| {
                    if ui.add(theme::action(self.tr(Key::Yes), theme::ERROR)).clicked() {
                        self.confirm_clean = false;
                        self.start_run(true);
                    }
                    let cancel = theme::action(self.tr(Key::Cancel), theme::TEXT);
                    if ui.add(cancel).clicked() {
                        self.confirm_clean = false;
                    }
                });
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.confirm_clean = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::shot::{click, frame};
    use eframe::egui::{self, pos2};

    // `draw` never saves the config and nothing here starts a run.
    #[test]
    fn category_checkbox_ticks_only_its_category() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut app = BbApp::new(None);
        app.selected.clear();
        app.lang = Lang::Ru;
        frame(&mut app, &ctx, vec![]);
        frame(&mut app, &ctx, vec![]);

        let browsers = app
            .options_in(View::Category(Category::Browsers))
            .filter(|(_, risk)| !risk.by_hand())
            .count();
        let checkbox = pos2(295.0, 207.0);
        click(&mut app, &ctx, checkbox);
        assert_eq!(app.selected.len(), browsers);
        assert!(app
            .selected
            .iter()
            .all(|(id, _)| category::for_id(id) == Category::Browsers));
        assert!(app.folded.is_empty(), "the checkbox must not fold the card");
        assert!(!app.selected.iter().any(|(_, option)| option == "passwords" || option == "session"));

        // Personal options, ticked one by one, are listed in the dialog.
        for id in ["passwords", "session", "site_data"] {
            for browser in ["firefox", "google_chrome", "brave", "opera"] {
                app.selected.insert((browser.into(), id.into()));
            }
        }

        // The dialog must fit the window even with a long list of warnings.
        app.confirm_clean = true;
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        let dialog = |ctx: &egui::Context| {
            ctx.memory(|m| m.area_rect(egui::Id::new("confirm"))).unwrap().height()
        };
        let long = dialog(&ctx);
        assert!((250.0..450.0).contains(&long), "{long}");
        app.confirm_clean = false;

        click(&mut app, &ctx, checkbox);
        assert!(app.selected.is_empty());

        app.confirm_clean = true;
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        let short = dialog(&ctx);
        assert!(short < 200.0, "{short}");
        app.confirm_clean = false;

        // The arrow and the rest of the header fold and unfold the card.
        click(&mut app, &ctx, pos2(270.0, 207.0));
        assert_eq!(app.folded.len(), 1);
        click(&mut app, &ctx, pos2(600.0, 207.0));
        assert!(app.folded.is_empty());
        assert!(app.selected.is_empty());
    }
}
