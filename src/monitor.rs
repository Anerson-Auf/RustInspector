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

#[derive(Clone, Copy)]
pub struct PageAnchor {
    pub at: i64,
    pub last_id: i64,
}

impl PageAnchor {
    fn read(db: &Connection, tab: Tab, at: i64) -> rusqlite::Result<Self> {
        let sql = match tab {
            Tab::Past => "SELECT coalesce(max(id),0) FROM runs",
            Tab::Files | Tab::Net => "SELECT coalesce(max(id),0) FROM activity",
            _ => unreachable!(),
        };
        let last_id = db.query_row(sql, [], |r| r.get(0))?;
        Ok(Self { at, last_id })
    }
}

#[derive(Default, Clone)]
pub struct View {
    pub background: bool,
    pub language: bool,
    pub filter: activity::Filter,
    pub tab: Tab,
    pub query: String,
    pub page: usize,
    pub run: Option<Key>,
    pub offset: usize,
    pub latest_sample: Option<i64>,
    pub selected: Option<Process>,
    pub revision: u64,
}

impl View {
    pub fn clear_run(&mut self) {
        self.run = None;
        self.filter.scope.clear();
        self.filter.before_send = None;
        self.filter.anchor = None;
        self.page = 0;
    }

    pub fn search(&mut self, text: &str) {
        self.filter.exact_target = false;
        self.query = text.trim().to_lowercase();
        self.filter.anchor = None;
        self.page = 0;
    }

    pub fn filter_target(&mut self, target: &str) {
        self.query = target.to_owned();
        self.filter.exact_target = true;
    }

    pub fn reset_activity(&mut self) {
        self.filter = activity::Filter {
            level: self.filter.level,
            ..Default::default()
        };
        self.clear_run();
        self.search("");
    }
}

#[derive(Default)]
pub struct Frame {
    pub reads: (i64, i64),
    pub anchor: Option<PageAnchor>,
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
        if self.0.len() < 21 {
            return None;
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

fn fill_launch_fields(snapshot: &mut Process, saved: &Process) {
    if snapshot.command.is_empty() {
        snapshot.command.clone_from(&saved.command);
    }
    if snapshot.path.is_empty() {
        snapshot.path.clone_from(&saved.path);
    }
}

fn track_snapshot(db: &Connection, p: &mut Process, at: i64) -> rusqlite::Result<()> {
    p.id = history::track(db, p, at)?;
    if (p.command.is_empty() || p.path.is_empty())
        && let Some(saved) = history::lookup(db, p.key)?
    {
        fill_launch_fields(p, &saved);
    }
    Ok(())
}

fn archive_events(
    db: &Connection,
    live: &mut HashMap<Key, Process>,
    tcp: &[(u32, std::net::SocketAddr)],
    at: i64,
    events: impl IntoIterator<Item = (i64, Event)>,
) -> rusqlite::Result<()> {
    // Providers can deliver requests before the corresponding start or exit in this batch.
    let mut exits = Vec::new();
    let mut requests = Vec::new();
    for (time, event) in events {
        match event {
            Event::Start(p) => {
                history::track(db, &p, time)?;
                if let Some(snapshot) = live.get_mut(&p.key) {
                    fill_launch_fields(snapshot, &p);
                }
            }
            Event::End(key) => exits.push((key, time)),
            Event::Request(pid, target, rx, tx) => requests.push((time, pid, target, rx, tx)),
        }
    }
    for (key, time) in exits {
        history::finish(db, key, time)?;
    }

    let mut by_run: HashMap<_, _> = live.values_mut().map(|p| (p.id, p)).collect();
    let mut traffic = HashMap::new();
    for &(pid, address) in tcp {
        if let Some(run) = history::resolve(db, pid, at)? {
            if let Some(p) = by_run.get_mut(&run) {
                p.peers += 1;
            }
            traffic.insert(
                (run, format!("TCP {address}"), at / 600_000_000),
                (at, 0, 0),
            );
        }
    }
    for (time, pid, target, rx, tx) in requests {
        let Some(run) = history::resolve(db, pid, time)? else {
            continue;
        };
        if let Some(p) = by_run.get_mut(&run) {
            p.rx += rx;
            p.tx += tx;
        }
        if target.starts_with("TCP ") || target.starts_with("UDP ") {
            let e = traffic
                .entry((run, target, time / 600_000_000))
                .or_default();
            e.0 = e.0.max(time);
            e.1 += rx;
            e.2 += tx;
        } else {
            history::record(db, run, time, &target, rx, tx)?;
        }
    }
    for ((run, target, _), (time, rx, tx)) in traffic {
        history::record(db, run, time, &target, rx, tx)?;
    }
    Ok(())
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
        let db = self.db.transaction()?;
        let mut live = HashMap::with_capacity(rows.len());
        for p in &mut rows {
            if let Some(old) = self.live.get(&p.key) {
                p.id = old.id;
                p.path.clone_from(&old.path);
                p.command.clone_from(&old.command);
                p.flag.clone_from(&old.flag);
                p.cpu = ((p.ticks - old.ticks) as f64 / (elapsed * 100_000. * cores))
                    .clamp(0., 100.) as f32;
                p.input = rate(p.read - old.read);
                p.output = rate(p.write - old.write);
            } else {
                p.path = windows::path(p.key).unwrap_or_default();
                if let Some(line) = windows::command(p.key) {
                    p.command = launch::clean(&line);
                }
                track_snapshot(&db, p, at)?;
                if self.sample.is_none() {
                    let mut trend = Trend::default();
                    for (t, bytes) in history::recent(&db, p.id, at)? {
                        trend.push(t, bytes);
                    }
                    self.trends.insert(p.key, trend);
                }
            }
            p.active = true;
            p.seen = at;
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
            live.insert(p.key, std::mem::take(p));
        }
        for (k, p) in &self.live {
            if !live.contains_key(k) {
                history::point(&db, p, p.seen)?;
                history::finish(&db, *k, at)?;
            }
        }
        archive_events(
            &db,
            &mut live,
            tcp.as_deref().unwrap_or_default(),
            at,
            self.feed.queue.try_iter().take(4096),
        )?;
        for p in live.values_mut() {
            p.rx = rate(p.rx);
            p.tx = rate(p.tx);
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
        let at = now();
        let selected = match &v.selected {
            Some(p) if p.id != 0 => match self.live.get(&p.key) {
                Some(live) => Some(live.clone()),
                None => history::lookup(&self.db, p.key)?,
            },
            other => other.clone(),
        };
        let mut rows = match v.tab {
            Tab::Past => {
                if let Some(key) = v.run {
                    history::lookup(&self.db, key)?.into_iter().collect()
                } else {
                    history::runs(&self.db, &v.query, v.page, v.filter.anchor)?
                }
            }
            Tab::Net if v.filter.level == 3 => Vec::new(),
            Tab::Net | Tab::Files => activity::query(&self.db, v, at)?,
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
        let mut anchor = v.filter.anchor;
        if more {
            rows.truncate(500);
            if anchor.is_none() {
                anchor = Some(PageAnchor::read(&self.db, v.tab, at)?);
            }
        }
        let mut detail = match &selected {
            Some(p) if p.id != 0 && !matches!(v.tab, Tab::Net | Tab::Files) => {
                history::detail(&self.db, p, v.offset, v.latest_sample)?
            }
            _ => Detail::default(),
        };
        if detail.parent.is_none()
            && let Some(p) = &selected
            && p.parent != 0
            && p.key == detail.key
            && let Some(parent) = self
                .live
                .values()
                .find(|r| r.key.0 == p.parent && r.key.1 < p.key.1)
            && history::resolve(&self.db, p.parent, p.key.1)? == Some(parent.id)
        {
            detail.parent = Some(parent.clone());
        }
        let reads = if v.tab == Tab::Net
            && v.filter.level >= 2
            && let Some(p) = &v.selected
            && p.tx > 0
            && p.id > 0
        {
            self.db.prepare_cached("SELECT count(DISTINCT target),coalesce(sum(rx),0) FROM activity WHERE run=?1 AND file=1 AND at BETWEEN ?2-600000000 AND ?2 AND kind='Read' AND (status IS NULL OR status=0)")?.query_row((p.id,p.seen),|r|Ok((r.get(0)?,r.get(1)?)))?
        } else {
            (0, 0)
        };
        Ok(Frame {
            reads,
            anchor,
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
        if !view.background {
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
    fn archive_restores_launch_fields_only_for_the_matching_run() -> Result<()> {
        let db = Connection::open_in_memory()?;
        history::init(&db)?;
        let original = Process {
            key: Key(42, 10),
            path: "example.exe".into(),
            command: "example.exe --demo".into(),
            ..Default::default()
        };
        history::track(&db, &original, 11)?;
        let mut current = Process {
            key: original.key,
            ..Default::default()
        };
        track_snapshot(&db, &mut current, 12)?;
        assert_eq!(current.command, original.command);
        assert_eq!(current.path, original.path);
        assert_eq!(current.id, history::runs(&db, "--demo", 0, None)?[0].id);
        current.path = "current.exe".into();
        current.command = Default::default();
        track_snapshot(&db, &mut current, 13)?;
        assert_eq!(current.path, "current.exe");
        assert_eq!(current.command, original.command);
        let mut next = Process {
            key: Key(42, 20),
            ..Default::default()
        };
        track_snapshot(&db, &mut next, 20)?;
        assert!(next.command.is_empty() && next.path.is_empty());
        let mut live = HashMap::from([(next.key, next.clone())]);
        let late = Process {
            key: next.key,
            path: "late.exe".into(),
            command: "late.exe --sample".into(),
            ..Default::default()
        };
        archive_events(
            &db,
            &mut live,
            &[],
            21,
            [(20, Event::Start(Box::new(late.clone())))],
        )?;
        assert_eq!(live[&next.key].command, late.command);
        assert_eq!(live[&next.key].path, late.path);
        Ok(())
    }

    #[test]
    fn archive_pages_stay_stable_when_late_events_arrive() -> Result<()> {
        let db = Connection::open_in_memory()?;
        history::init(&db)?;
        db.execute_batch(
            "WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<501)
             INSERT INTO runs(pid,born,name,parent,path,seen)
               SELECT i,i,'test',0,'',i FROM seq;
             INSERT INTO activity(run,file,at,kind,target,rx,tx,extra,folded)
               SELECT id,0,600,'DNS','example.org',0,0,'A','example.org' FROM runs;",
        )?;
        let past = Some(PageAnchor::read(&db, Tab::Past, 600)?);
        let mut v = View {
            tab: Tab::Net,
            ..Default::default()
        };
        v.filter.level = 2;
        v.filter.anchor = Some(PageAnchor::read(&db, v.tab, 600)?);
        assert_eq!(history::runs(&db, "", 0, past)?[499].id, 2);
        assert_eq!(activity::query(&db, &v, 600)?[499].entry.row, 2);
        let p = Process {
            key: Key(502, 550),
            ..Default::default()
        };
        let run = history::track(&db, &p, 601)?;
        activity::net(&db, run, 600, "DNS A late.example", 0, 0)?;
        v.page = 1;
        let past_rows = history::runs(&db, "", 1, past)?;
        let rows = activity::query(&db, &v, 602)?;
        assert_eq!((past_rows.len(), past_rows[0].id), (1, 1));
        assert_eq!((rows.len(), rows[0].entry.row), (1, 1));
        v.search("");
        assert_eq!(activity::query(&db, &v, 602)?[0].id, run);
        Ok(())
    }

    #[test]
    fn archive_network_filters_and_minute_boundaries() -> Result<()> {
        let db = Connection::open_in_memory()?;
        history::init(&db)?;
        let mut p = Process {
            key: Key(42, 1),
            name: "Клиент.exe".into(),
            ..Default::default()
        };
        p.id = history::track(&db, &p, 1)?;
        let m = 600_000_000;
        let addr = "192.0.2.1:53";
        let udp = |rx, tx| Event::Request(42, format!("UDP {addr}"), rx, tx);
        archive_events(
            &db,
            &mut HashMap::new(),
            &[],
            m + 3,
            [
                (m - 1, udp(10, 0)),
                (m, udp(0, 8)),
                (m + 1, udp(20, 2)),
                (m + 1, Event::Request(42, format!("TCP {addr}"), 4, 5)),
                (
                    m + 2,
                    Event::Request(42, "DNS AAAA example.org".into(), 0, 0),
                ),
                (
                    m + 3,
                    Event::Request(42, "GET https://example.org/a".into(), 0, 0),
                ),
            ],
        )?;
        let mut v = View {
            tab: Tab::Net,
            run: Some(p.key),
            ..Default::default()
        };
        v.search("КЛИЕНТ");
        let rows = activity::query(&db, &v, m + 3)?;
        assert_eq!(rows.len(), 3);
        assert_eq!((rows[2].entry.count, rows[2].rx, rows[2].tx), (3, 34, 15));
        v.filter.level = 1;
        assert_eq!(activity::query(&db, &v, m + 3)?.len(), 5);
        v.filter.level = 2;
        for (kind, count) in [(1, 1), (2, 1), (3, 1), (4, 2)] {
            v.filter.kind = kind;
            let rows = activity::query(&db, &v, m + 3)?;
            assert_eq!(rows.len(), count);
            assert!(
                rows.iter()
                    .all(|r| r.entry.kind == activity::PROTOCOLS[kind])
            );
        }
        v.filter.kind = 0;
        v.search("example.org");
        assert_eq!(activity::query(&db, &v, m + 3)?.len(), 2);
        v.filter_target("example.org");
        for (period, (_, seconds)) in activity::PERIODS.iter().enumerate() {
            v.filter.period = period;
            let end = m + 2 + seconds * 10_000_000;
            let rows = activity::query(&db, &v, end)?;
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].entry.extra, "AAAA");
            if *seconds > 0 {
                assert!(activity::query(&db, &v, end + 1)?.is_empty());
            }
        }
        Ok(())
    }

    #[test]
    fn archive_reused_pid_separates_traffic_before_aggregation() -> Result<()> {
        let db = Connection::open_in_memory()?;
        history::init(&db)?;
        let mut current = Process {
            key: Key(42, 20),
            ..Default::default()
        };
        current.id = history::track(&db, &current, 21)?;
        let mut live = HashMap::from([(current.key, current.clone())]);
        let first = Process {
            key: Key(42, 10),
            ..Default::default()
        };
        let addr = "192.0.2.1:42";
        let request = |rx, tx| Event::Request(42, format!("TCP {addr}"), rx, tx);
        archive_events(
            &db,
            &mut live,
            &[(42, addr.parse()?)],
            24,
            [
                (10, Event::Start(Box::new(first))),
                (13, request(50, 5)),
                (15, Event::End(Key(42, 10))),
                (17, request(1000, 1000)),
                (23, request(30, 3)),
                (22, request(50, 5)),
            ],
        )?;
        let view = View {
            tab: Tab::Net,
            ..Default::default()
        };
        let rows = activity::query(&db, &view, 24)?;
        let totals = |rows: &[Process]| {
            rows.iter()
                .map(|p| (p.key.1, p.rx, p.tx))
                .collect::<Vec<_>>()
        };
        let expected = vec![(20, 80, 8), (10, 50, 5)];
        assert_eq!(totals(&rows), expected);
        assert_eq!(totals(&history::network(&db, None, "", 0)?), expected);
        let p = &live[&current.key];
        assert_eq!((p.rx, p.tx, p.peers), (80, 8, 1));
        Ok(())
    }

    #[test]
    fn archive_repeated_requests_and_idle_tcp_intervals() -> Result<()> {
        let db = Connection::open_in_memory()?;
        history::init(&db)?;
        let p = Process {
            key: Key(42, 10),
            ..Default::default()
        };
        history::track(&db, &p, 10)?;
        for at in [12, 14] {
            archive_events(
                &db,
                &mut HashMap::new(),
                &[(42, "192.0.2.1:42".parse()?)],
                at,
                [(at, Event::Request(42, "DNS A example.org".into(), 0, 0))],
            )?;
        }
        let rows = history::network(&db, None, "", 0)?;
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].seen, rows[1].seen), (14, 14));
        let view = View {
            tab: Tab::Net,
            ..Default::default()
        };
        let rows = activity::query(&db, &view, 14)?;
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|p| p.entry.count == 2));
        Ok(())
    }

    #[test]
    fn archive_exit_before_start_across_batches_blocks_pid_reuse() -> Result<()> {
        let db = Connection::open_in_memory()?;
        history::init(&db)?;
        let earlier = Process {
            key: Key(42, 10),
            ..Default::default()
        };
        history::track(&db, &earlier, 11)?;
        let later = Process {
            key: Key(42, 20),
            name: "second.exe".into(),
            path: "second.exe".into(),
            parent: 7,
            command: "second.exe --test".into(),
            ..Default::default()
        };
        let request = |size| Event::Request(42, "TCP 192.0.2.1:42".into(), size, 0);
        let mut live = HashMap::new();
        archive_events(
            &db,
            &mut live,
            &[],
            30,
            [
                (23, request(2)),
                (25, Event::End(later.key)),
                (26, request(4)),
            ],
        )?;
        assert_eq!(history::resolve(&db, 42, 26)?, None);
        let id = history::resolve(&db, 42, 23)?.unwrap();
        archive_events(
            &db,
            &mut live,
            &[],
            35,
            [
                (20, Event::Start(Box::new(later.clone()))),
                (30, Event::End(later.key)),
                (31, request(8)),
            ],
        )?;
        let saved = history::lookup(&db, later.key)?.unwrap();
        assert_eq!((saved.id, saved.ended, saved.seen), (id, Some(25), 25));
        assert_eq!(
            (saved.name, saved.path, saved.parent),
            (later.name, later.path, 7)
        );
        assert_eq!(saved.command, later.command);
        let rows = history::network(&db, None, "", 0)?;
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].key, rows[0].rx), (later.key, 2));
        Ok(())
    }

    #[test]
    fn archive_out_of_order_lifecycle_and_requests() -> Result<()> {
        let db = Connection::open_in_memory()?;
        history::init(&db)?;
        let first = Process {
            key: Key(42, 10),
            ..Default::default()
        };
        let last = Process {
            key: Key(42, 20),
            ..Default::default()
        };
        history::track(&db, &first, 10)?;
        archive_events(
            &db,
            &mut HashMap::new(),
            &[],
            30,
            [
                (22, Event::Request(42, "DNS A example.org".into(), 0, 0)),
                (23, Event::Request(42, "GET /home".into(), 0, 0)),
                (25, Event::End(last.key)),
                (20, Event::Start(Box::new(last))),
                (27, Event::Request(42, "UDP 192.0.2.2:53".into(), 100, 0)),
            ],
        )?;
        let view = View {
            tab: Tab::Net,
            ..Default::default()
        };
        let rows = activity::query(&db, &view, 30)?;
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|p| p.key == Key(42, 20)));
        assert_eq!(history::network(&db, Some(rows[0].id), "", 0)?.len(), 2);
        assert_eq!(history::resolve(&db, 42, 27)?, None);
        Ok(())
    }

    #[test]
    fn trend_requires_twenty_intervals_and_resets_after_a_gap() {
        let mut trend = Trend::default();
        for i in 0..20 {
            assert_eq!(trend.push(i * 400_000_000, i * 2 * 1048576), None);
        }
        assert_eq!(trend.push(8_000_000_000, 40 * 1048576), Some(40 * 1048576));
        assert_eq!(trend.push(8_910_000_000, 42 * 1048576), None);
    }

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
        assert!(p.command.to_lowercase().contains("rustinspector"));
        assert!(windows::same_run(p.key));
        assert!(!windows::same_run(Key(p.key.0, p.key.1 + 1)));
        assert!(windows::terminate(p.key).is_err());
        assert!(p.peers >= 2);
        let detail = history::detail(&engine.db, &p, 0, None).unwrap();
        assert!(detail.network.iter().any(|s| s.contains(&addr.to_string())));
        println!("ETW available: {}", engine.feed.trace.is_some());
        assert!(!startup::scan().is_empty());
        engine.tick().unwrap();
        assert_eq!(engine.live[&p.key].id, p.id);
        assert!(
            !history::detail(&engine.db, &p, 0, None)
                .unwrap()
                .samples
                .is_empty()
        );
    }
}
