//! Console interface: `--list`, `--preview`, `--clean`.
//!
//! Consumes [`WorkerEvent`]s from the off-thread worker and prints them, so even
//! the CLI exercises the non-blocking architecture.

use std::path::PathBuf;

use crate::cleaner::Backends;
use crate::util::bytes_to_human;
use crate::config::Config;
use crate::guard::Excludes;
use crate::worker::{self, FailKind, Mode, Selection, WorkerEvent};

pub struct Args {
    /// Explicit `--cleaners-dir` override. `None` means use the embedded default
    /// set plus the user's custom dir.
    pub cleaners_dir: Option<PathBuf>,
    pub command: CliCommand,
}

pub enum CliCommand {
    List,
    Preview(Vec<Selection>),
    Clean(Vec<Selection>),
    /// Clean what is ticked in the GUI; started by the Task Scheduler.
    Scheduled,
    Gui,
    Help,
}

/// Parse `std::env::args` (excluding the program name).
pub fn parse_args(argv: &[String]) -> Result<Args, String> {
    let mut cleaners_dir: Option<PathBuf> = None;
    let mut command: Option<CliCommand> = None;
    let mut selections = Vec::new();
    let mut mode_clean = false;

    let mut i = 0;
    while i < argv.len() {
        match argv[i].as_str() {
            "--cleaners-dir" => {
                i += 1;
                let dir = argv.get(i).ok_or("--cleaners-dir requires a path")?;
                cleaners_dir = Some(PathBuf::from(dir));
            }
            "--list" | "-l" => command = Some(CliCommand::List),
            "--scheduled" => command = Some(CliCommand::Scheduled),
            "--gui" => command = Some(CliCommand::Gui),
            "--help" | "-h" => command = Some(CliCommand::Help),
            "--preview" | "-p" => mode_clean = false,
            "--clean" | "-c" => mode_clean = true,
            token if !token.starts_with('-') => {
                selections.push(parse_selection(token)?);
            }
            other => return Err(format!("unknown option: {other}")),
        }
        i += 1;
    }

    let command = command.unwrap_or_else(|| {
        if selections.is_empty() {
            CliCommand::Gui
        } else if mode_clean {
            CliCommand::Clean(std::mem::take(&mut selections))
        } else {
            CliCommand::Preview(std::mem::take(&mut selections))
        }
    });

    Ok(Args {
        cleaners_dir,
        command,
    })
}

fn parse_selection(token: &str) -> Result<Selection, String> {
    let (cleaner, option) = token
        .split_once('.')
        .ok_or_else(|| format!("expected cleaner.option, got '{token}'"))?;
    Ok(Selection {
        cleaner: cleaner.to_string(),
        option: option.to_string(),
    })
}

/// Build the cleaner registry for a CLI/GUI run. With an explicit
/// `--cleaners-dir`, load only that directory (used by tests with fixtures).
/// Otherwise use the embedded default set plus the user's custom dir.
pub fn load_backends(explicit_dir: &Option<PathBuf>) -> Backends {
    match explicit_dir {
        Some(dir) => Backends::load_from_dir(dir),
        None => Backends::load_default(&[crate::config::custom_cleaners_dir()]),
    }
}

pub fn print_help() {
    println!(
        "bbrust — lightweight BleachBit fork (Windows)\n\n\
         USAGE:\n\
         \x20 bbrust                         launch the GUI\n\
         \x20 bbrust --list                  list cleaners and options\n\
         \x20 bbrust --preview <c.opt>...    show what would be deleted\n\
         \x20 bbrust --clean <c.opt>...      delete for real\n\
         \x20 bbrust --scheduled             clean what is ticked in the GUI, except\n\
         \x20                                personal data and programs that are open\n\n\
         OPTIONS:\n\
         \x20 --cleaners-dir <path>          override the cleaners directory\n\
         \x20 -h, --help                     show this help\n\n\
         EXAMPLE:\n\
         \x20 bbrust --preview google_chrome.cache firefox.cache"
    );
}

/// Run a `--list` request.
pub fn run_list(backends: &Backends) {
    if backends.cleaners.is_empty() {
        println!("(no cleaners loaded)");
        return;
    }
    for cleaner in &backends.cleaners {
        println!("{} ({})", cleaner.id, cleaner.name);
        for opt in &cleaner.options {
            if opt.actions.is_empty() {
                continue;
            }
            println!("  {}.{}\t{}", cleaner.id, opt.id, opt.name);
        }
    }
}

/// How to clean according to the saved settings.
pub fn mode(cfg: &Config, delete: bool) -> Mode {
    Mode {
        delete,
        excludes: Excludes::new(&cfg.exclude),
        trash_personal: !cfg.personal_for_good,
    }
}

/// Clean what is ticked in the GUI, leaving out personal data and open programs: nobody
/// is there to be asked.
pub fn run_scheduled(backends: &Backends) -> i32 {
    let running = crate::actions::system::running_programs();
    let selections: Vec<Selection> = Config::load()
        .selected
        .into_iter()
        .filter(|sel| {
            backends.get(&sel.cleaner).is_some_and(|c| {
                !c.is_open(&running) && c.option(&sel.option).is_some_and(|o| !o.risk.by_hand())
            })
        })
        .map(|sel| Selection { cleaner: sel.cleaner, option: sel.option })
        .collect();
    if selections.is_empty() {
        println!("Nothing to clean.");
        return 0;
    }
    run_clean(backends, &selections, true)
}

/// Run a preview or clean and print streamed results. Returns the process exit code.
pub fn run_clean(backends: &Backends, selections: &[Selection], really_delete: bool) -> i32 {
    let ops = worker::collect(backends, selections);
    if ops.is_empty() {
        eprintln!("No matching cleaner.option selections found.");
        return 1;
    }
    let what: Vec<String> = ops.iter().map(|op| format!("{}.{}", op.cleaner, op.option)).collect();

    let running = worker::spawn(ops, mode(&Config::load(), really_delete));
    let mut errors = 0;

    for event in &running.events {
        match event {
            WorkerEvent::Status(s) => {
                println!("{} {s}.", if really_delete { "Cleaning" } else { "Previewing" })
            }
            WorkerEvent::Line(line) => {
                let text = format!("{} {} {}", line.label, bytes_to_human(line.size as i64), line.path);
                println!("{}", text.trim_end());
            }
            WorkerEvent::Fail(fail) => {
                let why = match fail.kind {
                    FailKind::Busy => "in use",
                    FailKind::Denied => "access denied",
                    FailKind::Other => &fail.text,
                };
                println!("Error: {}: {why}", fail.path.display());
            }
            WorkerEvent::Done(totals) => {
                errors = totals.errors();
                println!();
                let space = if really_delete {
                    "Disk space recovered"
                } else {
                    "Disk space to be recovered"
                };
                println!("{space}: {}", bytes_to_human(totals.bytes as i64));
                // A preview does not count the files inside whole folders.
                if really_delete {
                    println!("Files deleted: {}", totals.files);
                }
                if let Some((before, after)) = totals.free {
                    let human = |n: u64| bytes_to_human(n as i64);
                    println!("Free space: {} -> {}", human(before), human(after));
                }
                if totals.special > 0 {
                    println!("Special operations: {}", totals.special);
                }
                if errors > 0 {
                    println!("Errors: {errors} (in use: {}, access denied: {})", totals.busy, totals.denied);
                }
                if !totals.holders.is_empty() {
                    println!("Files are kept open by: {}", totals.holders.join(", "));
                }
                if totals.aborted {
                    println!("(aborted)");
                }
                if really_delete {
                    crate::history::record(&totals, what.clone());
                }
            }
            // Progress/ItemSize are for the GUI; ignore in the CLI.
            _ => {}
        }
    }

    let _ = running.handle.join();
    i32::from(errors > 0)
}
