<div align="center">

<img src="assets/icon.png" width="160" alt="bbrust">

# bbrust

Clean up disk space on Windows — fast, careful, in a single small `.exe`.

**English** · [Русский](#русский)

</div>

## English

A fast, lightweight **Windows** disk cleaner — a Rust rewrite of [BleachBit](https://www.bleachbit.org).

bbrust frees disk space by clearing caches, temporary files, logs and other junk from the apps
you use. It ships as a **single ~2.5 MB executable** with no installer and no external
dependencies.

> **Why a rewrite?** The original BleachBit (Python + GTK) runs its cleaning on the UI thread, so
> the window freezes during long operations. bbrust runs all cleaning on a background thread and
> streams progress to the UI — **the interface never freezes**. It's also a fraction of the size:
> a single 2.5 MB `.exe` versus ~45 MB of DLLs and a bundled Python/GTK runtime.

## Screenshots

| Choosing what to clean | Result | Settings |
|---|---|---|
| <a href="docs/options_en.png"><img src="docs/options_en.png" alt="List of options with explanations"></a> | <a href="docs/result_en.png"><img src="docs/result_en.png" alt="Result of a cleaning"></a> | <a href="docs/settings_en.png"><img src="docs/settings_en.png" alt="Settings"></a> |

## Features

- **Never freezes** — cleaning runs off the UI thread.
- **Tiny & portable** — one self-contained `.exe`, no install, no DLLs.
- **Preview before deleting** — see exactly what (and how much) would be removed.
- **Every option explained** — what it removes, and whether it is safe, will be downloaded again or
  is personal. Personal data (passwords, sessions, history) is only ever ticked one by one.
- **Careful** — personal files go to the recycle bin, exclusions are never touched, Windows and
  profile folders are protected, open programs are listed before cleaning.
- **Clear result** — what was in use (and by which program), what was denied, free space before and
  after, history of past cleanings.
- **Scheduled cleaning** — weekly or monthly through the Windows Task Scheduler, no background service.
- **Organized by category** — Browsers, Communication, Office, Files, Media, Development, System.
- **Per-app and per-option checkboxes** — tick a whole app or pick individual items.
- **English / Русский** UI, including translated cleaner names.
- **Only what you have** — programs that are not on the computer are hidden.
- **Remembers your settings** — language and selections persist between runs.
- **Custom cleaners** — add your own cleanup rules through the UI.
- **CLI mode** — script it with `--list` / `--preview` / `--clean`.

## Speed

| What | Time |
|---|---|
| Preview of all 197 options: 24.5 GB in about 25,000 entries | 4.2 s |
| Preview of the temp folder: 17,000 entries | 1.35 s |
| Deleting 8,000 small files, 4 threads (as bbrust does) | 0.65 s |
| The same with 1 thread | 1.7–1.8 s |

Ryzen 5 6600H, NVMe SSD, Windows 11. Medians of repeated runs of the release build, with the disk
cache warm; the first run after a reboot is slower. Your numbers depend on how many files there are.

## Download & run

Grab `bbrust.exe` from the [Releases](../../releases) page (or build it yourself, below) and just
run it — no installation required.

> ⚠️ A disk cleaner permanently deletes files. Use **Preview** first, and double-check your
> selection before clicking **Clean**.

## Usage

### Graphical app

Launch `bbrust.exe` with no arguments. Tick the apps or individual items you want to clean, then:

- **Preview** — a dry run that shows what would be deleted and how much space you'd recover.
- **Clean** — actually delete (asks for confirmation).
- **Abort** — stop a running operation at any time.

With nothing ticked, **Preview** measures everything. The left panel lists the categories, the log,
the settings and the language switch. The checkbox of a category or an app ticks all of its options
except personal ones.

### Command line

```
bbrust --list                      list all cleaners and their options
bbrust --preview <cleaner.option>  show what would be deleted (dry run)
bbrust --clean   <cleaner.option>  delete for real
bbrust --cleaners-dir <path>       use a different cleaners directory
```

Example: `bbrust --preview google_chrome.cache firefox.cache`

## Custom cleaners

Cleaners are plain XML files (BleachBit's **CleanerML** format). The built-in set is **embedded in
the executable**, so the app is fully self-contained — no `cleaners` folder needs to ship alongside
it. To add your own, click **Add…** under *Settings → Custom cleaners* and pick an `.xml` file — it's validated
and copied into `%APPDATA%\bbrust\cleaners\`, which is loaded in addition to (and can override) the
built-in cleaners. **Folder** opens that directory.

A minimal cleaner looks like this:

```xml
<cleaner id="myapp">
  <label>My App</label>
  <description>Example application</description>
  <option id="cache">
    <label>Cache</label>
    <description>Delete the cache</description>
    <action command="delete" search="walk.all" path="%APPDATA%\MyApp\cache"/>
  </option>
</cleaner>
```

Add `risk="safe"` or `risk="refetch"` to an `<option>` to include it in the group checkboxes and
scheduled cleaning; an option without it counts as personal.

> Custom cleaners can delete any files they point at — only add ones you trust.

## What's different from BleachBit

bbrust is a focused, Windows-only rewrite in Rust. The advantages over the original:

- **The UI never freezes.** Cleaning runs on a background thread and streams progress to the UI over
  a channel. BleachBit runs cleaning on the GTK main thread, so it hangs while working.
- **A single small `.exe`** (~2.5 MB) with no Python runtime, no GTK, and no DLLs to install or ship.
- **Fast startup** — no interpreter or large framework to load.
- **Curated, relevant cleaner list** — only mainstream, still-maintained Windows apps; the ~40
  Linux/Unix entries that never applied on Windows are gone.
- **Extensible** — the built-in cleaners are embedded in the exe, and you can drop your own CleanerML
  `.xml` files into `%APPDATA%\bbrust\cleaners\` to add or override them, no rebuild needed.

To stay small and safe, a few things are left out:

- **Browser history cleaning** (`chrome.*` / `mozilla.*` / cookies) is omitted — it needs fragile,
  version-specific database surgery and risks deleting bookmarks. Browser **cache** cleaning still
  works via normal file deletion.
- Also dropped: document shredding decoys, Winapp2.ini import, deep scan, auto-update, and all
  Linux/Unix support.

## Building from source

Requires the Rust toolchain. On Windows without Visual Studio, use the GNU toolchain (it links with
MinGW `gcc`):

```sh
rustup default stable-x86_64-pc-windows-gnu
cargo build --release
```

For the smallest binary, compress the result with [UPX](https://upx.github.io/):
`upx --best target/release/bbrust.exe`.

Run the tests with `cargo test`.

## Credits & license

bbrust is a fork of [BleachBit](https://www.bleachbit.org) by Andrew Ziem and contributors.
Many ideas and cache locations came from other open cleaners. Thank you!

| Project | Author | License | Thanks for |
|---|---|---|---|
| [BleachBit](https://www.bleachbit.org) | Andrew Ziem and contributors | GPL-3.0-or-later | the original: CleanerML format, cleaner definitions, Russian translations |
| [MangoDisk](https://github.com/harry0703/MangoDisk) | harry0703 | GPL-3.0 | cache paths of many programs, the selection modes with sizes, the look of the interface |
| [Kleaner](https://github.com/Swaksm/Kleaner) | Swaksm | MIT | cleaning targets, minimum file age, explanations, risk levels, sparing LevelDB, guard against swapped folders, history |
| [MultronWcleaner](https://github.com/Multron-Community/MultronWcleaner) | winball501 | MIT | exclusions, open-program warning, detailed summary, parallel deletion |
| [DiskMate](https://github.com/cjxhaaa/diskmate) | cjxhaaa | MIT | protected folders, risk levels, real size on disk |
| [Rusty-Cleaner](https://github.com/rainers2002/Rusty-Cleaner) | rainers2002 | MIT | graphics cache paths, exclusions |
| [windows-disk-cleaner-skill](https://github.com/std-microblock/windows-disk-cleaner-skill) | std-microblock | Apache-2.0 | showing which program holds a file |
| [DiskCleaner](https://github.com/civilian7/DiskCleaner) | Youngje Ahn (civilian7) | MIT | one-click safe selection, recycle bin for personal files |
| [Jharu](https://github.com/riponcm/Jharu) | riponcm | Apache-2.0 | one-click safe selection, recycle bin for personal files |
| [cleaner](https://github.com/vyrti/cleaner) | vyrti | MIT / Apache-2.0 | developer cache paths |
| [NeatDisk](https://github.com/p145085/NeatDisk) | p145085 | proprietary | the idea of scheduled cleaning (no code used) |

No code was copied from the projects below BleachBit: only ideas and folder paths.

Licensed under the **GNU GPL v3 or later** (GPL-3.0-or-later), the same as BleachBit. See
[COPYING](COPYING).

---

## Русский

Быстрый и лёгкий очиститель диска для **Windows** — переписанный на Rust [BleachBit](https://www.bleachbit.org).

bbrust освобождает место на диске, удаляя кэши, временные файлы, логи и прочий мусор используемых
вами приложений. Поставляется **одним файлом `.exe` (~2.5 МБ)** — без установщика и без внешних
зависимостей.

> **Зачем переписывать?** Оригинальный BleachBit (Python + GTK) выполняет очистку в потоке
> интерфейса, поэтому окно зависает во время долгих операций. bbrust выполняет всю очистку в фоновом
> потоке и передаёт прогресс в интерфейс — **окно никогда не зависает**. И он во много раз меньше:
> один `.exe` на 2.5 МБ против ~45 МБ DLL и встроенной среды Python/GTK.

### Снимки экрана

| Выбор, что чистить | Итог очистки | Настройки |
|---|---|---|
| <a href="docs/options_ru.png"><img src="docs/options_ru.png" alt="Список пунктов с пояснениями"></a> | <a href="docs/result_ru.png"><img src="docs/result_ru.png" alt="Итог очистки"></a> | <a href="docs/settings_ru.png"><img src="docs/settings_ru.png" alt="Настройки"></a> |

### Возможности

- **Не зависает** — очистка идёт вне потока интерфейса.
- **Компактный и портативный** — один самодостаточный `.exe`, без установки и DLL.
- **Предпросмотр перед удалением** — видно, что именно (и сколько) будет удалено.
- **Пояснение у каждого пункта** — что удалится и чем это грозит: безопасно, скачается заново или
  личное. Личное (пароли, сеансы, история) отмечается только поштучно.
- **Осторожность** — личные файлы уходят в корзину, исключения не трогаются никогда, папки Windows и
  профиля защищены, открытые программы видны до очистки.
- **Понятный итог** — что занято и какой программой, куда нет доступа, свободное место до и после,
  история прошлых очисток.
- **Очистка по расписанию** — раз в неделю или месяц через Планировщик Windows, без фоновой службы.
- **Группировка по категориям** — браузеры, общение, офис, файлы, медиа, разработка, система.
- **Флажки по приложению и по пункту** — можно отметить целое приложение или отдельные элементы.
- **Интерфейс English / Русский**, включая переведённые названия чистильщиков.
- **Только нужное** — программы, которых нет на компьютере, скрыты.
- **Запоминает настройки** — язык и выбор сохраняются между запусками.
- **Свои чистильщики** — добавляйте собственные правила очистки через интерфейс.
- **Режим командной строки** — `--list` / `--preview` / `--clean`.

### Скорость

| Что | Время |
|---|---|
| Просмотр всех 197 пунктов: 24,5 ГБ, около 25 000 записей | 4,2 с |
| Просмотр папки Temp: 17 000 записей | 1,35 с |
| Удаление 8000 мелких файлов в 4 потока (так работает bbrust) | 0,65 с |
| То же в 1 поток | 1,7–1,8 с |

Ryzen 5 6600H, NVMe SSD, Windows 11. Медианы повторных запусков релизной сборки при прогретом кэше
диска; первый запуск после перезагрузки медленнее. Ваши числа зависят от количества файлов.

### Загрузка и запуск

Скачайте `bbrust.exe` со страницы [Releases](../../releases) (или соберите сами, см. ниже) и просто
запустите — установка не требуется.

> ⚠️ Очиститель диска удаляет файлы безвозвратно. Сначала используйте **Просмотр** и проверяйте
> выбор перед нажатием **Очистить**.

### Использование

#### Графическое приложение

Запустите `bbrust.exe` без аргументов. Отметьте приложения или отдельные пункты, затем:

- **Просмотр** — пробный прогон: показывает, что будет удалено и сколько места освободится.
- **Очистить** — реальное удаление (с подтверждением).
- **Прервать** — остановить выполняемую операцию в любой момент.

Без галочек **Просмотр** измеряет всё. В левой панели — категории, журнал, настройки и переключатель
языка. Флажок категории или приложения отмечает все пункты, кроме личных.

#### Командная строка

```
bbrust --list                      список всех чистильщиков и их пунктов
bbrust --preview <cleaner.option>  показать, что будет удалено (пробный прогон)
bbrust --clean   <cleaner.option>  удалить по-настоящему
bbrust --cleaners-dir <path>       использовать другой каталог чистильщиков
```

Пример: `bbrust --preview google_chrome.cache firefox.cache`

### Свои чистильщики

Чистильщики — это обычные XML-файлы (формат **CleanerML** от BleachBit). Встроенный набор **зашит
в исполняемый файл**, поэтому приложение полностью самодостаточно — папку `cleaners` рядом класть не
нужно. Чтобы добавить свой, нажмите **Добавить…** в «Настройки → Свои чистильщики» и выберите `.xml` — он будет
проверен и скопирован в `%APPDATA%\bbrust\cleaners\`, который загружается дополнительно к встроенным
(и может их переопределять). **Папка** открывает этот каталог.

Минимальный чистильщик выглядит так:

```xml
<cleaner id="myapp">
  <label>My App</label>
  <description>Example application</description>
  <option id="cache">
    <label>Cache</label>
    <description>Delete the cache</description>
    <action command="delete" search="walk.all" path="%APPDATA%\MyApp\cache"/>
  </option>
</cleaner>
```

Добавьте к `<option>` `risk="safe"` или `risk="refetch"`, чтобы пункт попадал под общие флажки и
очистку по расписанию; без этого он считается личным.

> Свои чистильщики могут удалить любые файлы, на которые указывают, — добавляйте только проверенные.

### Чем отличается от BleachBit

bbrust — сфокусированный переписанный под Windows вариант на Rust. Преимущества перед оригиналом:

- **Интерфейс никогда не зависает.** Очистка идёт в фоновом потоке и передаёт прогресс через канал.
  BleachBit выполняет очистку в главном потоке GTK и подвисает во время работы.
- **Один маленький `.exe`** (~2.5 МБ) без среды Python, без GTK и без DLL.
- **Быстрый запуск** — нет интерпретатора и тяжёлого фреймворка.
- **Выверенный список чистильщиков** — только актуальные Windows-приложения; ~40 Linux/Unix-записей,
  не применимых на Windows, удалены.
- **Расширяемость** — встроенные чистильщики зашиты в exe, а свои `.xml` можно класть в
  `%APPDATA%\bbrust\cleaners\` для добавления или переопределения, без пересборки.

Ради компактности и безопасности кое-что не вошло:

- **Очистка истории браузеров** (`chrome.*` / `mozilla.*` / cookies) исключена — она требует хрупких
  операций с базами, зависящих от версии, и рискует удалить закладки. Очистка **кэша** браузеров
  работает обычным удалением файлов.
- Также убрано: маскирующее затирание документов, импорт Winapp2.ini, глубокое сканирование,
  автообновление и вся поддержка Linux/Unix.

### Сборка из исходников

Нужен Rust-тулчейн. На Windows без Visual Studio используйте GNU-тулчейн (линковка через MinGW `gcc`):

```sh
rustup default stable-x86_64-pc-windows-gnu
cargo build --release
```

Для минимального размера сожмите результат через [UPX](https://upx.github.io/):
`upx --best target/release/bbrust.exe`.

Тесты запускаются командой `cargo test`.

### Благодарности и лицензия

bbrust — форк [BleachBit](https://www.bleachbit.org) Эндрю Зима (Andrew Ziem) и контрибьюторов.
Многие идеи и пути к кэшам подсказали другие открытые чистильщики. Спасибо им!

| Проект | Автор | Лицензия | За что |
|---|---|---|---|
| [BleachBit](https://www.bleachbit.org) | Andrew Ziem and contributors | GPL-3.0-or-later | оригинал: формат CleanerML, правила очистки, русский перевод |
| [MangoDisk](https://github.com/harry0703/MangoDisk) | harry0703 | GPL-3.0 | пути кэшей многих программ, режимы выбора с размером, вид интерфейса |
| [Kleaner](https://github.com/Swaksm/Kleaner) | Swaksm | MIT | цели очистки, порог возраста, пояснения, уровни риска, сохранность LevelDB, защита от подмены папок, журнал очисток |
| [MultronWcleaner](https://github.com/Multron-Community/MultronWcleaner) | winball501 | MIT | исключения, предупреждение об открытых программах, подробный итог, параллельное удаление |
| [DiskMate](https://github.com/cjxhaaa/diskmate) | cjxhaaa | MIT | запрет важных папок, уровни риска, настоящее место на диске |
| [Rusty-Cleaner](https://github.com/rainers2002/Rusty-Cleaner) | rainers2002 | MIT | пути кэшей видеокарт, исключения |
| [windows-disk-cleaner-skill](https://github.com/std-microblock/windows-disk-cleaner-skill) | std-microblock | Apache-2.0 | показ программы, которая держит файл |
| [DiskCleaner](https://github.com/civilian7/DiskCleaner) | Youngje Ahn (civilian7) | MIT | выбор безопасного одним нажатием, корзина для личных файлов |
| [Jharu](https://github.com/riponcm/Jharu) | riponcm | Apache-2.0 | выбор безопасного одним нажатием, корзина для личных файлов |
| [cleaner](https://github.com/vyrti/cleaner) | vyrti | MIT / Apache-2.0 | пути кэшей для разработчиков |
| [NeatDisk](https://github.com/p145085/NeatDisk) | p145085 | закрытая | идея очистки по расписанию (код не использован) |

Код из проектов ниже BleachBit не копировался: только идеи и пути к папкам.

Распространяется под **GNU GPL v3 или новее** (GPL-3.0-or-later), как и BleachBit. См.
[COPYING](COPYING).
