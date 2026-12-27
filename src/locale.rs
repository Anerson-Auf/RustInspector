use std::{
    path::PathBuf,
    sync::atomic::{AtomicU8, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Language {
    System,
    English,
    Russian,
}
static CHOICE: AtomicU8 = AtomicU8::new(0);
static RUSSIAN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn path() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA"))
        .join("RustInspector")
        .join("language")
}
fn parse(code: &str) -> Language {
    match code.trim() {
        "en" => Language::English,
        "ru" => Language::Russian,
        _ => Language::System,
    }
}
pub fn choice() -> Language {
    match CHOICE.load(Ordering::Relaxed) {
        1 => Language::English,
        2 => Language::Russian,
        _ => Language::System,
    }
}
fn resolve(choice: Language, system: &str) -> bool {
    match choice {
        Language::System => system
            .split(['-', '_'])
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case("ru")),
        Language::English => false,
        Language::Russian => true,
    }
}
pub fn apply(choice: Language) {
    let ru = resolve(choice, &sys_locale::get_locale().unwrap_or_default());
    CHOICE.store(choice as u8, Ordering::Relaxed);
    RUSSIAN.store(ru, Ordering::Relaxed);
    gpui_kit::component::set_locale(if ru { "ru" } else { "en" });
}
pub fn load() {
    let mut lang = parse(&std::fs::read_to_string(path()).unwrap_or_default());
    if cfg!(feature = "preview")
        && let Ok(code) = std::env::var("RI_LANGUAGE")
    {
        lang = parse(&code)
    }
    apply(lang);
}
pub fn save(lang: Language) -> std::io::Result<()> {
    std::fs::write(
        path(),
        match lang {
            Language::System => "system",
            Language::English => "en",
            Language::Russian => "ru",
        },
    )?;
    apply(lang);
    Ok(())
}
pub fn russian() -> bool {
    RUSSIAN.load(Ordering::Relaxed)
}
pub fn metadata(extra: &str) -> String {
    extra
        .split(" · ")
        .map(|part| {
            if part.ends_with(" B") && russian() {
                format!("{} Б", part.trim_end_matches(" B"))
            } else {
                t(part).to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(" · ")
}
pub fn t(key: &str) -> &str {
    if !russian() {
        return key;
    }
    match key {
        "Open RustInspector" => "Открыть RustInspector",
        "Exit" => "Выйти",
        "Command line" => "Командная строка",
        "Copy command" => "Копировать команду",
        "Open parent" => "Открыть родителя",
        "Not captured" => "Команда недоступна",
        "Collapse group" => "Свернуть группу",
        "Expand group" => "Развернуть группу",
        "Only this operation" => "Только эта операция",
        "Only this protocol" => "Только этот протокол",
        "Filter by name" => "По имени",
        "Reset filters" => "Сбросить фильтры",
        "Launch details" => "Параметры запуска",
        "Inspect packets…" => "Посмотреть пакеты…",
        "Copy file path" => "Копировать путь к файлу",
        "Copy address" => "Копировать адрес",
        "Copy packet preview" => "Копировать предпросмотр",
        "Copy PID" => "Копировать PID",
        "Copy executable path" => "Копировать путь к программе",
        "Copy name" => "Копировать имя",
        "Packets" => "Пакеты",
        "Headers" => "Заголовки",
        "Payload" => "Данные",
        "Local" => "Источник",
        "Stop capture" => "Стоп",
        "Choose process" => "Выбрать процесс",
        "Right-click a live process → Inspect packets… → Start" => {
            "ПКМ по запущенному процессу → Посмотреть пакеты… → Начать"
        }
        "Outgoing only · 2 min · 128 previews in RAM · may contain private data" => {
            "Исходящие · 2 мин · 128 пакетов в ОЗУ · возможны личные данные"
        }
        "Recording" => "Запись",
        "Stopped" => "Остановлено",
        "Stop" => "Стоп",
        "Start" => "Начать",
        "Clear" => "Очистить",
        "Process reads" => "Чтение файлов",
        "Reads do not prove these files were sent." => "Чтение не доказывает отправку этих файлов.",
        "Encrypted or binary · content hidden" => {
            "Шифрование или двоичные данные · содержимое скрыто"
        }
        "Text preview · masking is best effort" => {
            "Открытый текст · часть секретов может остаться видимой"
        }
        "Hex of masked preview" => "Hex после маскирования",
        "No data in this packet" => "В пакете нет таких данных",
        "First 2 KiB only" => "Только первые 2 КиБ",
        "Install Npcap to inspect packets" => "Для пакетов нужен Npcap",
        "Npcap unavailable · check permissions" => "Нет доступа к Npcap · проверьте права",
        "Socket table unavailable" => "Таблица соединений недоступна",
        "Capture unavailable" => "Не удалось начать запись",
        "Process ended or inaccessible" => "Процесс завершён или недоступен",
        "Program Files is unavailable" => "Нет Program Files",
        "Install GitHub CLI for updates" => "Для обновления установите GitHub CLI",
        "Check release access and run gh auth login" => {
            "Проверьте доступ к Releases и gh auth login"
        }
        "Invalid release tag" => "Некорректный тег",
        "Invalid update size" => "Некорректный размер обновления",
        "Signed update unavailable" => "Подписанное обновление пока недоступно",
        "Download interrupted" => "Загрузка прервана",
        "Update key mismatch" => "Не совпадает ключ обновлений",
        "Invalid update signature" => "Неверная подпись обновления",
        "Run the installed app" => "Запустите установленную версию",
        "Later" => "Позже",
        "Reminder in 24 hours" => "Напомню через сутки",
        "Download" => "Загрузить",
        "Downloading update" => "Загрузка обновления",
        "Verifying signature…" => "Проверка подписи…",
        "Restart and install" => "Перезапустить и установить",
        "Up to date" => "Установлена последняя версия",
        "Missing asset ID" => "Нет ID файла",
        "Success" => "Успешно",
        "Access denied" => "Нет доступа",
        "Not found" => "Не найдено",
        "In use" => "Занято",
        "Time" => "Время",
        "Last seen" => "Последний раз",
        "Process" => "Процесс",
        "Operation" => "Операция",
        "Protocol" => "Протокол",
        "Path" => "Путь",
        "Address" => "Адрес",
        "Events" => "Событий",
        "Size" => "Объём",
        "Result" => "Результат",
        "In" => "Вход",
        "Out" => "Выход",
        "View" => "Вид",
        "Reset" => "Сбросить",
        "✓ Errors" => "✓ Ошибки",
        "Errors" => "Ошибки",
        "All processes" => "Все процессы",
        "File" => "Файл",
        "Close" => "Закрыть",
        "Event" => "Событие",
        "Result unavailable" => "Результат недоступен",
        "Copy" => "Копировать",
        "Copied" => "Скопировано",
        "Filter by path" => "По этому пути",
        "Filter by address" => "По адресу",
        "Only this process" => "Только этот процесс",
        "Show details" => "Показать детали",
        "Overview" => "Обзор",
        "Operations" => "Операции",
        "Details" => "Детали",
        "15 min" => "15 мин",
        "1 hour" => "Час",
        "24 hours" => "Сутки",
        "All time" => "Всё время",
        "All" => "Все",
        "Temporary or shared folder" => "Временная или общая папка",
        "Script host or interpreter" => "Запуск через интерпретатор",
        "Unquoted path with spaces" => "Пробелы в пути без кавычек",
        "User" => "Пользователь",
        "System" => "Система",
        " · disabled" => " · выкл.",
        "User folder" => "Папка пользователя",
        "Shared folder" => "Общая папка",
        "Service · automatic" => "Служба · авто",
        "Service" => "Служба",
        "TCP snapshots · run as administrator for ETW" => {
            "Снимки TCP · для ETW запустите от администратора"
        }
        " · TCP table unavailable" => " · таблица TCP недоступна",
        "Open" => "Открытие",
        "Create" => "Создание",
        "Read" => "Чтение",
        "Write" => "Запись",
        "Rename" => "Переименование",
        "Delete" => "Удаление",
        "This PID now belongs to another process" => "PID уже занят другим процессом",
        "Protected process" => "Защищённый процесс",
        "Cannot rule out a critical system process" => "Нельзя исключить системный процесс",
        "By app" => "По приложениям",
        "By PID" => "По PID",
        "Continue without elevation" => "Продолжить без прав",
        "Processes" => "Процессы",
        "History" => "История",
        "Network" => "Сеть",
        "Files" => "Файлы",
        "Activity" => "Нагрузка",
        "Startup" => "Автозагрузка",
        "Memory growth" => "Рост памяти",
        "B" => "Б",
        "KiB" => "КиБ",
        "MiB" => "МиБ",
        "GiB" => "ГиБ",
        "TiB" => "ТиБ",
        "Search  ·  Ctrl F" => "Поиск  ·  Ctrl F",
        "Checking for updates…" => "Проверяем обновления…",
        "Collection stopped · restart RustInspector" => {
            "Сбор остановлен · перезапустите приложение"
        }
        "Memory" => "Память",
        "Private" => "Частная",
        "Private bytes" => "Частная память",
        "Read/s" => "Чтение/с",
        "Write/s" => "Запись/с",
        "Started" => "Запуск",
        "Status" => "Статус",
        "Name" => "Имя",
        "Source" => "Источник",
        "Command" => "Команда",
        "Review" => "Проверить",
        "Change" => "Динамика",
        "Cause" => "Причина",
        "Network/s" => "Сеть/с",
        "Exited" => "Завершён",
        "Running" => "Активен",
        "Unknown" => "Неизвестно",
        "Loading…" => "Получаем данные…",
        "No events. Run RustInspector as administrator to capture file activity." => {
            "Нет записей. Для сбора файловых событий запустите RustInspector от администратора."
        }
        "No sustained growth detected. The first assessment takes 10 minutes." => {
            "Устойчивого роста пока нет. Для оценки нужны 10 минут наблюдений."
        }
        "No matching records" => "Нет записей по заданному фильтру",
        "STARTUP" => "АВТОЗАГРУЗКА",
        "PROCESS" => "ПРОЦЕСС",
        "Path unavailable" => "Путь недоступен",
        "Review the command manually. RustInspector never executes it." => {
            "Признаки требуют ручной проверки. Команда не запускается."
        }
        "No longer observed" => "Сейчас не наблюдается",
        "Process network" => "Сеть процесса",
        "Process files" => "Файлы процесса",
        "Unsaved changes will be lost." => "Несохранённые данные будут потеряны.",
        "Confirm end" => "Да, завершить",
        "End process" => "Завершить процесс",
        "Request sent" => "Запрос отправлен",
        "Cancel" => "Отмена",
        "Older" => "Раньше",
        "Newer" => "Позже",
        "I/O per second" => "I/O в секунду",
        "RECENT REQUESTS AND CONNECTIONS" => "ПОСЛЕДНИЕ ЗАПРОСЫ И СОЕДИНЕНИЯ",
        "TIME       CPU       MEMORY       PRIVATE" => "ВРЕМЯ       CPU       ПАМЯТЬ       ЧАСТНАЯ",
        "History only · run as administrator to record file events" => {
            "Чтение архива · для записи нужен ETW с правами администратора"
        }
        "One total per process and path or address" => {
            "По одному итогу на процесс и путь или адрес"
        }
        "Events grouped by type and minute" => "События одного типа за минуту",
        "Individual events · requested size · result when available" => {
            "Отдельные события · объём по запросу · результат при наличии"
        }
        "DNS and HTTP events · traffic per interval · TLS payload hidden" => {
            "DNS и HTTP по событиям · трафик за интервал сбора · TLS скрыт"
        }
        "Run, RunOnce, startup folders and services · items to review" => {
            "Run, RunOnce, папки Startup и службы · признаки для проверки"
        }
        "Dominant CPU, I/O or network activity in the latest interval" => {
            "Главный источник активности по CPU, I/O и сети за последний интервал"
        }
        "Private bytes · at least 32 MiB in 10 minutes with growth in 16 of 20 intervals" => {
            "Частная память · рост от 32 МиБ за 10 минут в 16 из 20 интервалов"
        }
        "Recent launches · unknown status indicates a gap in monitoring" => {
            "Последние запуски · неизвестный статус означает перерыв в наблюдении"
        }
        "I/O includes files, devices and network traffic" => {
            "I/O включает файлы, устройства и сеть"
        }
        "Resume" => "Продолжить",
        "Pause" => "Пауза",
        "Disk / s" => "Диск / с",
        "Network / s" => "Сеть / с",
        "Table paused · recording continues" => "Таблица на паузе · запись продолжается",
        "Back" => "Назад",
        "Next" => "Далее",
        "Update" => "Обновить",
        "Sample data" => "Демонстрационные данные",
        "Settings" => "Настройки",
        "Language" => "Язык",
        "Automatic" => "Как в Windows",
        "Could not save language" => "Не удалось сохранить язык",
        "Minute archive" => "Архив за минуту",
        "form" => "форма",
        "text" => "текст",
        "binary" => "бинарные данные",
        _ => key,
    }
}
macro_rules! localized {
    ($en:literal,$ru:literal $(,$arg:expr)* $(,)?)=>{
        if crate::locale::russian(){format!($ru $(,$arg)*)}else{format!($en $(,$arg)*)}
    }
}
pub(crate) use localized;

#[test]
fn language_selection() {
    use Language::*;
    assert!(resolve(System, "ru-RU"));
    assert!(resolve(System, "RU_ua"));
    assert!(!resolve(System, "en-GB"));
    assert!(!resolve(System, "es"));
    assert!(!resolve(English, "ru-RU"));
    assert!(resolve(Russian, "en-US"));
    for (code, v) in [
        ("ru", Russian),
        ("en", English),
        ("system", System),
        ("??", System),
    ] {
        assert_eq!(parse(code), v);
    }
}
