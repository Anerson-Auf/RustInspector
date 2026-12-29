use crate::{
    Process, files, history,
    monitor::{PageAnchor, Tab, View},
};
use rusqlite::{Connection, Result, named_params, params};

pub const LEVELS: [&str; 3] = ["Overview", "Operations", "Details"];
pub const PERIODS: [(&str, i64); 4] = [
    ("15 min", 900),
    ("1 hour", 3600),
    ("24 hours", 86400),
    ("All time", 0),
];
pub const PROTOCOLS: [&str; 5] = ["All", "DNS", "HTTP", "TCP", "UDP"];

#[derive(Clone, Default)]
pub struct Filter {
    pub level: usize,
    pub kind: usize,
    pub period: usize,
    pub before_send: Option<i64>,
    pub failed: bool,
    pub exact_target: bool,
    pub anchor: Option<PageAnchor>,
    pub scope: String,
}

#[derive(Default, Clone)]
pub struct Entry {
    pub row: i64,
    pub kind: String,
    pub status: Option<u32>,
    pub offset: Option<i64>,
    pub count: i64,
    pub extra: String,
}

pub fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS activity(
        id INTEGER PRIMARY KEY, run INTEGER REFERENCES runs ON DELETE CASCADE,
        file INTEGER, at INTEGER,kind TEXT,target TEXT,extra TEXT,rx INTEGER,tx INTEGER,
        pos INTEGER,status INTEGER,folded TEXT);
        CREATE INDEX IF NOT EXISTS by_time ON activity(file,at);
        CREATE INDEX IF NOT EXISTS by_process ON activity(run,file,at);",
    )?;
    if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? == 0 {
        let tx = db.unchecked_transaction()?;
        {
            let mut rows = tx
                .prepare("SELECT run,at,target,rx,tx FROM network ORDER BY at DESC LIMIT 100000")?;
            let mut archive = rows.query([])?;
            while let Some(row) = archive.next()? {
                net(
                    &tx,
                    row.get(0)?,
                    row.get(1)?,
                    &row.get::<_, String>(2)?,
                    row.get(3)?,
                    row.get(4)?,
                )?;
            }
        }
        tx.execute_batch("UPDATE activity SET extra=trim(extra || ' · Minute archive',' ·'); PRAGMA user_version=1;")?;
        tx.commit()?;
    }
    Ok(())
}

pub fn trim(db: &Connection, at: i64) -> Result<()> {
    for (file, limit) in [(true, 100_000), (false, 100_000)] {
        db.execute(
            "DELETE FROM activity WHERE file=?1 AND at<?2",
            (file, at - 7 * 86400 * 10_000_000),
        )?;
        db.execute(
            "DELETE FROM activity WHERE file=?1 AND (at,id)<=(
                SELECT at,id FROM activity WHERE file=?1 ORDER BY at DESC,id DESC LIMIT 1 OFFSET ?2
             )",
            (file, limit),
        )?;
    }
    Ok(())
}

#[test]
fn upgrades_archive_once() -> Result<()> {
    let db = Connection::open_in_memory()?;
    history::init(&db)?;
    let p = Process {
        key: crate::Key(5, 1),
        ..Default::default()
    };
    let run = history::track(&db, &p, 2)?;
    db.execute(
        "INSERT INTO network(run,minute,at,target,rx,tx) VALUES(?,0,3,'DNS A example.org',0,0)",
        [run],
    )?;
    db.execute_batch("PRAGMA user_version=0;")?;
    init(&db)?;
    init(&db)?;
    let mut v = View {
        tab: Tab::Net,
        ..Default::default()
    };
    v.filter.level = 2;
    let rows = query(&db, &v, 4)?;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].target, "example.org");
    assert!(rows[0].entry.extra.contains("archive"));
    Ok(())
}

pub fn file(db: &Connection, op: files::Operation) -> Result<bool> {
    let Some(run) = history::resolve(db, op.pid, op.at)? else {
        return Ok(false);
    };
    let path = op.path.as_ref();
    db.prepare_cached(
        "INSERT INTO activity(run,file,at,kind,target,extra,rx,tx,pos,status,folded)
        VALUES(?,1,?,?,?,'',?,0,?,?,?)",
    )?
    .execute(params![
        run,
        op.at,
        op.kind,
        path,
        op.size,
        op.offset,
        op.status,
        path.to_lowercase()
    ])?;
    Ok(true)
}

pub fn net(db: &Connection, run: i64, at: i64, raw: &str, rx: i64, tx: i64) -> Result<()> {
    let (op, rest) = raw.split_once(' ').unwrap_or(("HTTP", raw));
    let (kind, target, extra) = match op {
        "TCP" | "UDP" => (op, rest, String::new()),
        "DNS" => {
            let (typ, host) = rest.split_once(' ').unwrap_or(("?", rest));
            ("DNS", host, typ.to_owned())
        }
        _ => {
            let (path, meta) = rest.split_once(" · ").unwrap_or((rest, ""));
            (
                "HTTP",
                path,
                if meta.is_empty() {
                    op.to_string()
                } else {
                    format!("{op} · {meta}")
                },
            )
        }
    };
    db.prepare_cached(
        "INSERT INTO activity(run,file,at,kind,target,extra,rx,tx,folded)
      VALUES(?,0,?,?,?,?,?,?,?)",
    )?
    .execute(params![
        run,
        at,
        kind,
        target,
        extra,
        rx,
        tx,
        raw.to_lowercase()
    ])?;
    Ok(())
}

pub fn query(db: &Connection, v: &View, now: i64) -> Result<Vec<Process>> {
    let file = v.tab == Tab::Files;
    let f = &v.filter;
    let kinds: &[&str] = if file { &files::OPS } else { &PROTOCOLS };
    let op = kinds.get(f.kind).copied().unwrap_or(kinds[0]);
    let until = f
        .before_send
        .unwrap_or_else(|| f.anchor.map_or(now, |a| a.at));
    let last_id = f.anchor.map_or(i64::MAX, |a| a.last_id);
    let secs = if f.before_send.is_some() {
        60
    } else {
        PERIODS[f.period].1
    };
    let from = if secs == 0 {
        0
    } else {
        until - secs * 10_000_000
    };
    let (fields, group) = match f.level {
        0 => (
            "max(a.id),max(at),'',sum(rx),sum(tx),NULL,NULL,count(*),''",
            "GROUP BY a.run,target",
        ),
        1 => (
            "max(a.id),max(at),kind,sum(rx),sum(tx),NULL,NULL,count(*),''",
            "GROUP BY a.run,target,kind,at/600000000",
        ),
        _ => ("a.id,at,kind,rx,tx,pos,status,1,extra", ""),
    };
    let search = if f.exact_target {
        "target=:query"
    } else {
        "(:query='' OR instr(folded,:query) OR instr(unicode_lower(name),:query) OR instr(pid,:query))"
    };
    let mut stmt = db.prepare_cached(&format!(
        "SELECT r.id,pid,born,name,parent,path,ended,target,{fields}
       FROM activity a JOIN runs r ON r.id=a.run
       WHERE file=:file AND at BETWEEN :start AND :end AND a.id<=:last
       AND (:pid IS NULL OR (pid=:pid AND born=:born))
       AND (:op='All' OR kind=:op) AND (:failed=0 OR status>=2147483648)
       AND (:reads=0 OR status IS NULL OR status=0)
       AND {search}
       {group} ORDER BY 10 DESC,9 DESC LIMIT 501 OFFSET :offset"
    ))?;
    stmt.query_map(
        named_params! {
            ":file": file,
            ":start": from,
            ":end": until,
            ":last": last_id,
            ":pid": v.run.map(|k| k.0),
            ":born": v.run.map(|k| k.1),
            ":op": op,
            ":failed": f.failed,
            ":reads":f.before_send.is_some() && f.kind==3 && !f.failed,
            ":query": v.query,
            ":offset": v.page as i64 * 500,
        },
        |r| {
            Ok(Process {
                id: r.get(0)?,
                key: crate::Key(r.get(1)?, r.get(2)?),
                name: r.get(3)?,
                parent: r.get(4)?,
                path: r.get(5)?,
                ended: r.get(6)?,
                target: r.get(7)?,
                seen: r.get(9)?,
                rx: r.get(11)?,
                tx: r.get(12)?,
                entry: Entry {
                    row: r.get(8)?,
                    kind: r.get(10)?,
                    offset: r.get(13)?,
                    status: r.get(14)?,
                    count: r.get(15)?,
                    extra: r.get(16)?,
                },
                ..Default::default()
            })
        },
    )?
    .collect()
}

#[test]
fn trim_breaks_time_ties_independently_for_each_log() -> Result<()> {
    let db = Connection::open_in_memory()?;
    history::init(&db)?;
    db.execute_batch(
        "INSERT INTO runs(id,pid,born,seen) VALUES(1,42,1,3);
         WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<100001)
         INSERT INTO activity(run,file,at,rx)
           SELECT 1,flag,2,i FROM seq CROSS JOIN (SELECT 0 AS flag UNION ALL SELECT 1);",
    )?;
    trim(&db, 3)?;
    for file in [false, true] {
        let stats: (i64, i64, i64) = db.query_row(
            "SELECT count(*),coalesce(min(rx),0),coalesce(max(rx),0) FROM activity WHERE file=?",
            [file],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(stats, (100_000, 2, 100_001));
    }
    Ok(())
}

#[test]
fn file_filters_follow_one_run_across_views() -> Result<()> {
    let db = Connection::open_in_memory()?;
    history::init(&db)?;
    let minute = 600_000_000;
    let mut p = Process {
        key: crate::Key(42, 1),
        name: "Редактор.exe".into(),
        ..Default::default()
    };
    let run = history::track(&db, &p, 1)?;
    history::finish(&db, p.key, minute + 2)?;
    p.key.1 = minute + 4;
    history::track(&db, &p, minute + 4)?;
    let path = "Пример.txt";
    let denied = Some(0xc0000022);
    for (delta, kind, name, size, status) in [
        (-1, "Read", path, 1, None),
        (0, "Read", path, 2, Some(0)),
        (1, "Write", path, 4, denied),
        (2, "Write", "Пример.txt.bak", 8, denied),
        (3, "Read", path, 16, None),
        (4, "Write", path, 32, denied),
    ] {
        let recorded = file(
            &db,
            files::Operation {
                pid: 42,
                at: minute + delta,
                kind,
                path: name.into(),
                size,
                offset: Some(0),
                status,
            },
        )?;
        assert_eq!(recorded, delta != 3);
    }
    let mut v = View {
        tab: Tab::Files,
        ..Default::default()
    };
    let now = minute + 5;
    for needle in ["РЕДАКТОР", "42", "пример.txt"] {
        v.search(needle);
        assert_eq!(query(&db, &v, now)?.len(), 3);
    }
    v.filter_target(path);
    let rows = query(&db, &v, now)?;
    assert_eq!(rows.len(), 2);
    assert_eq!((rows[0].rx, rows[1].rx, rows[1].entry.count), (32, 7, 3));
    v.run = Some(crate::Key(42, 1));
    v.filter.before_send = Some(minute - 1);
    v.filter.kind = 3;
    let reads = query(&db, &v, now)?;
    assert_eq!((reads.len(), reads[0].rx), (1, 1));
    v.filter.before_send = None;
    v.filter.kind = 0;
    v.filter.level = 1;
    assert_eq!(query(&db, &v, now)?.len(), 3);
    v.filter.failed = true;
    v.filter.kind = 4;
    for level in 0..=2 {
        v.filter.level = level;
        let rows = query(&db, &v, now)?;
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].id, rows[0].rx), (run, 4));
    }
    v.search("");
    assert_eq!(query(&db, &v, now)?.len(), 2);
    v.filter.period = 3;
    v.filter.anchor = Some(PageAnchor {
        at: now,
        last_id: 5,
    });
    v.page = 1;
    v.reset_activity();
    assert_eq!(v.filter.level, 2);
    assert_eq!(query(&db, &v, now)?.len(), 5);
    assert!(query(&db, &v, now + 900 * 10_000_000)?.is_empty());
    Ok(())
}

#[test]
fn all_processes_exits_the_prior_reads_window() -> Result<()> {
    let db = Connection::open_in_memory()?;
    history::init(&db)?;
    let minute = 600_000_000;
    let mut v = View {
        tab: Tab::Files,
        run: Some(crate::Key(42, 1)),
        ..Default::default()
    };
    for pid in [42, 43] {
        let p = Process {
            key: crate::Key(pid, 1),
            ..Default::default()
        };
        history::track(&db, &p, 1)?;
        for at in [minute, 2 * minute, 3 * minute] {
            assert!(file(
                &db,
                files::Operation {
                    pid,
                    at,
                    kind: "Read",
                    path: "example.txt".into(),
                    size: 1,
                    offset: None,
                    status: Some(0),
                }
            )?);
        }
    }
    v.filter.level = 2;
    v.filter.kind = 3;
    v.filter.before_send = Some(2 * minute);
    v.filter.scope = "PID 42".into();
    assert_eq!(query(&db, &v, 3 * minute)?.len(), 2);
    v.clear_run();
    assert!(v.run.is_none() && v.filter.scope.is_empty());
    assert!(v.filter.before_send.is_none());
    assert_eq!((v.filter.period, v.filter.kind, v.filter.level), (0, 3, 2));
    assert_eq!(query(&db, &v, 3 * minute)?.len(), 6);
    assert!(query(&db, &v, 19 * minute)?.is_empty());
    v.filter.period = 3;
    v.clear_run();
    assert_eq!(query(&db, &v, 19 * minute)?.len(), 6);
    Ok(())
}

#[test]
fn levels_and_filters() -> Result<()> {
    let db = Connection::open_in_memory()?;
    history::init(&db)?;
    let p = Process {
        key: crate::Key(42, 1),
        name: "Editor.exe".into(),
        ..Default::default()
    };
    let run = history::track(&db, &p, 2)?;
    for (i, kind) in ["Read", "Read", "Write"].into_iter().enumerate() {
        assert!(file(
            &db,
            files::Operation {
                at: i as i64 + 2,
                pid: 42,
                kind,
                path: "Отчёт.txt".into(),
                size: 512,
                offset: Some(i as i64 * 512),
                status: Some(if i == 2 { 0xc0000022 } else { 0 })
            }
        )?);
    }
    let mut view = View {
        tab: Tab::Files,
        query: "отчёт".into(),
        ..Default::default()
    };
    let result = query(&db, &view, 5)?;
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].entry.count, 3);
    assert_eq!(result[0].rx, 1536);
    assert!(result[0].entry.kind.is_empty());
    view.filter.level = 1;
    assert_eq!(query(&db, &view, 5)?.len(), 2);
    view.filter.level = 2;
    assert_eq!(query(&db, &view, 5)?.len(), 3);
    view.filter.failed = true;
    let result = query(&db, &view, 5)?;
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].entry.offset, Some(1024));
    view.filter.kind = 3;
    assert!(query(&db, &view, 5)?.is_empty());
    view = View {
        tab: Tab::Net,
        ..Default::default()
    };
    for at in [4, 5] {
        net(&db, run, at, "GET https://example.org/a · JSON", 0, 0)?;
    }
    assert_eq!(query(&db, &view, 6)?.len(), 1);
    view.filter.level = 2;
    let lines = query(&db, &view, 6)?;
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].entry.extra, "GET · JSON");
    view.run = Some(crate::Key(42, 2));
    assert!(query(&db, &view, 6)?.is_empty());
    view.run = None;
    assert!(query(&db, &view, 20_000_000_000)?.is_empty());
    trim(&db, 8 * 86400 * 10_000_000)?;
    Ok(())
}
