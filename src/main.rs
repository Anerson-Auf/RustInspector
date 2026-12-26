#![windows_subsystem = "windows"]
mod activity;
mod events;
mod files;
mod history;
mod launch;
mod locale;
mod monitor;
mod packets;
mod startup;
mod update;
mod windows;

const EPOCH: i64 = 116_444_736_000_000_000;
fn now() -> i64 {
    chrono::Utc::now().timestamp_micros() * 10 + EPOCH
}
fn stamp(t: i64, date: bool) -> String {
    if t < EPOCH {
        return "—".into();
    }
    chrono::DateTime::from_timestamp((t - EPOCH) / 10_000_000, 0)
        .map(|d| {
            d.with_timezone(&chrono::Local)
                .format(if date { "%d.%m %H:%M:%S" } else { "%H:%M:%S" })
                .to_string()
        })
        .unwrap_or_default()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
struct Key(u32, i64);
#[derive(Default, Clone)]
struct Process {
    entry: activity::Entry,
    packet: Option<std::sync::Arc<packets::Packet>>,
    active: bool,
    key: Key,
    id: i64,
    name: String,
    path: String,
    command: std::sync::Arc<str>,
    parent: u32,
    ticks: i64,
    read: i64,
    write: i64,
    threads: u32,
    handles: u32,
    cpu: f32,
    rss: i64,
    private: i64,
    input: i64,
    output: i64,
    rx: i64,
    tx: i64,
    peers: usize,
    target: String,
    seen: i64,
    ended: Option<i64>,
    source: String,
    flag: String,
}

mod ui;
fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--apply-update")
    {
        if update::windows::run_update_helper().is_err() {
            std::process::exit(1)
        }
        return;
    }
    let root = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA"))
        .join("RustInspector");
    let _ = std::fs::create_dir_all(&root);
    locale::load();
    ui::launch(root.join("history.sqlite"));
}
