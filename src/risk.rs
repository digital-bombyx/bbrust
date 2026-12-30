//! How careful one should be with an option, and a plain explanation of it.
//!
//! A cleaner may state the risk itself (`<option risk="safe|refetch|manual|personal">`).
//! Otherwise it follows from the option id: the bundled cleaners use the same few ids.

use crate::i18n::Lang;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Risk {
    /// Made again by itself.
    Safe,
    /// Has to be downloaded or built again.
    Refetch,
    /// Nothing is lost, but it disturbs the user's work: ticked by hand only.
    Manual,
    /// Something of the user's own is lost: ticked by hand only, goes to the recycle bin.
    Personal,
}

impl Risk {
    /// Never ticked by a common checkbox and never cleaned on a schedule.
    pub fn by_hand(self) -> bool {
        matches!(self, Risk::Manual | Risk::Personal)
    }

    pub fn of(attr: &str, option_id: &str, has_warning: bool) -> Risk {
        match attr {
            "safe" => return Risk::Safe,
            "refetch" => return Risk::Refetch,
            "manual" => return Risk::Manual,
            "personal" => return Risk::Personal,
            _ => {}
        }
        if has_warning {
            return Risk::Personal;
        }
        match option_id {
            "cache" | "media_cache" | "tmp" | "temp" | "log" | "logs" | "debug_logs"
            | "crash_reports" | "memory_dump" | "cryptnet_cache" | "muicache" | "vacuum" => Risk::Safe,
            "ai" | "npm" | "pip" | "cargo" | "scoop" | "ripgrep" => Risk::Refetch,
            _ => Risk::Personal,
        }
    }
}

/// `(option id, or "cleaner.option", Russian, English)`; the specific entry wins.
const EXPLAIN: &[(&str, &str, &str)] = &[
    ("cache", "Временные копии. Откроется чуть медленнее, вход и настройки останутся.", "Temporary copies. Opens a bit slower once; sign-in and settings stay."),
    ("media_cache", "Просмотренные фото и видео. Скачаются снова, когда откроете чат.", "Viewed photos and videos. Downloaded again when you open the chat."),
    ("telegram.temp", "Картинки уведомлений и отчёты о сбоях Telegram.", "Notification pictures and crash reports of Telegram."),
    ("system.tmp", "Остатки работы программ. Удаляется только то, что старше суток.", "Leftovers of programs. Only files older than a day are deleted."),
    ("tmp", "Остатки работы программы, больше не нужны.", "Leftovers of the program, no longer needed."),
    ("temp", "Остатки работы программы, больше не нужны.", "Leftovers of the program, no longer needed."),
    ("logs", "Записи о работе. Нужны только для разбора неполадок.", "Records of past activity. Only useful for troubleshooting."),
    ("log", "Записи о работе. Нужны только для разбора неполадок.", "Records of past activity. Only useful for troubleshooting."),
    ("debug_logs", "Записи о работе. Нужны только для разбора неполадок.", "Records of past activity. Only useful for troubleshooting."),
    ("crash_reports", "Отчёты о сбоях. Нужны только разработчикам.", "Crash reports. Only useful to the developers."),
    ("memory_dump", "Снимок памяти после сбоя. Нужен только разработчикам.", "A memory image after a crash. Only useful to the developers."),
    ("vacuum", "Сжимает базы, ничего не удаляя. Программа должна быть закрыта.", "Compacts databases without deleting anything. Close the program first."),
    ("muicache", "Названия программ, которые запомнил Проводник. Соберутся заново.", "Program names remembered by Explorer. Collected again."),
    ("cryptnet_cache", "Сведения о сертификатах. Windows скачает их снова.", "Certificate data. Windows downloads it again."),
    ("shader_cache", "Заготовки графики. Игры в первый раз запустятся медленнее.", "Prepared graphics code. Games start slower the first time."),
    ("icon_cache", "Картинки значков. Windows нарисует их заново.", "Icon pictures. Windows draws them again."),
    ("web_cache", "Веб-страницы, которые сохранили программы Windows.", "Web pages saved by Windows programs."),
    ("crash_dumps", "Снимки упавших программ. Нужны только для разбора сбоев.", "Images of crashed programs. Only useful for investigating crashes."),
    ("kernel_dumps", "Снимки памяти после синих экранов. Нужны только для разбора сбоев.", "Memory images after blue screens. Only useful for investigating them."),
    ("windows_update", "Скачанные обновления. Незаконченные Windows скачает снова.", "Downloaded updates. Windows downloads unfinished ones again."),
    ("delivery_optimization", "Обновления, которые Windows хранит для раздачи другим компьютерам.", "Updates Windows keeps to share with other computers."),
    ("cbs_logs", "Старые записи об установке обновлений, старше недели.", "Old update logs, older than a week."),
    ("driver_installers", "Распакованные установщики видеодрайверов. Драйвер останется.", "Unpacked graphics driver installers. The driver itself stays."),
    ("ai", "Модели ИИ, которые скачал браузер. Скачаются снова.", "AI models the browser downloaded. Downloaded again."),
    ("npm", "Скачанные пакеты Node.js. Скачаются при следующей установке.", "Downloaded Node.js packages. Fetched at the next install."),
    ("pip", "Скачанные пакеты Python. Скачаются при следующей установке.", "Downloaded Python packages. Fetched at the next install."),
    ("cargo", "Скачанные библиотеки Rust. Скачаются при следующей сборке.", "Downloaded Rust crates. Fetched at the next build."),
    ("scoop", "Скачанные установщики Scoop. Сами программы останутся.", "Downloaded Scoop installers. The programs stay."),
    ("ripgrep", "Скачанная копия ripgrep.", "A downloaded copy of ripgrep."),
    ("nuget", "Скачанные пакеты .NET. Скачаются при следующей сборке.", "Downloaded .NET packages. Fetched at the next build."),
    ("uv", "Скачанные пакеты Python (uv). Скачаются при следующей сборке.", "Downloaded Python (uv) packages. Fetched at the next build."),
    ("bun", "Скачанные пакеты Bun. Скачаются при следующей сборке.", "Downloaded Bun packages. Fetched at the next build."),
    ("gradle", "Скачанные пакеты Gradle. Скачаются при следующей сборке.", "Downloaded Gradle packages. Fetched at the next build."),
    ("yarn", "Скачанные пакеты Yarn. Скачаются при следующей сборке.", "Downloaded Yarn packages. Fetched at the next build."),
    ("go", "Скачанные пакеты Go. Скачаются при следующей сборке.", "Downloaded Go packages. Fetched at the next build."),
    ("poetry", "Скачанные пакеты Poetry. Скачаются при следующей сборке.", "Downloaded Poetry packages. Fetched at the next build."),
    ("cypress", "Скачанные браузеры для тестов. Скачаются при следующей установке.", "Downloaded test browsers. Fetched at the next install."),
    ("puppeteer", "Скачанные браузеры для тестов. Скачаются при следующей установке.", "Downloaded test browsers. Fetched at the next install."),
    ("node_gyp", "Скачанные заголовки Node.js. Скачаются при следующей сборке.", "Downloaded Node.js headers. Fetched at the next build."),
    ("sccache", "Готовые куски сборок. Следующая сборка пойдёт дольше.", "Compiled pieces of builds. The next build takes longer."),
    ("thumbnails", "Эскизы картинок и видео, соберутся заново.", "Picture and video thumbnails, made again."),
    ("shellbags", "Вид, размер и положение окон папок.", "View, size and position of folder windows."),
    ("run", "Команды из окна «Выполнить».", "Commands typed into the Run dialog."),
    ("search_history", "Что вы искали в Проводнике.", "What you searched for in Explorer."),
    ("windows_defender.history", "Записи антивируса о находках и проверках.", "The antivirus's records of findings and scans."),
    ("vim.history", "История файлов, команд и поиска Vim.", "Vim's history of files, commands and searches."),
    ("history", "Список недавно открытого.", "The list of recently opened items."),
    ("index", "Индекс писем, соберётся заново.", "The message index, made again."),
    ("packages", "Скачанные пакеты. Скачаются при следующей сборке.", "Downloaded packages. Fetched at the next build."),
    ("huggingface", "Скачанные модели ИИ. Качать заново долго.", "Downloaded AI models. Slow to download again."),
    ("maven", "Вместе со скачанным пропадут библиотеки, установленные вручную.", "Libraries you installed by hand are lost too."),
    ("game_shaders", "Заготовки графики игр. Steam скачает или соберёт их заново.", "Prepared game graphics. Steam downloads or builds them again."),
    ("clipboard", "То, что вы скопировали последним.", "What you copied last."),
    ("recycle_bin", "Всё, что лежит в корзине, пропадёт насовсем.", "Everything in the recycle bin is gone for good."),
    ("vscode.backup", "Локальная история правок файлов.", "Local edit history of files."),
    ("windows_defender.backup", "Прежние базы антивируса.", "Previous antivirus definitions."),
    ("windows_defender.quarantine", "Файлы, которые антивирус изолировал.", "Files the antivirus isolated."),
    ("claude.backup", "Прежние версии настроек Claude.", "Previous versions of Claude settings."),
    ("claude.session", "История бесед. Память проектов остаётся.", "Conversation history. Project memory is kept."),
    ("backup", "Резервные копии закладок.", "Backups of bookmarks."),
    ("cookies", "Придётся заново войти на сайты и в программу.", "You will have to sign in again."),
    ("passwords", "Сохранённые пароли. На сайты придётся входить заново.", "Saved passwords. You will have to type them again."),
    ("session", "Открытые вкладки не восстановятся.", "Open tabs will not be restored."),
    ("sessionjson", "Открытые вкладки не восстановятся.", "Open tabs will not be restored."),
    ("site_data", "Данные сайтов. На части сайтов придётся войти заново.", "Data of websites. Some will ask you to sign in again."),
    ("site_preferences", "Разрешения и масштаб отдельных сайтов.", "Permissions and zoom of individual sites."),
    ("sync", "Браузер выйдет из учётной записи.", "The browser signs out of your account."),
    ("forms", "Подсказки, которые появляются при заполнении полей.", "Suggestions shown when filling in fields."),
    ("mru", "Список недавно открытого.", "The list of recently opened items."),
    ("recent_documents", "Список недавних документов. Сами документы останутся.", "The list of recent documents. The documents stay."),
    ("recordings", "Записи ваших встреч.", "Recordings of your meetings."),
];

/// A sentence on what the option removes and what changes, if we have one.
pub fn explain(lang: Lang, cleaner: &str, option: &str) -> Option<&'static str> {
    let full = format!("{cleaner}.{option}");
    let find = |id: &str| EXPLAIN.iter().find(|e| e.0 == id);
    find(&full).or_else(|| find(option)).map(|e| match lang {
        Lang::Ru => e.1,
        Lang::En => e.2,
    })
}
