//! Cleaning on a schedule through the Windows Task Scheduler. Nothing of ours keeps
//! running in the background: the task starts `bbrust.exe --scheduled` and it exits.

use std::path::Path;

use crate::actions::system::hidden;

const TASK: &str = "bbrust";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Schedule {
    Off,
    Weekly,
    Monthly,
}

/// The task definition. XML rather than plain `schtasks` switches, because only it can
/// ask to catch up on a run missed while the computer was off.
fn task_xml(exe: &Path, when: Schedule) -> String {
    let every = match when {
        Schedule::Monthly => {
            let months: String = [
                "January", "February", "March", "April", "May", "June", "July", "August",
                "September", "October", "November", "December",
            ]
            .iter()
            .map(|m| format!("<{m}/>"))
            .collect();
            format!(
                "<ScheduleByMonth><DaysOfMonth><Day>1</Day></DaysOfMonth>\
                 <Months>{months}</Months></ScheduleByMonth>"
            )
        }
        _ => "<ScheduleByWeek><WeeksInterval>1</WeeksInterval>\
              <DaysOfWeek><Sunday/></DaysOfWeek></ScheduleByWeek>"
            .to_string(),
    };
    let exe = exe.to_string_lossy();
    let exe = quick_xml::escape::escape(exe.as_ref());
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n\
         <Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\
         <Triggers><CalendarTrigger><StartBoundary>2026-01-01T13:00:00</StartBoundary>\
         {every}</CalendarTrigger></Triggers>\
         <Settings><StartWhenAvailable>true</StartWhenAvailable>\
         <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\
         <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\
         <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy></Settings>\
         <Actions><Exec><Command>{exe}</Command><Arguments>--scheduled</Arguments></Exec></Actions>\
         </Task>"
    )
}

fn schtasks(args: &[&str]) -> Result<Vec<u8>, String> {
    // The full path: a bare name would first be looked for next to our exe.
    let exe = crate::util::expand_env_command("%WINDIR%\\System32\\schtasks.exe");
    let out = hidden(&exe).args(args).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(format!("schtasks: {}", out.status))
    }
}

/// What is set up now, asked from the Task Scheduler itself.
pub fn current() -> Schedule {
    match schtasks(&["/Query", "/TN", TASK, "/XML"]) {
        Ok(xml) if String::from_utf8_lossy(&xml).contains("ScheduleByMonth") => Schedule::Monthly,
        Ok(_) => Schedule::Weekly,
        Err(_) => Schedule::Off,
    }
}

pub fn set(when: Schedule) -> Result<(), String> {
    if when == Schedule::Off {
        return schtasks(&["/Delete", "/TN", TASK, "/F"]).map(drop);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let file = std::env::temp_dir().join(format!("bbrust_task_{}.xml", std::process::id()));
    let utf16: Vec<u8> = std::iter::once(0xFEFF)
        .chain(task_xml(&exe, when).encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    std::fs::write(&file, utf16).map_err(|e| e.to_string())?;
    let result = schtasks(&["/Create", "/TN", TASK, "/XML", &file.to_string_lossy(), "/F"]);
    let _ = std::fs::remove_file(&file);
    result.map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_definition_is_valid_xml() {
        for when in [Schedule::Weekly, Schedule::Monthly] {
            let xml = task_xml(Path::new("C:\\Tom & Co\\bbrust.exe"), when);
            assert!(xml.contains("Tom &amp; Co"));
            assert_eq!(xml.contains("ScheduleByMonth"), when == Schedule::Monthly);
            let mut reader = quick_xml::Reader::from_str(&xml);
            while reader.read_event().unwrap() != quick_xml::events::Event::Eof {}
        }
    }
}
