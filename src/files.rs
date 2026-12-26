use ferrisetw::{
    parser::{Parser, Pointer},
    provider::Provider,
    trace::UserTrace,
};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver},
    },
};
use windows_sys::Win32::Storage::FileSystem::QueryDosDeviceW;

#[derive(Clone, Debug)]
pub struct Operation {
    pub pid: u32,
    pub at: i64,
    pub kind: &'static str,
    pub path: Arc<str>,
    pub size: u32,
    pub offset: Option<i64>,
    pub status: Option<u32>,
}

pub const OPS: [&str; 7] = ["All", "Open", "Create", "Read", "Write", "Rename", "Delete"];

fn drives() -> HashMap<String, String> {
    let mut result = HashMap::new();
    for letter in b'A'..=b'Z' {
        let drive = [letter as u16, 58, 0];
        let mut buf = [0u16; 1024];
        if unsafe { QueryDosDeviceW(drive.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) } > 0
            && let Some(n) = buf.iter().position(|v| *v == 0)
        {
            result.insert(
                String::from_utf16_lossy(&buf[..n]),
                format!("{}:", letter as char),
            );
        }
    }
    result
}

fn normalize(raw: &str, volumes: &HashMap<String, String>) -> Arc<str> {
    let trimmed = raw.trim_end_matches('\0');
    if let Some(tail) = trimmed.strip_prefix(r"\Device\")
        && let Some((part, rest)) = tail.split_once('\\')
        && let Some(drive) = volumes.get(&format!(r"\Device\{part}"))
    {
        return format!(r"{drive}\{rest}").into();
    }
    trimmed.strip_prefix(r"\??\").unwrap_or(trimmed).into()
}

#[derive(Default)]
struct Names {
    objects: HashMap<usize, Arc<str>>,
    keys: HashMap<usize, Arc<str>>,
}
impl Names {
    fn put(map: &mut HashMap<usize, Arc<str>>, id: usize, path: Arc<str>) {
        if id == 0 {
            return;
        }
        if map.len() >= 8192 {
            map.clear()
        }
        map.insert(id, path);
    }
    fn lookup(&self, obj: usize, key: usize) -> Option<Arc<str>> {
        self.objects
            .get(&obj)
            .or_else(|| self.keys.get(&key))
            .cloned()
    }
}

pub struct Capture {
    trace: Option<UserTrace>,
    pub queue: Receiver<Operation>,
    pub dropped: Arc<AtomicU64>,
}

impl Capture {
    pub fn enabled(&self) -> bool {
        self.trace.is_some()
    }
    pub fn start() -> Self {
        let (send, queue) = mpsc::sync_channel(2048);
        let dropped = Arc::new(AtomicU64::default());
        let lost = dropped.clone();
        let emit = move |op: Operation| {
            if send.try_send(op).is_err() {
                lost.fetch_add(1, Ordering::Relaxed);
            }
        };
        let lost = dropped.clone();
        let mut names = Names::default();
        let mut pending = HashMap::<usize, Operation>::new();
        let volumes = drives();
        let own = std::process::id();
        let provider = Provider::by_guid(0xedd08927_9cc4_4e65_b970_c2560fb5c289u128)
            .any(0x1ff0)
            .add_callback(move |r, locator| {
                let id = r.event_id();
                if !matches!(id,10..=12|14..=16|24|26|27|30) {
                    return;
                }
                let pid = r.process_id();
                if pid == own && !matches!(id, 10 | 11 | 14 | 24) {
                    return;
                }
                let Ok(schema) = locator.event_schema(r) else {
                    return;
                };
                let parser = Parser::create(r, &schema);
                let ptr = |field: &str| parser.try_parse::<Pointer>(field).ok().map_or(0, |p| *p);
                if id == 24 {
                    if let Some(mut op) = pending.remove(&ptr("Irp")) {
                        op.status = parser.try_parse("Status").ok();
                        emit(op)
                    }
                    return;
                }
                let obj = ptr("FileObject");
                if id == 14 {
                    names.objects.remove(&obj);
                    return;
                }
                let key = ptr("FileKey");
                if id == 11 {
                    names.keys.remove(&key);
                    return;
                }
                let path = if matches!(id, 15 | 16) {
                    let Some(path) = names.lookup(obj, key) else {
                        lost.fetch_add(1, Ordering::Relaxed);
                        return;
                    };
                    path
                } else {
                    let Ok(raw) = parser.try_parse::<String>(if matches!(id, 26 | 27) {
                        "FilePath"
                    } else {
                        "FileName"
                    }) else {
                        return;
                    };
                    if raw.is_empty() || raw.len() > 2048 {
                        return;
                    }
                    let path = normalize(&raw, &volumes);
                    if id == 10 {
                        Names::put(&mut names.keys, key, path);
                        return;
                    }
                    if matches!(id, 12 | 30) {
                        Names::put(&mut names.objects, obj, path.clone())
                    }
                    path
                };
                if pid == 0 || pid == u32::MAX {
                    return;
                }
                let kind = match id {
                    12 => OPS[1],
                    30 => OPS[2],
                    15 => OPS[3],
                    16 => OPS[4],
                    27 => OPS[5],
                    26 => OPS[6],
                    _ => return,
                };
                let irp = ptr("Irp");
                let op = Operation {
                    pid,
                    kind,
                    path,
                    at: r.raw_timestamp(),
                    size: parser.try_parse("IOSize").unwrap_or(0),
                    offset: parser
                        .try_parse::<u64>("ByteOffset")
                        .ok()
                        .and_then(|v| i64::try_from(v).ok()),
                    status: None,
                };
                if irp == 0 || matches!(id, 26 | 27 | 30) {
                    emit(op);
                } else {
                    if pending.len() >= 2048 {
                        for (_, old) in pending.drain() {
                            emit(old)
                        }
                    }
                    if let Some(old) = pending.insert(irp, op) {
                        emit(old)
                    }
                }
            })
            .build();
        let trace = UserTrace::new()
            .named(format!("RustInspector-Files-{own}"))
            .stop_if_exist(false)
            .enable(provider)
            .start_and_process()
            .ok();
        Self {
            trace,
            queue,
            dropped,
        }
    }
}

#[test]
fn device_paths_and_object_reuse() {
    let map = HashMap::from([(r"\Device\HarddiskVolume2".into(), "C:".into())]);
    let path = normalize(r"\Device\HarddiskVolume2\Папка\one.txt", &map);
    assert_eq!(&*path, r"C:\Папка\one.txt");
    let mut names = Names::default();
    Names::put(&mut names.objects, 1, path.clone());
    Names::put(&mut names.keys, 2, "old".into());
    assert_eq!(names.lookup(1, 2), Some(path));
    names.objects.remove(&1);
    assert_eq!(names.lookup(1, 0), None);
}

#[test]
fn trace_child_io() {
    use std::{
        os::windows::process::CommandExt,
        process::Command,
        time::{Duration, Instant},
    };
    if std::env::var_os("RI_IO_TEST_CHILD").is_some() {
        // Span multiple ETW flushes while the real-time consumer starts.
        for _ in 0..10 {
            std::thread::sleep(Duration::from_millis(250));
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("inspector-test.tmp");
            std::fs::write(&path, b"sample").unwrap();
            assert_eq!(std::fs::read(path).unwrap(), b"sample");
        }
        return;
    }
    let feed = Capture::start();
    if !feed.enabled() {
        println!("File ETW unavailable");
        return;
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "files::trace_child_io"])
        .env("RI_IO_TEST_CHILD", "1")
        .creation_flags(0x08000000)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    let mut kinds = Vec::new();
    while start.elapsed() < Duration::from_secs(8) {
        if let Ok(op) = feed.queue.recv_timeout(Duration::from_millis(100))
            && op.pid == child.id()
            && op.path.ends_with("inspector-test.tmp")
        {
            kinds.push(op.kind);
        }
        if kinds.contains(&OPS[3]) && kinds.contains(&OPS[4]) && child.try_wait().unwrap().is_some()
        {
            break;
        }
    }
    if child.try_wait().unwrap().is_none() {
        let _ = child.kill();
    }
    assert!(child.wait().unwrap().success());
    println!(
        "File ETW events: {kinds:?}, dropped: {}",
        feed.dropped.load(Ordering::Relaxed)
    );
    assert!(!kinds.is_empty(), "File ETW missed the child process");
}
