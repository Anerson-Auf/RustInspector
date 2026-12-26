use semver::Version;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const REPO: &str = "Anerson-Auf/RustInspector";

fn api(endpoint: &str, accept: &str) -> Result<File, String> {
    let mut output = tempfile::tempfile().map_err(|e| e.to_string())?;
    let gh = std::path::PathBuf::from(std::env::var_os("ProgramFiles").ok_or("Нет Program Files")?)
        .join("GitHub CLI")
        .join("gh.exe");
    let mut child = Command::new(gh)
        .args([
            "api",
            "--hostname",
            "github.com",
            &format!("repos/{REPO}/{endpoint}"),
            "-H",
            &format!("Accept: {accept}"),
        ])
        .env("GH_PROMPT_DISABLED", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(output.try_clone().map_err(|e| e.to_string())?)
        .creation_flags(0x08000000)
        .spawn()
        .map_err(|_| "Для обновления установите GitHub CLI")?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => break,
            Ok(Some(_)) => return Err("Проверьте доступ к Releases и gh auth login".into()),
            Ok(None) if started.elapsed() < Duration::from_secs(90) => {
                std::thread::sleep(Duration::from_millis(150))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Истекло время проверки".into());
            }
        }
    }
    io::Seek::rewind(&mut output).map_err(|e| e.to_string())?;
    Ok(output)
}

fn verify(mut file: File, expected: &str) -> io::Result<()> {
    let mut hash = Sha256::new();
    io::copy(&mut file, &mut hash)?;
    if format!("sha256:{:x}", hash.finalize()) != expected {
        return Err(io::Error::other("SHA-256 не совпадает"));
    }
    Ok(())
}

pub fn check() -> Result<String, String> {
    let data: serde_json::Value =
        serde_json::from_reader(api("releases/latest", "application/vnd.github+json")?)
            .map_err(|e| e.to_string())?;
    let tag = data["tag_name"]
        .as_str()
        .and_then(|s| s.strip_prefix('v'))
        .ok_or("Некорректный тег")?;
    let version = Version::parse(tag).map_err(|e| e.to_string())?;
    if version <= Version::parse(env!("CARGO_PKG_VERSION")).unwrap() || !version.pre.is_empty() {
        return Ok("Установлена последняя версия".into());
    }
    let asset = data["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|f| f["name"] == "RustInspector.exe"))
        .ok_or("В релизе нет RustInspector.exe")?;
    let id = asset["id"].as_u64().ok_or("Нет ID файла")?;
    let digest = asset["digest"].as_str().ok_or("В релизе нет SHA-256")?;
    let mut file = api(&format!("releases/assets/{id}"), "application/octet-stream")?;
    let stage = tempfile::Builder::new()
        .suffix(".exe")
        .tempfile()
        .map_err(|e| e.to_string())?;
    let path = stage.into_temp_path();
    io::copy(
        &mut file,
        &mut File::create(&path).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    verify(File::open(&path).map_err(|e| e.to_string())?, digest).map_err(|e| e.to_string())?;
    self_replace::self_replace(&path).map_err(|e| e.to_string())?;
    Ok(format!("Обновлено до {tag} · перезапустите приложение"))
}

#[test]
fn rejects_corrupt_release() {
    let empty = tempfile::tempfile().unwrap();
    assert!(verify(empty.try_clone().unwrap(), "sha256:00").is_err());
    verify(
        empty,
        "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    )
    .unwrap();
}
