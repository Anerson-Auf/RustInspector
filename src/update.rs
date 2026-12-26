pub mod windows;

use crate::locale::t;
use ring::signature;
use semver::Version;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read, Seek},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const KEY: &[u8] = include_bytes!("../packaging/windows/update-key.der");
const API: &str = "repos/Anerson-Auf/RustInspector/releases";
const LIMIT: usize = 256 * 1024 * 1024;
type ApplyUpdate = Box<dyn FnOnce() -> Result<(), String> + Send>;

#[derive(Default)]
pub enum State {
    #[default]
    Idle,
    Checking,
    Offer(Release),
    Download(u64, u64),
    Verifying,
    Ready(Version, ApplyUpdate),
}

#[derive(Clone)]
pub struct Release {
    pub version: Version,
    binary: u64,
    signature: u64,
    pub size: u64,
}

#[cfg(feature = "preview")]
pub fn preview_state(kind: &str) -> State {
    let version = Version::new(1, 2, 3);
    match kind {
        "download" => State::Download(12 << 20, 25 << 20),
        "ready" => State::Ready(version, Box::new(|| Ok(()))),
        _ => State::Offer(Release {
            version,
            binary: 0,
            signature: 0,
            size: 25 << 20,
        }),
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn later() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA"))
        .join("RustInspector/later")
}
pub fn postpone(version: &Version) -> io::Result<()> {
    fs::write(later(), format!("{version} {}", now() + 86400))
}
fn deferred(version: &Version, saved: &str, at: u64) -> bool {
    saved.split_once(' ').is_some_and(|(v, deadline)| {
        v == version.to_string() && deadline.parse::<u64>().unwrap_or_default() > at
    })
}

fn newer(tag: &str) -> Result<Option<Version>, String> {
    let v = tag
        .strip_prefix('v')
        .and_then(|s| Version::parse(s).ok())
        .ok_or(t("Invalid release tag"))?;
    Ok(
        (v.pre.is_empty() && v.build.is_empty() && v > Version::parse(CURRENT).unwrap())
            .then_some(v),
    )
}

fn release(data: &Value) -> Result<Option<Release>, String> {
    let Some(version) = newer(data["tag_name"].as_str().unwrap_or_default())? else {
        return Ok(None);
    };
    let name = format!("RustInspector-{version}-windows-x64-update.bin");
    let asset = |filename: &str| {
        data["assets"]
            .as_array()
            .and_then(|a| {
                a.iter()
                    .find(|f| f["name"] == filename && f["state"] == "uploaded")
            })
            .ok_or(t("Signed update unavailable"))
    };
    let bin = asset(&name)?;
    let sig = asset(&format!("{name}.sig"))?;
    let size = bin["size"]
        .as_u64()
        .filter(|n| (1..=LIMIT as u64).contains(n))
        .ok_or(t("Invalid update size"))?;
    Ok(Some(Release {
        version,
        size,
        binary: bin["id"].as_u64().ok_or(t("Missing asset ID"))?,
        signature: sig["id"].as_u64().ok_or(t("Missing asset ID"))?,
    }))
}

fn download(
    resource: &str,
    max: usize,
    mut progress: impl FnMut(u64) -> bool,
) -> Result<fs::File, String> {
    let mut output = tempfile::tempfile().map_err(|e| e.to_string())?;
    let gh =
        PathBuf::from(std::env::var_os("ProgramFiles").ok_or(t("Program Files is unavailable"))?)
            .join("GitHub CLI/gh.exe");
    let accept = if resource.starts_with("assets/") {
        "application/octet-stream"
    } else {
        "application/vnd.github+json"
    };
    let mut child = Command::new(gh)
        .args([
            "api",
            "--hostname",
            "github.com",
            &format!("{API}/{resource}"),
            "-H",
            &format!("Accept: {accept}"),
        ])
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(output.try_clone().map_err(|e| e.to_string())?)
        .creation_flags(0x08000000)
        .spawn()
        .map_err(|_| t("Install GitHub CLI for updates"))?;
    let start = Instant::now();
    loop {
        let len = output.metadata().map_or(0, |m| m.len());
        let timeout = if max > 2 * 1024 * 1024 { 300 } else { 30 };
        if len > max as u64 || start.elapsed() > Duration::from_secs(timeout) || !progress(len) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(t("Download interrupted").into());
        }
        match child.try_wait() {
            Ok(Some(s)) if s.success() => break,
            Ok(Some(_)) => return Err(t("Check release access and run gh auth login").into()),
            Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.to_string());
            }
        }
    }
    let len = output.metadata().map_err(|e| e.to_string())?.len();
    if len == 0 || len > max as u64 {
        return Err(t("Invalid update size").into());
    }
    output.rewind().map_err(|e| e.to_string())?;
    Ok(output)
}

pub fn check(manual: bool) -> Result<Option<Release>, String> {
    let data: Value =
        serde_json::from_reader(io::BufReader::new(download("latest", 2 << 20, |_| true)?))
            .map_err(|e| e.to_string())?;
    let found = release(&data)?;
    if !manual
        && let Some(r) = &found
        && let Ok(saved) = fs::read_to_string(later())
        && deferred(&r.version, &saved, now())
    {
        return Ok(None);
    }
    Ok(found)
}

fn install_key(dir: &Path) -> io::Result<Vec<u8>> {
    match fs::File::open(dir.join("update-key.der")) {
        Ok(f) => {
            let mut buf = Vec::new();
            f.take(4097).read_to_end(&mut buf)?;
            Ok(buf)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(KEY.to_vec()),
        Err(e) => Err(e),
    }
}

fn file_hash(mut data: impl Read) -> io::Result<String> {
    let mut digest = Sha256::new();
    io::copy(&mut data, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}

fn verify(version: &Version, key: &[u8], data: impl Read, sig: &[u8]) -> Result<String, String> {
    if key != KEY {
        return Err(t("Update key mismatch").into());
    }
    let digest = file_hash(data).map_err(|e| e.to_string())?;
    let payload = format!("RustInspector/windows-x64/app/{version}/{digest}");
    signature::UnparsedPublicKey::new(&signature::RSA_PKCS1_2048_8192_SHA256, KEY)
        .verify(payload.as_bytes(), sig)
        .map(|_| digest)
        .map_err(|_| t("Invalid update signature").to_owned())
}

pub fn prepare(r: Release, send: async_channel::Sender<State>) -> Result<State, String> {
    let app = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = app.parent().ok_or(t("Run the installed app"))?;
    let key = install_key(dir).map_err(|e| e.to_string())?;
    let mut sig = Vec::new();
    download(&format!("assets/{}", r.signature), 1024, |_| {
        !send.is_closed()
    })?
    .read_to_end(&mut sig)
    .map_err(|e| e.to_string())?;
    let mut data = download(&format!("assets/{}", r.binary), r.size as usize, |n| {
        let _ = send.try_send(State::Download(n, r.size));
        !send.is_closed()
    })?;
    if data.metadata().map_err(|e| e.to_string())?.len() != r.size {
        return Err(t("Invalid update size").into());
    }
    let _ = send.try_send(State::Verifying);
    verify(&r.version, &key, &data, &sig)?;
    data.rewind().map_err(|e| e.to_string())?;
    let apply =
        windows::stage(dir.to_owned(), r.version.clone(), data, &sig).map_err(|e| e.to_string())?;
    Ok(State::Ready(r.version, apply))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verifies_version_and_payload() {
        let sig = include_bytes!("update/fixture.sig");
        let fixture = b"RustInspector verification fixture".as_slice();
        let v = Version::new(0, 0, 0);
        verify(&v, KEY, fixture, sig).unwrap();
        assert!(verify(&v, KEY, b"changed".as_slice(), sig).is_err());
        assert!(verify(&v, b"other", fixture, sig).is_err());
        assert!(verify(&Version::new(0, 0, 1), KEY, fixture, sig).is_err());
        assert!(verify(&v, KEY, fixture, &[]).is_err());
    }
    #[test]
    fn only_complete_newer_stable_updates() {
        assert_eq!(newer(&format!("v{CURRENT}")).unwrap(), None);
        assert!(newer("v999.0.0-beta.1").unwrap().is_none());
        assert!(newer("v999.0.0+build").unwrap().is_none());
        assert!(newer("v999.0.0/other").is_err());
        let name = "RustInspector-999.0.0-windows-x64-update.bin";
        let mut data = serde_json::json!({"tag_name":"v999.0.0","assets":[{"id":1,"name":name,"size":128,"state":"uploaded"}]});
        assert!(release(&data).is_err());
        data["assets"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"id":2,"name":format!("{name}.sig"),"state":"uploaded"}));
        let r = release(&data).unwrap().unwrap();
        assert_eq!(r.signature, 2);
        assert!(deferred(&r.version, "999.0.0 345", 123));
        assert!(!deferred(&r.version, "999.0.0 345", 345));
        assert!(!deferred(&r.version, "998.0.0 345", 123));
    }
}
