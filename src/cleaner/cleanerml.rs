//! Parse CleanerML (`*.xml`) into [`Cleaner`]s.
//!
//! Ports the relevant parts of `CleanerML.py` for the Windows-only core. The XML
//! shape is shallow and regular:
//!
//! ```xml
//! <cleaner id="...">
//!   <label>..</label>
//!   <description>..</description>
//!   <running type="exe">firefox.exe</running>
//!   <var name="profile"><value search="glob">%AppData%\..\Profiles\*</value></var>
//!   <option id="..">
//!     <label>..</label>
//!     <description>..</description>
//!     <warning>..</warning>
//!     <action command=".." search=".." path=".." regex=".." .../>
//!   </option>
//! </cleaner>
//! ```
//!
//! `$$profile$$` in a path stands for every `<value>` of that `<var>`. Our own additions:
//! `risk` and `admin` on `<option>`, `older_than_hours` and `measure` on `<action>`.

use std::collections::HashMap;
use std::path::Path;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use super::{os_match, Cleaner, CleanerOption};
use crate::actions::{Action, FileAction, FileKind, Searcher};
use crate::risk::Risk;
use crate::util::expand_path;

/// `<var>` name to its values.
type Vars = HashMap<String, Vec<String>>;

/// Where text content collected so far should be stored.
#[derive(Clone, Copy, PartialEq)]
enum Capture {
    None,
    CleanerLabel,
    CleanerDescription,
    OptionLabel,
    OptionDescription,
    OptionWarning,
    Running,
    VarValue,
}

/// Parse a CleanerML file into a [`Cleaner`].
pub fn parse_file(path: &Path) -> Result<Cleaner, String> {
    let mut reader = Reader::from_file(path).map_err(|e| e.to_string())?;
    reader.config_mut().trim_text(true);
    parse_reader(&mut reader)
}

/// Parse CleanerML from an in-memory string (used by tests).
pub fn parse_str(xml: &str) -> Result<Cleaner, String> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    parse_reader(&mut reader)
}

fn parse_reader<R: std::io::BufRead>(reader: &mut Reader<R>) -> Result<Cleaner, String> {
    let mut cleaner = Cleaner {
        id: String::new(),
        name: String::new(),
        description: String::new(),
        processes: Vec::new(),
        options: Vec::new(),
    };

    let mut cleaner_os_ok = true;
    let mut in_option = false;
    let mut current_option: Option<CleanerOption> = None;
    let mut capture = Capture::None;
    let mut text = String::new();
    let mut vars = Vars::new();
    let mut var_name = String::new();
    let mut risk_attr = String::new();
    // Set when an option relied on a command this fork leaves out.
    let mut incomplete = false;

    let mut buf = Vec::new();
    loop {
        let event = reader.read_event_into(&mut buf).map_err(|e| e.to_string())?;
        match event {
            Event::Start(e) => {
                let name = local_name(&e);
                match name.as_str() {
                    "cleaner" => {
                        let attrs = attrs(&e);
                        cleaner.id = attrs.get("id").cloned().unwrap_or_default();
                        cleaner_os_ok = os_match(attrs.get("os").map(String::as_str).unwrap_or(""));
                    }
                    "option" if cleaner_os_ok => {
                        let attrs = attrs(&e);
                        in_option = true;
                        incomplete = false;
                        risk_attr = attrs.get("risk").cloned().unwrap_or_default();
                        current_option = Some(CleanerOption {
                            id: attrs.get("id").cloned().unwrap_or_default(),
                            name: String::new(),
                            description: String::new(),
                            warning: None,
                            risk: Risk::Personal,
                            admin: attrs.get("admin").is_some_and(|v| v == "true"),
                            actions: Vec::new(),
                        });
                    }
                    "label" => capture = if in_option { Capture::OptionLabel } else { Capture::CleanerLabel },
                    "description" => {
                        capture = if in_option { Capture::OptionDescription } else { Capture::CleanerDescription }
                    }
                    "warning" if in_option => capture = Capture::OptionWarning,
                    "running" | "value" => {
                        let attrs = attrs(&e);
                        let get = |k: &str| attrs.get(k).map(String::as_str).unwrap_or("");
                        capture = match name.as_str() {
                            _ if !os_match(get("os")) => Capture::None,
                            "value" => Capture::VarValue,
                            _ if get("type") == "exe" => Capture::Running,
                            _ => Capture::None,
                        };
                    }
                    "var" => var_name = attrs(&e).remove("name").unwrap_or_default(),
                    "action" if cleaner_os_ok => {
                        // An action may be written as a Start element with a body.
                        if let Some(opt) = current_option.as_mut() {
                            let attrs = attrs(&e);
                            incomplete |= is_essential_browser_command(&attrs);
                            opt.actions.extend(parse_action(&attrs, &vars));
                        }
                    }
                    _ => {}
                }
                text.clear();
            }
            Event::Empty(e) => {
                let name = local_name(&e);
                if name == "action" && cleaner_os_ok {
                    if let Some(opt) = current_option.as_mut() {
                        let attrs = attrs(&e);
                        incomplete |= is_essential_browser_command(&attrs);
                        opt.actions.extend(parse_action(&attrs, &vars));
                    }
                }
            }
            Event::Text(e) => {
                if capture != Capture::None {
                    let chunk = e.unescape().map_err(|err| err.to_string())?;
                    text.push_str(&chunk);
                }
            }
            Event::End(e) => {
                let name = local_name_end(&e);
                match name.as_str() {
                    "label" => {
                        match capture {
                            Capture::CleanerLabel => cleaner.name = text.clone(),
                            Capture::OptionLabel => {
                                if let Some(o) = current_option.as_mut() {
                                    o.name = text.clone();
                                }
                            }
                            _ => {}
                        }
                        capture = Capture::None;
                    }
                    "description" => {
                        match capture {
                            Capture::CleanerDescription => cleaner.description = text.clone(),
                            Capture::OptionDescription => {
                                if let Some(o) = current_option.as_mut() {
                                    o.description = text.clone();
                                }
                            }
                            _ => {}
                        }
                        capture = Capture::None;
                    }
                    "warning" => {
                        if let Some(o) = current_option.as_mut() {
                            o.warning = Some(text.clone());
                        }
                        capture = Capture::None;
                    }
                    "running" if capture == Capture::Running => {
                        cleaner.processes.push(text.trim().to_lowercase());
                        capture = Capture::None;
                    }
                    "value" if capture == Capture::VarValue => {
                        vars.entry(var_name.clone()).or_default().push(text.trim().to_string());
                        capture = Capture::None;
                    }
                    "option" => {
                        if let Some(mut opt) = current_option.take() {
                            opt.risk = Risk::of(&risk_attr, &opt.id, opt.warning.is_some());
                            // "Cookies" that would leave the cookies in place is
                            // worse than no such option.
                            if incomplete {
                                opt.actions.clear();
                            }
                            cleaner.options.push(opt);
                        }
                        in_option = false;
                    }
                    _ => {}
                }
                text.clear();
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
    }

    Ok(cleaner)
}

/// Build an [`Action`] from an `<action>` element's attributes, honoring `os=`.
fn parse_action(attrs: &HashMap<String, String>, vars: &Vars) -> Option<Action> {
    let os = attrs.get("os").map(String::as_str).unwrap_or("");
    if !os_match(os) {
        return None;
    }
    let command = attrs.get("command").map(String::as_str).unwrap_or("");
    let get = |k: &str| attrs.get(k).map(String::as_str).unwrap_or("");

    // A searcher built from the standard file-locating attributes, reused by the
    // file-based special actions.
    let searcher = || {
        let paths = substitute(get("path"), vars);
        Searcher::new(get, paths.iter().filter_map(|p| expand_path(p)).collect())
    };

    if let Some(kind) = FileKind::from_command(command) {
        return Some(Action::File(FileAction { kind, searcher: searcher() }));
    }

    match command {
        "sqlite.vacuum" => Some(Action::Vacuum(searcher())),
        "json" => Some(Action::Json {
            searcher: searcher(),
            address: get("address").to_string(),
        }),
        "ini" => Some(Action::Ini {
            searcher: searcher(),
            section: get("section").to_string(),
            parameter: {
                let p = get("parameter");
                if p.is_empty() {
                    None
                } else {
                    Some(p.to_string())
                }
            },
        }),
        "office_registrymodifications" => Some(Action::Office(searcher())),
        "winreg" => Some(Action::Winreg {
            keyname: get("path").to_string(),
            valuename: get("name").to_string(),
        }),
        "win.shell.change.notify" => Some(Action::ShellNotify),
        "clipboard.clear" => Some(Action::Clipboard),
        "recycle.bin.empty" => Some(Action::RecycleBin),
        "process" => Some(Action::Process {
            measure: expand_path(get("measure")).filter(|p| p.is_absolute()),
            cmd: get("cmd").to_string(),
            wait: !matches!(
                get("wait").chars().next().map(|c| c.to_ascii_lowercase()),
                Some('f') | Some('n')
            ),
        }),
        // Browser history cleaning (chrome.*, mozilla.*, cookie) is intentionally
        // dropped from this fork: it needs intricate, version-dependent SQL that is
        // easy to get wrong and risks deleting bookmarks. Skipped entirely, so
        // options that contain only these actions disappear from the UI.
        c if is_browser_command(c) => None,
        // Any other unrecognized command: keep as a no-op so the cleaner still loads.
        _ => Some(Action::Unsupported),
    }
}

/// Browser-history commands deliberately excluded from this fork.
fn is_browser_command(command: &str) -> bool {
    command == "cookie"
        || command.starts_with("chrome.")
        || command.starts_with("mozilla.")
}

/// An excluded command without which its option would not do what its name says.
/// `chrome.databases_db` is a small, long obsolete part of "Site data".
fn is_essential_browser_command(attrs: &HashMap<String, String>) -> bool {
    let command = attrs.get("command").map(String::as_str).unwrap_or("");
    let os = attrs.get("os").map(String::as_str).unwrap_or("");
    os_match(os) && is_browser_command(command) && command != "chrome.databases_db"
}

/// Replace every `$$name$$` by each of its values. An unknown name yields nothing.
fn substitute(raw: &str, vars: &Vars) -> Vec<String> {
    let Some((head, rest)) = raw.split_once("$$") else {
        return vec![raw.to_string()];
    };
    let Some((name, tail)) = rest.split_once("$$") else {
        return Vec::new();
    };
    let Some(values) = vars.get(name) else {
        log::warn!("unknown variable '{name}' in '{raw}'");
        return Vec::new();
    };
    let tails = substitute(tail, vars);
    values
        .iter()
        .flat_map(|v| tails.iter().map(move |t| format!("{head}{v}{t}")))
        .collect()
}

fn attrs(e: &BytesStart) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for attr in e.attributes().flatten() {
        let key = String::from_utf8_lossy(attr.key.local_name().as_ref()).into_owned();
        let value = attr.unescape_value().map(|v| v.into_owned()).unwrap_or_default();
        map.insert(key, value);
    }
    map
}

fn local_name(e: &BytesStart) -> String {
    String::from_utf8_lossy(e.local_name().as_ref()).into_owned()
}

fn local_name_end(e: &quick_xml::events::BytesEnd) -> String {
    String::from_utf8_lossy(e.local_name().as_ref()).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use std::path::PathBuf;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<cleaner id="claude">
  <label>Claude</label>
  <description>AI assistant</description>
  <option id="cache">
    <label>Cache</label>
    <description>Delete the cache</description>
    <action command="delete" search="walk.all" path="~/.claude/cache/"/>
  </option>
  <option id="session">
    <label>Session</label>
    <description>Delete the conversation history</description>
    <warning>You would lose past sessions</warning>
    <action command="delete" search="walk.files" path="~/.claude/projects/"/>
  </option>
</cleaner>"#;

    #[test]
    fn parses_sample_cleaner() {
        let c = parse_str(SAMPLE).unwrap();
        assert_eq!(c.id, "claude");
        assert_eq!(c.name, "Claude");
        assert_eq!(c.options.len(), 2);

        let cache = c.option("cache").unwrap();
        assert_eq!(cache.name, "Cache");
        assert_eq!(cache.actions.len(), 1);
        assert!(matches!(cache.actions[0], Action::File(_)));

        let session = c.option("session").unwrap();
        assert_eq!(session.warning.as_deref(), Some("You would lose past sessions"));
        assert!(c.is_usable());
    }

    #[test]
    fn browser_commands_are_dropped() {
        // chrome.*/mozilla.*/cookie are intentionally excluded; an option with only
        // such actions ends up empty.
        let xml = r#"<cleaner id="x"><label>X</label><description>d</description>
        <option id="o"><label>O</label><description>d</description>
        <action command="chrome.history" search="glob" path="~/foo/*.db"/>
        </option></cleaner>"#;
        let c = parse_str(xml).unwrap();
        assert!(c.option("o").unwrap().actions.is_empty());
    }

    #[test]
    fn unknown_command_is_kept_as_unsupported() {
        let xml = r#"<cleaner id="x"><label>X</label><description>d</description>
        <option id="o"><label>O</label><description>d</description>
        <action command="totally.unknown" search="glob" path="~/foo/*"/>
        </option></cleaner>"#;
        let c = parse_str(xml).unwrap();
        assert!(matches!(c.option("o").unwrap().actions[0], Action::Unsupported));
    }

    #[test]
    fn parses_special_commands() {
        let xml = r#"<cleaner id="x"><label>X</label><description>d</description>
        <option id="o"><label>O</label><description>d</description>
        <action command="sqlite.vacuum" search="glob" path="~/foo/*.db"/>
        <action command="winreg" path="HKCU\Software\Foo" name="Bar"/>
        <action command="json" search="file" path="~/c.json" address="a/b"/>
        </option></cleaner>"#;
        let c = parse_str(xml).unwrap();
        let o = c.option("o").unwrap();
        assert!(matches!(o.actions[0], Action::Vacuum(_)));
        assert!(matches!(o.actions[1], Action::Winreg { .. }));
        assert!(matches!(o.actions[2], Action::Json { .. }));
    }

    #[test]
    fn variables_running_and_risk() {
        let xml = r#"<cleaner id="x"><label>X</label><description>d</description>
        <running type="exe" os="windows">Foo.exe</running>
        <running type="exe" os="linux">foo</running>
        <var name="base"><value os="windows">C:\a</value><value os="linux">~/a</value></var>
        <var name="profile"><value search="glob">C:\a\P *</value><value>C:\b</value></var>
        <option id="cache"><label>C</label><description>d</description>
        <action command="delete" search="file" path="$$base$$/x"/>
        <action command="delete" search="file" path="$$profile$$/y"/>
        <action command="delete" search="file" path="$$nope$$/z"/>
        </option>
        <option id="cookies" admin="true"><label>K</label><description>d</description>
        <action command="cookie" search="file" path="$$profile$$/Cookies"/>
        <action command="delete" search="file" path="$$profile$$/Cookies-journal"/>
        </option>
        <option id="thing" risk="refetch"><label>T</label><description>d</description>
        <action command="delete" search="file" path="C:\t"/>
        </option></cleaner>"#;
        let c = parse_str(xml).unwrap();
        assert_eq!(c.processes, ["foo.exe"]);
        let paths = |n: usize| match &c.option("cache").unwrap().actions[n] {
            Action::File(f) => f.searcher.paths.clone(),
            _ => panic!(),
        };
        assert_eq!(paths(0), [PathBuf::from("C:\\a\\x")]);
        assert_eq!(paths(1), [PathBuf::from("C:\\a\\P *\\y"), PathBuf::from("C:\\b\\y")]);
        assert!(paths(2).is_empty());
        assert_eq!(c.option("cache").unwrap().risk, Risk::Safe);
        let cookies = c.option("cookies").unwrap();
        assert!(cookies.actions.is_empty() && cookies.admin);
        assert_eq!(cookies.risk, Risk::Personal);
        assert_eq!(c.option("thing").unwrap().risk, Risk::Refetch);
    }
}
