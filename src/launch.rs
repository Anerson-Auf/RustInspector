use ntapi::ntpsapi::{NtQueryInformationProcess, ProcessCommandLineInformation};
use regex::Regex;
use std::sync::{Arc, LazyLock};
use windows_sys::Win32::Foundation::{HANDLE, UNICODE_STRING};

pub fn query(process: HANDLE) -> Option<String> {
    let mut buffer = vec![0usize; 256];
    let mut needed = 0;
    for _ in 0..2 {
        let bytes = size_of_val(buffer.as_slice());
        let status = unsafe {
            NtQueryInformationProcess(
                process.cast(),
                ProcessCommandLineInformation,
                buffer.as_mut_ptr().cast(),
                bytes as u32,
                &mut needed,
            )
        };
        if status < 0 {
            if needed as usize <= bytes || needed > 66048 {
                return None;
            }
            buffer.resize((needed as usize).div_ceil(size_of::<usize>()), 0);
            continue;
        }
        // The returned UNICODE_STRING must point back into this allocation.
        let line = unsafe { &*buffer.as_ptr().cast::<UNICODE_STRING>() };
        let start = (line.Buffer as usize).checked_sub(buffer.as_ptr() as usize)?;
        let len = line.Length as usize;
        if len == 0
            || !len.is_multiple_of(2)
            || !start.is_multiple_of(2)
            || start.checked_add(len)? > bytes
        {
            return None;
        }
        let units = unsafe {
            std::slice::from_raw_parts(buffer.as_ptr().cast::<u16>().add(start / 2), len / 2)
        };
        return Some(String::from_utf16_lossy(units));
    }
    None
}

pub fn clean(raw: &str) -> Arc<str> {
    static SECRETS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r#"(?i)(\b(?:password|passwd|passphrase|pwd|token|access[_-]?token|refresh[_-]?token|secret|client[_-]?secret|api[_-]?key|authorization|cookie|bearer)\b["']?\s*(?:[:=]\s*|\s+))(?:"[^"]*"?|'[^']*'?|[^\s&]+)"#).unwrap()
    });
    static URI: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)([a-z][a-z0-9+.-]*://)[^/\s"@]+@"#).unwrap());
    if raw.is_empty() {
        return Arc::default();
    }
    const LIMIT: usize = 4096;
    let raw = raw.trim_matches('\0');
    let line = raw[..raw.floor_char_boundary(LIMIT)].replace(['\r', '\n', '\0'], " ");
    static AUTH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"(?i)(\b(?:authorization|cookie)\b["']?\s*[:=]\s*).*"#).unwrap()
    });
    let line = AUTH.replace_all(&line, "$1***");
    let line = URI.replace_all(&line, "$1***@");
    let line = SECRETS.replace_all(&line, "$1***");
    // Masking short values can expand the text. Include the marker in the byte limit.
    if raw.len() > LIMIT || line.len() > LIMIT {
        let mut line = line.into_owned();
        line.truncate(line.floor_char_boundary(LIMIT - '…'.len_utf8()));
        line.push('…');
        line.into()
    } else {
        Arc::from(line.as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleaned_command_fits_four_kib_including_the_marker() {
        let exact = "я".repeat(2048);
        assert_eq!(&*clean(&exact), exact);
        for raw in [
            "x".repeat(4097),
            format!("{}я", "x".repeat(4095)),
            "я".repeat(2100),
            "--token=x ".repeat(350),
        ] {
            let line = clean(&raw);
            assert!(line.len() <= 4096, "{} bytes", line.len());
            assert!(line.ends_with('…'));
        }
    }

    #[test]
    fn current_command_available() {
        let line =
            query(unsafe { windows_sys::Win32::System::Threading::GetCurrentProcess() }).unwrap();
        assert!(line.to_lowercase().contains("rustinspector"));
    }
    #[test]
    fn cmd_parameters_are_visible() {
        use crate::windows::{Census, command};
        use std::{
            os::windows::process::CommandExt,
            process::{Command, Stdio},
        };
        let mut child = Command::new(
            std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
                .join(r"System32\cmd.exe"),
        )
        .creation_flags(0x08000000)
        .args(["/d", "/q", "/k", "rem inspector-test-args"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
        let line = Census::default()
            .snapshot()
            .ok()
            .and_then(|rows| rows.into_iter().find(|p| p.key.0 == child.id()))
            .and_then(|p| command(p.key));
        let _ = child.kill();
        let _ = child.wait();
        assert!(line.unwrap().contains("rem inspector-test-args"));
    }
    #[test]
    fn history_retains_sanitized_args_and_parent() {
        use crate::{Key, Process, history};
        let db = rusqlite::Connection::open_in_memory().unwrap();
        history::init(&db).unwrap();
        let parent = Process {
            key: Key(90, 10),
            name: "shell.exe".into(),
            ..Default::default()
        };
        history::track(&db, &parent, 40).unwrap();
        let cmd = Process {
            key: Key(94, 20),
            parent: 90,
            name: "cmd.exe".into(),
            command: clean(
                r#"cmd /c echo Пример --password "two words" --token=test https://name:pass@example.org"#,
            ),
            ..Default::default()
        };
        history::track(&db, &cmd, 21).unwrap();
        history::finish(&db, cmd.key, 25).unwrap();
        let p = history::runs(&db, "пример", 0, None)
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(
            &*p.command,
            "cmd /c echo Пример --password *** --token=*** https://***@example.org"
        );
        assert_eq!(
            history::detail(&db, &p, 0, None)
                .unwrap()
                .parent
                .unwrap()
                .name,
            parent.name
        );
    }
}
