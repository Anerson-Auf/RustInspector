use crate::{
    events::{self, Event},
    history::{self, Detail},
    *,
};
use rusqlite::Connection;
use std::{
    collections::{HashMap, VecDeque},
    sync::mpsc,
    time::{Duration, Instant},
};
use sysinfo::{DiskRefreshKind, Disks, Networks, System};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Live,
    Past,
    Net,
    Files,
    Load,
    Startup,
    Growth,
}

#[derive(Default, Clone)]
pub struct View {
    pub language: bool,
    pub filter: activity::Filter,
    pub tab: Tab,
    pub query: String,
    pub page: usize,
    pub run: Option<i64>,
    pub offset: usize,
    pub selected: Option<Process>,
    pub revision: u64,
}

#[derive(Default)]
pub struct Frame {
    pub files_enabled: bool,
    pub file_loss: u64,
    pub at: Option<Instant>,
    pub revision: u64,
    pub rows: Vec<Process>,
    pub detail: Detail,
    pub more: bool,
    pub stats: [f32; 4],
    pub status: String,
    pub count: usize,
    pub error: String,
    pub selected: Option<Process>,
}

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const INTERVAL: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Trend(VecDeque<(i64, i64)>);
impl Trend {
    fn push(&mut self, at: i64, value: i64) -> Option<i64> {
        if self
            .0
            .back()
            .is_some_and(|(t, _)| at <= *t || at - t > 900_000_000)
        {
            self.0.clear()
        }
        self.0.push_back((at, value));
        if self.0.len() > 21 {
            self.0.pop_front();
        }
        let (start, base) = *self.0.front()?;
        let delta = value - base;
        let growing = self
            .0
            .iter()
            .zip(self.0.iter().skip(1))
            .filter(|(a, b)| b.1 > a.1)
            .count();
        (at - start >= 6_000_000_000 && delta >= 32 * 1024 * 1024 && growing >= 16).then_some(delta)
    }
}

struct Engine {
    census: windows::Census,
    system: System,
    net: Networks,
    disks: Disks,
    feed: events::Feed,
    files: files::Capture,
    next_trim: Option<Instant>,
    db: Connection,
    live: HashMap<Key, Process>,
    trends: HashMap<Key, Trend>,
    last: Instant,
    sample: Option<Instant>,
    cleanup: Option<Instant>,
    stats: [f32; 4],
    status: String,
    auto: Vec<Process>,
}

impl Engine {
    fn new(db: Connection) -> Result<Self> {
        history::init(&db)?;
        Ok(Self {
            census: Default::default(),
            system: System::new(),
            net: Networks::new_with_refreshed_list(),
            disks: Disks::new_with_refreshed_list(),
            feed: events::subscribe(),
            files: files::Capture::start(),
            next_trim: None,
            db,
            live: HashMap::new(),
            trends: HashMap::new(),
            last: Instant::now(),
            sample: None,
            cleanup: None,
            stats: [0.; 4],
            status: String::new(),
            auto: Vec::new(),
        })
    }

    fn tick(&mut self) -> Result<()> {
        let mut rows = self.census.snapshot()?;
        let at = now();
        let elapsed = self.last.elapsed().as_secs_f64().max(0.01);
        self.last = Instant::now();
        self.system.refresh_memory();
        self.system.refresh_cpu_usage();
        self.net.refresh(true);
        self.disks
            .refresh_specifics(false, DiskRefreshKind::nothing().with_io_usage());
        let disk = self
            .disks
            .iter()
            .map(|d| {
                let v = d.usage();
                v.read_bytes + v.written_bytes
            })
            .sum::<u64>();
        let net = self
            .net
            .values()
            .map(|n| n.received() + n.transmitted())
            .sum::<u64>();
        let cores = self.system.cpus().len().max(1) as f64;
        let rate = |n: i64| (n.max(0) as f64 / elapsed) as i64;
        let sample = self
            .sample
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(30));
        let clean = self
            .cleanup
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(300));
        if self.sample.is_some() {
            self.stats = [
                self.system.global_cpu_usage(),
                self.system.used_memory() as f32 * 100. / self.system.total_memory().max(1) as f32,
                rate(disk as i64) as f32,
                rate(net as i64) as f32,
            ];
        }
        let tcp = windows::connections();
        let mut peers = HashMap::<u32, usize>::new();
        let mut traffic = HashMap::<(u32, String, i64), (i64, i64, i64)>::new();
        for &(pid, address) in tcp.as_deref().unwrap_or_default() {
            *peers.entry(pid).or_default() += 1;
            traffic.insert(
                (pid, format!("TCP {address}"), at / 600_000_000),
                (at, 0, 0),
            );
        }
        let db = self.db.transaction()?;
        let mut live = HashMap::with_capacity(rows.len());
        let mut by_pid = HashMap::new();
        for p in &mut rows {
            if let Some(old) = self.live.get(&p.key) {
                p.id = old.id;
                p.path.clone_from(&old.path);
                p.flag.clone_from(&old.flag);
                p.cpu = ((p.ticks - old.ticks) as f64 / (elapsed * 100_000. * cores))
                    .clamp(0., 100.) as f32;
                p.input = rate(p.read - old.read);
                p.output = rate(p.write - old.write);
            } else {
                p.path = windows::path(p.key).unwrap_or_default();
                p.id = history::track(&db, p, at)?;
                if self.sample.is_none() {
                    let mut trend = Trend::default();
                    for (t, bytes) in history::recent(&db, p.id, at)? {
                        trend.push(t, bytes);
                    }
                    self.trends.insert(p.key, trend);
                }
            }
            p.active = true;
            p.peers = peers.get(&p.key.0).copied().unwrap_or_default();
            if sample || !self.live.contains_key(&p.key) {
                history::point(&db, p, at)?;
                if sample {
                    p.flag = self
                        .trends
                        .entry(p.key)
                        .or_default()
                        .push(at, p.private)
                        .map(|delta| {
                            crate::locale::localized!(
                                "+{} MiB in 10 min",
                                "+{} МиБ за 10 мин",
                                delta / 1048576
                            )
                        })
                        .unwrap_or_default();
                }
            }
            by_pid.insert(p.key.0, p.key);
            live.insert(p.key, std::mem::take(p));
        }
        for (k, p) in &self.live {
            if !live.contains_key(k) {
                history::point(&db, p, at)?;
                history::finish(&db, *k, at)?;
            }
        }
        for (time, event) in self.feed.queue.try_iter().take(4096) {
            match event {
                Event::Start(p) => {
                    history::track(&db, &p, time)?;
                }
                Event::End(k) => history::finish(&db, k, time)?,
                Event::Request(pid, target, rx, tx) => {
                    if let Some(k) = by_pid.get(&pid)
                        && time >= k.1
                        && let Some(p) = live.get_mut(k)
                    {
                        p.rx += rx;
                        p.tx += tx;
                    }
                    if !target.starts_with("TCP ")
                        && !target.starts_with("UDP ")
                        && let Some(id) = history::resolve(&db, pid, time)?
                    {
                        activity::net(&db, id, time, &target, rx, tx)?;
                    }
                    let e = traffic
                        .entry((pid, target, time / 600_000_000))
                        .or_default();
                    e.0 = e.0.max(time);
                    e.1 += rx;
                    e.2 += tx;
                }
            }
        }
        for p in live.values_mut() {
            p.rx = rate(p.rx);
            p.tx = rate(p.tx);
        }
        for ((pid, target, _), (time, rx, tx)) in traffic {
            history::record(&db, pid, time, &target, rx, tx)?;
        }
        for op in self.files.queue.try_iter().take(2048) {
            if !activity::file(&db, op)? {
                self.files
                    .dropped
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
        let trim = self
            .next_trim
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(30));
        if trim {
            activity::trim(&db, at)?;
        }
        if clean {
            history::cleanup(&db, at)?;
        }
        db.commit()?;
        if trim {
            self.next_trim = Some(self.last)
        }
        if clean {
            self.cleanup = Some(self.last)
        }
        if sample {
            self.sample = Some(self.last)
        }
        self.trends.retain(|k, _| live.contains_key(k));
        self.live = live;
        self.status = if self.feed.trace.is_some() {
            let lost = self.feed.lost.load(std::sync::atomic::Ordering::Relaxed);
            if lost > 0 {
                crate::locale::localized!("ETW · {lost} dropped", "ETW · пропущено {lost}")
            } else {
                "ETW · TCP".into()
            }
        } else {
            crate::locale::t("TCP snapshots · run as administrator for ETW").into()
        };
        if tcp.is_err() {
            self.status
                .push_str(crate::locale::t(" · TCP table unavailable"))
        }
        Ok(())
    }

    fn frame(&mut self, v: &View) -> Result<Frame> {
        let q = &v.query;
        let selected = v.selected.as_ref().map(|p| {
            self.live.get(&p.key).cloned().unwrap_or_else(|| Process {
                active: false,
                ..p.clone()
            })
        });
        let mut rows = match v.tab {
            Tab::Past => history::runs(&self.db, q, v.page)?,
            Tab::Net | Tab::Files => activity::query(&self.db, v, now())?,
            Tab::Startup => self.auto.clone(),
            _ => self
                .live
                .values()
                .filter(|p| v.tab != Tab::Growth || !p.flag.is_empty())
                .cloned()
                .collect(),
        };
        for p in &mut rows {
            p.active = self.live.contains_key(&p.key);
        }
        let more = matches!(v.tab, Tab::Past | Tab::Net | Tab::Files) && rows.len() > 500;
        if more {
            rows.truncate(500)
        }
        let detail = match &selected {
            Some(p) if p.id != 0 => history::detail(&self.db, p, v.offset)?,
            _ => Detail::default(),
        };
        Ok(Frame {
            files_enabled: self.files.enabled(),
            file_loss: self
                .files
                .dropped
                .load(std::sync::atomic::Ordering::Relaxed),
            at: Some(self.last),
            rows,
            stats: self.stats,
            status: self.status.clone(),
            count: self.live.len(),
            detail,
            selected,
            more,
            revision: v.revision,
            ..Default::default()
        })
    }
}

pub fn run(
    db_path: std::path::PathBuf,
    rx: mpsc::Receiver<View>,
    tx: async_channel::Sender<Frame>,
) {
    let mut engine = match Connection::open(db_path)
        .map_err(Into::into)
        .and_then(Engine::new)
    {
        Ok(e) => e,
        Err(err) => {
            let _ = tx.send_blocking(Frame {
                error: crate::locale::localized!(
                    "Cannot open history · {err}",
                    "Не удалось открыть журнал · {err}"
                ),
                ..Default::default()
            });
            return;
        }
    };
    let mut view = View::default();
    let mut due = Instant::now();
    loop {
        let mut error = String::new();
        if Instant::now() >= due {
            due = Instant::now() + INTERVAL;
            if let Err(e) = engine.tick() {
                error = crate::locale::localized!("Collection error · {e}", "Ошибка сбора · {e}")
            }
        }
        let mut frame = engine.frame(&view).unwrap_or_else(|e| Frame {
            revision: view.revision,
            error: e.to_string(),
            ..Default::default()
        });
        if !error.is_empty() {
            frame.error = error
        }
        if tx.send_blocking(frame).is_err() {
            break;
        }
        match rx.recv_timeout(due.saturating_duration_since(Instant::now())) {
            Ok(next) => {
                let next = rx.try_iter().last().unwrap_or(next);
                if next.tab == Tab::Startup
                    && (view.tab != Tab::Startup || view.language != next.language)
                {
                    engine.auto = startup::scan()
                }
                view = next;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trend_requires_sustained_growth() {
        for (pattern, expected) in [(0, false), (1, true), (2, false)] {
            let mut t = Trend::default();
            let mut alert = None;
            for i in 0..=20 {
                alert = t.push(
                    i * 300_000_000,
                    match pattern {
                        0 => 50,
                        1 => i * 2,
                        _ => {
                            if i == 20 {
                                90
                            } else {
                                1
                            }
                        }
                    } * 1048576,
                );
            }
            assert_eq!(alert.is_some(), expected)
        }
    }
    #[test]
    fn short_lived_process() {
        use std::{os::windows::process::CommandExt, process::Command};
        let feed = events::subscribe();
        if feed.trace.is_none() {
            println!("ETW unavailable, snapshots only");
            return;
        }
        // Give the real-time consumer one flush interval after restarting a session.
        std::thread::sleep(Duration::from_millis(1100));
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--list"])
            .creation_flags(0x08000000)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        let mut born = None;
        let mut ended = None;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(8) {
            if let Ok((_, event)) = feed.queue.recv_timeout(Duration::from_millis(100)) {
                match event {
                    Event::Start(p) if p.key.0 == pid => born = Some(p.key),
                    Event::End(k) if k.0 == pid => ended = Some(k),
                    _ => {}
                }
                if born.is_some() && ended.is_some() {
                    break;
                }
            }
        }
        if child.try_wait().unwrap().is_none() {
            let _ = child.kill();
        }
        let _ = child.wait();
        assert!(
            born.is_some() && born == ended,
            "ETW lifecycle mismatch for {pid}, start={born:?}, exit={ended:?}"
        );
        println!("ETW lifecycle verified");
    }

    #[test]
    fn local_sampling() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let _client = std::net::TcpStream::connect(addr).unwrap();
        let _peer = listener.accept().unwrap();
        let mut engine = Engine::new(Connection::open_in_memory().unwrap()).unwrap();
        engine.tick().unwrap();
        let p = engine
            .live
            .values()
            .find(|p| p.key.0 == std::process::id())
            .unwrap()
            .clone();
        assert!(!p.path.is_empty() && p.rss > 0 && p.private > 0);
        assert!(windows::terminate(p.key).is_err());
        assert!(p.peers >= 2);
        let detail = history::detail(&engine.db, &p, 0).unwrap();
        assert!(detail.network.iter().any(|s| s.contains(&addr.to_string())));
        println!("ETW available: {}", engine.feed.trace.is_some());
        assert!(!startup::scan().is_empty());
        engine.tick().unwrap();
        assert_eq!(engine.live[&p.key].id, p.id);
        assert!(
            !history::detail(&engine.db, &p, 0)
                .unwrap()
                .samples
                .is_empty()
        );
    }
}
