use crate::Process;
use winreg::{RegKey, enums::*};

fn assess(raw: &str) -> String {
    let s = raw.trim().to_lowercase();
    let mut flags = Vec::new();
    if [r"\temp\", r"\downloads\", r"\users\public\", r"%temp%"]
        .iter()
        .any(|d| s.contains(d))
    {
        flags.push(crate::locale::t("Temporary or shared folder"));
    }
    if [
        "powershell",
        "wscript",
        "cscript",
        "mshta",
        "rundll32",
        "cmd.exe",
        "pwsh",
    ]
    .iter()
    .any(|d| s.contains(d))
    {
        flags.push(crate::locale::t("Script host or interpreter"));
    }
    if !s.starts_with('"')
        && s.split_once(".exe")
            .is_some_and(|(path, _)| path.contains(' '))
    {
        flags.push(crate::locale::t("Unquoted path with spaces"))
    }
    flags.join(" · ")
}

pub fn scan() -> Vec<Process> {
    let mut rows = Vec::new();
    for (root, scope) in [
        (HKEY_CURRENT_USER, crate::locale::t("User")),
        (HKEY_LOCAL_MACHINE, crate::locale::t("System")),
    ] {
        let hive = RegKey::predef(root);
        for dir in ["Run", "RunOnce"] {
            for (prefix, version) in [("", ""), (r"WOW6432Node\", " x86")] {
                let location = format!(r"Software\{prefix}Microsoft\Windows\CurrentVersion\{dir}");
                if let Ok(key) = hive.open_subkey(&location) {
                    for (name, _) in key.enum_values().flatten() {
                        if let Ok(path) = key.get_value::<String, _>(&name) {
                            let approved = if prefix.is_empty() { "Run" } else { "Run32" };
                            let disabled=dir=="Run" && hive.open_subkey(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\{approved}"))
                                .and_then(|k|k.get_raw_value(&name)).is_ok_and(|v|matches!(v.bytes.first(),Some(3|7)));
                            rows.push(Process {
                                name,
                                flag: assess(&path),
                                path,
                                source: format!(
                                    "{scope} · {dir}{version}{}",
                                    if disabled {
                                        crate::locale::t(" · disabled")
                                    } else {
                                        ""
                                    }
                                ),
                                ..Default::default()
                            })
                        }
                    }
                }
            }
        }
    }
    for (var, source) in [
        ("APPDATA", crate::locale::t("User folder")),
        ("ProgramData", crate::locale::t("Shared folder")),
    ] {
        if let Ok(base) = std::env::var(var)
            && let Ok(dir) = std::fs::read_dir(format!(
                r"{base}\Microsoft\Windows\Start Menu\Programs\Startup"
            ))
        {
            for item in dir.flatten() {
                let name = item.file_name().to_string_lossy().to_string();
                if !name.eq_ignore_ascii_case("desktop.ini") {
                    let path = item.path().display().to_string();
                    rows.push(Process {
                        name,
                        flag: assess(&path),
                        path,
                        source: source.into(),
                        ..Default::default()
                    });
                }
            }
        }
    }
    if let Ok(services) =
        RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SYSTEM\CurrentControlSet\Services")
    {
        for name in services.enum_keys().flatten() {
            if let Ok(key) = services.open_subkey(&name)
                && key.get_value::<u32, _>("Start").ok() == Some(2)
                && key.get_value::<u32, _>("Type").is_ok_and(|v| v & 48 != 0)
                && let Ok(path) = key.get_value::<String, _>("ImagePath")
            {
                rows.push(Process {
                    name,
                    flag: assess(&path),
                    path,
                    source: crate::locale::t("Service · automatic").into(),
                    ..Default::default()
                })
            }
        }
    }
    rows.sort_by_key(|r| {
        (
            r.flag.is_empty(),
            r.source.starts_with(crate::locale::t("Service")),
            r.name.to_lowercase(),
        )
    });
    for (i, row) in rows.iter_mut().enumerate() {
        row.key.1 = i as i64 + 1;
    }
    rows
}

#[test]
fn startup_flags() {
    assert!(assess(r#""C:\Program Files\App\a.exe" --start"#).is_empty());
    assert!(!assess(r"powershell.exe C:\Temp\launch.ps1").is_empty());
}
