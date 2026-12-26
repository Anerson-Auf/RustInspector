use crate::{
    Process, files, history,
    monitor::{Tab, View},
};
use rusqlite::{Connection, Result, params};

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
    pub failed: bool,
    pub anchor: Option<i64>,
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
        db.execute("DELETE FROM activity WHERE file=?1 AND at<=(SELECT at FROM activity WHERE file=?1 ORDER BY at DESC LIMIT 1 OFFSET ?2)",(file,limit))?;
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
    let until = f.anchor.unwrap_or(now);
    let secs = PERIODS[f.period].1;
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
    let mut stmt = db.prepare_cached(&format!(
        "SELECT r.id,pid,born,name,parent,path,ended,target,{fields}
       FROM activity a JOIN runs r ON r.id=a.run
       WHERE file=?1 AND at BETWEEN ?2 AND ?3 AND (?4 IS NULL OR a.run=?4)
       AND (?5='All' OR kind=?5) AND (?6=0 OR status>=2147483648)
       AND (?7='' OR instr(folded,?7) OR instr(lower(name),?7) OR instr(pid,?7))
       {group} ORDER BY 10 DESC,9 DESC LIMIT 501 OFFSET ?8"
    ))?;
    stmt.query_map(
        params![
            file,
            from,
            until,
            v.run,
            op,
            f.failed,
            v.query,
            v.page as i64 * 500
        ],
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
    view.run = Some(run + 1);
    assert!(query(&db, &view, 6)?.is_empty());
    view.run = None;
    assert!(query(&db, &view, 20_000_000_000)?.is_empty());
    trim(&db, 8 * 86400 * 10_000_000)?;
    Ok(())
}
