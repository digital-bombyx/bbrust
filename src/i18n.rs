//! Minimal two-language string tables (English + Russian).
//!
//! Deliberately tiny — no gettext, no `.po` files. The fork ships exactly two
//! languages, switchable in the GUI.

use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    Ru,
}

impl Lang {
    pub fn name(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::Ru => "Русский",
        }
    }
}

/// Translation keys. Using an enum keeps lookups exhaustive and typo-proof.
#[derive(Clone, Copy)]
pub enum Key {
    Preview,
    Clean,
    Abort,
    Ready,
    NothingSelected,
    ConfirmTitle,
    ConfirmBody,
    Yes,
    Cancel,
    DiskRecovered,
    DiskToRecover,
    FilesDeleted,
    SpecialOps,
    Errors,
    Aborted,
    CleanersLoaded,
    AddCustom,
    OpenFolder,
    CustomWarning,
    CustomAdded,
    CustomInvalid,
    Filter,
    ErrorsOnly,
    All,
    Log,
    LogEmpty,
    MainHint,
    LogHint,
    Selected,
    Previewing,
    Cleaning,
    Attention,
    CustomCleaners,
    Safe,
    Everything,
    Nothing,
    EverythingHint,
    TagRefetch,
    TagPersonal,
    TagAdmin,
    ConfirmBodyTrash,
    OpenNow,
    OpenNowHint,
    SkipOpen,
    Busy,
    Denied,
    OtherError,
    FreeSpace,
    LastRun,
    History,
    HistoryHint,
    HistoryEmpty,
    Settings,
    SettingsHint,
    Excludes,
    ExcludesHint,
    AddFolder,
    AddFile,
    Remove,
    Trash,
    TrashHint,
    Schedule,
    ScheduleHint,
    Off,
    Weekly,
    Monthly,
    Admin,
    AdminYes,
    AdminNo,
    AdminRestart,
    TagManual,
    NotFound,
    Show,
    Hide,
    ScheduleFailed,
    Emptied,
    ToEmpty,
    RegKey,
    Compacted,
    FileCleaned,
    ClipboardLine,
    CommandLine,
    Deleted,
    ToDelete,
    ToBin,
}

/// Lazily-built lookup for dynamic, cleaner-supplied strings.
fn ru_map() -> &'static HashMap<&'static str, &'static str> {
    static MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    MAP.get_or_init(|| crate::translations_ru::RU_PAIRS.iter().copied().collect())
}

/// Translate a cleaner/option/warning string that came from the XML (not a fixed
/// UI string). Returns the Russian text when `lang` is Russian and a translation
/// exists; otherwise the original English `en`.
pub fn tr_cleaner(lang: Lang, en: &str) -> &str {
    if lang == Lang::Ru {
        if let Some(ru) = ru_map().get(en) {
            return ru;
        }
    }
    en
}

/// A size as people of that language write it: "1.24 GB", "1,24 ГБ".
pub fn size_text(lang: Lang, bytes: u64) -> String {
    let text = crate::util::bytes_to_human(bytes as i64);
    let at = text.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(text.len());
    let (number, unit) = text.split_at(at);
    match lang {
        Lang::En => format!("{number}\u{a0}{unit}"),
        Lang::Ru => {
            let unit = match unit {
                "B" => "Б",
                "kB" => "КБ",
                "MB" => "МБ",
                "GB" => "ГБ",
                _ => "ТБ",
            };
            format!("{}\u{a0}{unit}", number.replace('.', ","))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_localized() {
        assert_eq!(size_text(Lang::Ru, 1_240_000_000), "1,24\u{a0}ГБ");
        assert_eq!(size_text(Lang::En, 512), "512\u{a0}B");
    }

    #[test]
    fn cleaner_names_translate_to_russian() {
        // A common option label that exists in the generated table.
        assert_eq!(tr_cleaner(Lang::Ru, "Cache"), "Кэш");
        // English is returned unchanged.
        assert_eq!(tr_cleaner(Lang::En, "Cache"), "Cache");
        // Unknown strings fall back to the original.
        assert_eq!(tr_cleaner(Lang::Ru, "Nonexistent xyz"), "Nonexistent xyz");
    }
}

pub fn t(lang: Lang, key: Key) -> &'static str {
    use Key::*;
    use Lang::*;
    match (lang, key) {
        (En, Preview) => "Preview",
        (Ru, Preview) => "Просмотр",
        (En, Clean) => "Clean",
        (Ru, Clean) => "Очистить",
        (En, Abort) => "Abort",
        (Ru, Abort) => "Прервать",
        (En, Ready) => "Ready.",
        (Ru, Ready) => "Готово.",
        (En, NothingSelected) => "Nothing selected.",
        (Ru, NothingSelected) => "Ничего не выбрано.",
        (En, ConfirmTitle) => "Confirm cleaning",
        (Ru, ConfirmTitle) => "Подтвердите очистку",
        (En, ConfirmBody) => {
            "Permanently delete the selected items? This cannot be undone."
        }
        (Ru, ConfirmBody) => "Безвозвратно удалить выбранное? Это действие необратимо.",
        (En, Yes) => "Delete",
        (Ru, Yes) => "Удалить",
        (En, Cancel) => "Cancel",
        (Ru, Cancel) => "Отмена",
        (En, DiskRecovered) => "Disk space recovered",
        (Ru, DiskRecovered) => "Освобождено места",
        (En, DiskToRecover) => "Disk space to be recovered",
        (Ru, DiskToRecover) => "Будет освобождено",
        (En, FilesDeleted) => "Files deleted",
        (Ru, FilesDeleted) => "Удалено файлов",
        (En, SpecialOps) => "Special operations",
        (Ru, SpecialOps) => "Особых операций",
        (En, Errors) => "Errors",
        (Ru, Errors) => "Ошибок",
        (En, Aborted) => "(aborted)",
        (Ru, Aborted) => "(прервано)",
        (En, CleanersLoaded) => "cleaners loaded",
        (Ru, CleanersLoaded) => "чистильщиков загружено",
        (En, AddCustom) => "Add…",
        (Ru, AddCustom) => "Добавить…",
        (En, OpenFolder) => "Folder",
        (Ru, OpenFolder) => "Папка",
        (En, CustomWarning) => {
            "Custom cleaners can delete any files. Add only ones you trust."
        }
        (Ru, CustomWarning) => {
            "Свои чистильщики могут удалить любые файлы. Добавляйте только проверенные."
        }
        (En, CustomAdded) => "Custom cleaner added.",
        (Ru, CustomAdded) => "Свой чистильщик добавлен.",
        (En, CustomInvalid) => "Invalid CleanerML file.",
        (Ru, CustomInvalid) => "Неверный файл CleanerML.",
        (En, Filter) => "Filter",
        (Ru, Filter) => "Фильтр",
        (En, ErrorsOnly) => "Errors only",
        (Ru, ErrorsOnly) => "Только ошибки",
        (En, All) => "All",
        (Ru, All) => "Всё",
        (En, Log) => "Log",
        (Ru, Log) => "Журнал",
        (En, LogEmpty) => "Nothing here yet. Run a preview or a clean.",
        (Ru, LogEmpty) => "Пока пусто. Запустите просмотр или очистку.",
        (En, MainHint) => "Tick what to clean. Preview shows the size and deletes nothing; with nothing ticked it measures everything.",
        (Ru, MainHint) => "Отметьте, что очистить. Просмотр ничего не удаляет, а без галочек измеряет всё.",
        (En, LogHint) => "Every file from the last run.",
        (Ru, LogHint) => "Все файлы последнего запуска.",
        (En, Selected) => "Selected",
        (Ru, Selected) => "Выбрано",
        (En, Previewing) => "Previewing",
        (Ru, Previewing) => "Просмотр",
        (En, Cleaning) => "Cleaning",
        (Ru, Cleaning) => "Очистка",
        (En, Attention) => "Please note:",
        (Ru, Attention) => "Обратите внимание:",
        (En, CustomCleaners) => "Custom cleaners",
        (Ru, CustomCleaners) => "Свои чистильщики",
        (En, Safe) => "Safe",
        (Ru, Safe) => "Безопасное",
        (En, Everything) => "All but personal",
        (Ru, Everything) => "Всё, кроме личного",
        (En, Nothing) => "None",
        (Ru, Nothing) => "Ничего",
        (En, EverythingHint) => "Passwords, sessions, history and other personal data is ticked one by one only.",
        (Ru, EverythingHint) => "Пароли, сеансы, история и другое личное отмечается только поштучно.",
        (En, TagRefetch) => "downloaded again",
        (Ru, TagRefetch) => "скачается заново",
        (En, TagPersonal) => "personal",
        (Ru, TagPersonal) => "личное",
        (En, TagAdmin) => "needs admin",
        (Ru, TagAdmin) => "нужен админ",
        (En, ConfirmBodyTrash) => "Delete the selected items? Personal files go to the recycle bin, the rest is deleted for good.",
        (Ru, ConfirmBodyTrash) => "Удалить выбранное? Личные файлы попадут в корзину, остальное удалится насовсем.",
        (En, OpenNow) => "Open now",
        (Ru, OpenNow) => "Сейчас открыты",
        (En, OpenNowHint) => "Files in use will stay. Close the programs yourself or skip them.",
        (Ru, OpenNowHint) => "Занятые файлы останутся. Закройте программы сами или пропустите их.",
        (En, SkipOpen) => "Skip open programs",
        (Ru, SkipOpen) => "Пропустить открытые программы",
        (En, Busy) => "In use",
        (Ru, Busy) => "Занято",
        (En, Denied) => "Access denied",
        (Ru, Denied) => "Нет доступа",
        (En, OtherError) => "Error",
        (Ru, OtherError) => "Ошибка",
        (En, FreeSpace) => "Free",
        (Ru, FreeSpace) => "Свободно",
        (En, LastRun) => "Last run",
        (Ru, LastRun) => "Последний запуск",
        (En, History) => "History",
        (Ru, History) => "История",
        (En, HistoryHint) => "Past cleanings, newest first.",
        (Ru, HistoryHint) => "Прошлые очистки, новые сверху.",
        (En, HistoryEmpty) => "No cleanings yet.",
        (Ru, HistoryEmpty) => "Очисток ещё не было.",
        (En, Settings) => "Settings",
        (Ru, Settings) => "Настройки",
        (En, SettingsHint) => "Saved right away.",
        (Ru, SettingsHint) => "Сохраняются сразу.",
        (En, Excludes) => "Never touch",
        (Ru, Excludes) => "Не трогать",
        (En, ExcludesHint) => "These files and folders are never deleted, even when a rule matches them.",
        (Ru, ExcludesHint) => "Эти файлы и папки не удаляются никогда, даже если подходят под правило.",
        (En, AddFolder) => "Add folder…",
        (Ru, AddFolder) => "Добавить папку…",
        (En, AddFile) => "Add file…",
        (Ru, AddFile) => "Добавить файл…",
        (En, Remove) => "Remove",
        (Ru, Remove) => "Убрать",
        (En, Trash) => "Personal files to the recycle bin",
        (Ru, Trash) => "Личные файлы — в корзину",
        (En, TrashHint) => "Passwords, sessions and the like can be restored. Space is freed once the bin is emptied.",
        (Ru, TrashHint) => "Пароли, сеансы и прочее личное можно будет вернуть. Место освободится после очистки корзины.",
        (En, Schedule) => "Scheduled cleaning",
        (Ru, Schedule) => "Очистка по расписанию",
        (En, ScheduleHint) => "Cleans what is ticked except personal data and skips open programs. Nothing stays in the background: the Windows Task Scheduler starts it.",
        (Ru, ScheduleHint) => "Чистит отмеченное, кроме личного, и пропускает открытые программы. В фоне ничего не висит: запускает Планировщик Windows.",
        (En, Off) => "Off",
        (Ru, Off) => "Выключена",
        (En, Weekly) => "Weekly",
        (Ru, Weekly) => "Раз в неделю",
        (En, Monthly) => "Monthly",
        (Ru, Monthly) => "Раз в месяц",
        (En, Admin) => "Administrator rights",
        (Ru, Admin) => "Права администратора",
        (En, AdminYes) => "Granted: every option works.",
        (Ru, AdminYes) => "Есть: доступны все пункты.",
        (En, AdminNo) => "Without them, options marked “needs admin” do not work.",
        (Ru, AdminNo) => "Без них пункты с пометкой «нужен админ» не сработают.",
        (En, AdminRestart) => "Restart as administrator",
        (Ru, AdminRestart) => "Перезапустить с правами",
        (En, TagManual) => "by hand only",
        (Ru, TagManual) => "только вручную",
        (En, NotFound) => "Not found on this computer",
        (Ru, NotFound) => "Не найдено на этом компьютере",
        (En, Show) => "Show",
        (Ru, Show) => "Показать",
        (En, Hide) => "Hide",
        (Ru, Hide) => "Скрыть",
        (En, ScheduleFailed) => "The Windows Task Scheduler refused the task.",
        (Ru, ScheduleFailed) => "Планировщик Windows не принял задание.",
        (En, Emptied) => "Recycle bin emptied",
        (Ru, Emptied) => "Корзина очищена",
        (En, ToEmpty) => "Empty recycle bin",
        (Ru, ToEmpty) => "Очистить корзину",
        (En, RegKey) => "Registry key",
        (Ru, RegKey) => "Ключ реестра",
        (En, Compacted) => "Database compacted",
        (Ru, Compacted) => "Сжата база",
        (En, FileCleaned) => "File cleaned",
        (Ru, FileCleaned) => "Очищен файл",
        (En, ClipboardLine) => "Clipboard",
        (Ru, ClipboardLine) => "Буфер обмена",
        (En, CommandLine) => "Command",
        (Ru, CommandLine) => "Команда",
        (En, Deleted) => "Deleted",
        (Ru, Deleted) => "Удалено",
        (En, ToDelete) => "To be deleted",
        (Ru, ToDelete) => "Будет удалено",
        (En, ToBin) => "To recycle bin",
        (Ru, ToBin) => "В корзину",
    }
}
