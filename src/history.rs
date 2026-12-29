use crate::{Key, Process, monitor::PageAnchor, stamp};
use rusqlite::{Connection, OptionalExtension, Result, functions::FunctionFlags, params};

#[derive(Default, Clone)]
pub struct Detail {
    pub parent: Option<Process>,
    pub key: Key,
    pub older: bool,
    pub samples: Vec<Point>,
    pub network: Vec<String>,
}

#[derive(Clone, Default)]
pub struct Point {
    pub id: i64,
    pub at: i64,
    pub cpu: f32,
    pub rss: i64,
    pub private: i64,
    pub input: i64,
    pub output: i64,
}

pub fn init(db: &Connection) -> Result<()> {
    // Match the UI's Unicode search even on archives created before this version.
    db.create_scalar_function(
        "unicode_lower",
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| Ok(ctx.get::<String>(0)?.to_lowercase()),
    )?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
    PRAGMA synchronous=NORMAL;
    PRAGMA cache_size=-3072;
    PRAGMA wal_autocheckpoint=512;
    PRAGMA foreign_keys=ON;
    CREATE TABLE IF NOT EXISTS runs(
        id INTEGER PRIMARY KEY,pid INTEGER,born INTEGER,name TEXT,parent INTEGER,path TEXT,
        seen INTEGER,ended INTEGER,UNIQUE(pid,born));
    CREATE INDEX IF NOT EXISTS by_start ON runs(born);
    CREATE TABLE IF NOT EXISTS commands(
        run INTEGER PRIMARY KEY REFERENCES runs ON DELETE CASCADE, line TEXT NOT NULL);
    CREATE TABLE IF NOT EXISTS samples(
        id INTEGER PRIMARY KEY,run INTEGER REFERENCES runs ON DELETE CASCADE,
        at INTEGER,cpu REAL,rss INTEGER,private INTEGER,rd INTEGER,wr INTEGER);
    CREATE INDEX IF NOT EXISTS by_run ON samples(run,id);
    CREATE TABLE IF NOT EXISTS network(
        id INTEGER PRIMARY KEY,run INTEGER REFERENCES runs ON DELETE CASCADE,
        minute INTEGER,at INTEGER,target TEXT,rx INTEGER,tx INTEGER,
        UNIQUE(run,minute,target));
    CREATE INDEX IF NOT EXISTS all_time ON network(at);
    CREATE INDEX IF NOT EXISTS net_time ON network(run,at);",
    )?;
    crate::activity::init(db)
}

pub fn track(db: &Connection, p: &Process, at: i64) -> Result<i64> {
    let id = db
        .prepare_cached(
            "INSERT INTO runs(pid,born,name,parent,path,seen) VALUES(?,?,?,?,?,?)
        ON CONFLICT(pid,born) DO UPDATE SET seen=coalesce(ended,max(seen,excluded.seen)),
        parent=CASE WHEN parent=0 THEN excluded.parent ELSE parent END,
        name=CASE WHEN name='' OR name='PID '||pid THEN excluded.name ELSE name END,
        path=CASE WHEN path='' THEN excluded.path ELSE path END RETURNING id",
        )?
        .query_row(
            params![p.key.0, p.key.1, p.name, p.parent, p.path, at],
            |r| r.get(0),
        )?;
    if !p.command.is_empty() {
        db.prepare_cached("INSERT OR IGNORE INTO commands(run,line) VALUES(?,?)")?
            .execute(params![id, p.command.as_ref()])?;
    }
    Ok(id)
}

pub fn finish(db: &Connection, key: Key, at: i64) -> Result<()> {
    let updated = db
        .prepare_cached(
            "UPDATE runs SET ended=?1,seen=?1 WHERE pid=?2 AND born=?3
         AND (ended IS NULL OR ended>?1)",
        )?
        .execute(params![at, key.0, key.1])?;
    // An exit carries the start time even if the corresponding start arrives in a later batch.
    if updated == 0 && key.1 > 0 && key.1 <= at {
        db.prepare_cached(
            "INSERT INTO runs(pid,born,name,parent,path,seen,ended)
             VALUES(?1,?2,'PID '||?1,0,'',?3,?3) ON CONFLICT(pid,born) DO NOTHING",
        )?
        .execute(params![key.0, key.1, at])?;
    }
    Ok(())
}

pub fn point(db: &Connection, p: &Process, at: i64) -> Result<()> {
    if db
        .prepare_cached(
            "UPDATE runs SET seen=max(seen,?1) WHERE id=?2 AND ended IS NULL
             AND ?1 IS NOT (SELECT at FROM samples WHERE run=?2 ORDER BY id DESC LIMIT 1)",
        )?
        .execute((at, p.id))?
        == 0
    {
        return Ok(());
    }
    db.prepare_cached("INSERT INTO samples(run,at,cpu,rss,private,rd,wr) VALUES(?,?,?,?,?,?,?)")?
        .execute(params![
            p.id, at, p.cpu, p.rss, p.private, p.input, p.output
        ])?;
    Ok(())
}

pub fn resolve(db: &Connection, pid: u32, time: i64) -> Result<Option<i64>> {
    // Test the exit only after choosing the latest start. A PID never reverts to an older run.
    db.prepare_cached(
        "SELECT id FROM (
            SELECT id,ended FROM runs WHERE pid=?1 AND born<=?2 ORDER BY born DESC LIMIT 1
         ) WHERE ended IS NULL OR ended>=?2",
    )?
    .query_row((pid, time), |r| r.get(0))
    .optional()
}

pub fn record(db: &Connection, run: i64, time: i64, target: &str, rx: i64, tx: i64) -> Result<()> {
    db.prepare_cached(
        "INSERT INTO network(run,minute,at,target,rx,tx) VALUES(?,?,?,?,?,?)
         ON CONFLICT(run,minute,target) DO UPDATE SET
         at=max(at,excluded.at),rx=rx+excluded.rx,tx=tx+excluded.tx",
    )?
    .execute(params![run, time / 600_000_000, time, target, rx, tx])?;
    crate::activity::net(db, run, time, target, rx, tx)
}

pub fn cleanup(db: &Connection, now: i64) -> Result<()> {
    db.execute(
        "DELETE FROM runs WHERE seen<?",
        [now - 7 * 86400 * 10_000_000],
    )?;
    db.execute_batch(
        "DELETE FROM runs WHERE ended IS NOT NULL AND id <=
            (SELECT id FROM runs ORDER BY id DESC LIMIT 1 OFFSET 50000);",
    )?;
    for table in ["samples", "network"] {
        db.execute(
            &format!("DELETE FROM {table} WHERE at<?"),
            [now - 7 * 86400 * 10_000_000],
        )?;
    }
    db.execute_batch(
        "DELETE FROM samples WHERE id <=
            (SELECT id FROM samples ORDER BY id DESC LIMIT 1 OFFSET 1200000);
         DELETE FROM network WHERE (at,id) <=
            (SELECT at,id FROM network ORDER BY at DESC,id DESC LIMIT 1 OFFSET 150000);",
    )
}

fn read_run(r: &rusqlite::Row<'_>) -> Result<Process> {
    Ok(Process {
        id: r.get(0)?,
        key: Key(r.get(1)?, r.get(2)?),
        name: r.get(3)?,
        parent: r.get(4)?,
        path: r.get(5)?,
        seen: r.get(6)?,
        ended: r.get(7)?,
        command: r.get::<_, Option<String>>(8)?.unwrap_or_default().into(),
        ..Default::default()
    })
}

pub fn lookup(db: &Connection, key: Key) -> Result<Option<Process>> {
    db.prepare_cached(
        "SELECT id,pid,born,name,parent,path,seen,ended,line FROM runs
         LEFT JOIN commands ON run=id WHERE pid=? AND born=?",
    )?
    .query_row((key.0, key.1), read_run)
    .optional()
}

pub fn runs(
    db: &Connection,
    query: &str,
    page: usize,
    anchor: Option<PageAnchor>,
) -> Result<Vec<Process>> {
    let mut stmt = db.prepare_cached(
        "SELECT id,pid,born,name,parent,path,seen,ended,line FROM runs LEFT JOIN commands ON run=id
      WHERE id<=?3 AND (?1='' OR instr(unicode_lower(name),?1)
          OR instr(unicode_lower(coalesce(line,'')),?1)
          OR instr(unicode_lower(path),?1) OR instr(pid,?1))
      ORDER BY born DESC,id DESC LIMIT 501 OFFSET ?2",
    )?;
    let last_id = anchor.map_or(i64::MAX, |a| a.last_id);
    stmt.query_map((query, page as i64 * 500, last_id), read_run)?
        .collect()
}

#[cfg(test)]
pub fn network(
    db: &Connection,
    run: Option<i64>,
    query: &str,
    page: usize,
) -> Result<Vec<Process>> {
    let filter = if run.is_some() {
        "n.run=?1"
    } else {
        "?1 IS NULL"
    };
    let mut stmt=db.prepare_cached(&format!("SELECT r.id,pid,born,name,parent,path,n.at,target,rx,tx,ended FROM network n
      JOIN runs r ON r.id=n.run WHERE {filter} AND (?2='' OR instr(unicode_lower(target),?2) OR instr(unicode_lower(name),?2) OR instr(pid,?2))
      ORDER BY n.at DESC,n.id DESC LIMIT 501 OFFSET ?3"))?;
    stmt.query_map((run, query, page as i64 * 500), |r| {
        Ok(Process {
            id: r.get(0)?,
            key: Key(r.get(1)?, r.get(2)?),
            name: r.get(3)?,
            parent: r.get(4)?,
            path: r.get(5)?,
            seen: r.get(6)?,
            target: r.get(7)?,
            rx: r.get(8)?,
            tx: r.get(9)?,
            ended: r.get(10)?,
            ..Default::default()
        })
    })?
    .collect()
}

pub fn recent(db: &Connection, id: i64, at: i64) -> Result<Vec<(i64, i64)>> {
    let mut stmt = db.prepare_cached(
        "SELECT at,private FROM samples WHERE run=? AND at>=? ORDER BY id DESC LIMIT 20",
    )?;
    let mut points = stmt
        .query_map((id, at - 700 * 10_000_000), |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<Vec<_>>>()?;
    points.reverse();
    Ok(points)
}

pub fn detail(db: &Connection, p: &Process, offset: usize, latest: Option<i64>) -> Result<Detail> {
    let mut stmt = db.prepare_cached(
        "SELECT at,cpu,rss,private,rd,wr,id FROM samples
         WHERE run=? AND id<=? ORDER BY id DESC LIMIT 121 OFFSET ?",
    )?;
    let mut samples: Vec<Point> = stmt
        .query_map(
            [p.id, latest.unwrap_or(i64::MAX), offset as i64 * 120],
            |r| {
                Ok(Point {
                    id: r.get(6)?,
                    at: r.get(0)?,
                    cpu: r.get(1)?,
                    rss: r.get(2)?,
                    private: r.get(3)?,
                    input: r.get(4)?,
                    output: r.get(5)?,
                })
            },
        )?
        .collect::<Result<_>>()?;
    let older = samples.len() > 120;
    samples.truncate(120);
    let network = db
        .prepare_cached(
            "SELECT at,target FROM network WHERE run=? ORDER BY at DESC,id DESC LIMIT 12",
        )?
        .query_map([p.id], |r| {
            Ok(format!(
                "{}   {}",
                stamp(r.get(0)?, false),
                r.get::<_, String>(1)?
            ))
        })?
        .collect::<Result<_>>()?;
    let parent = if p.parent > 0
        && p.parent != p.key.0
        && let Some(id) = resolve(db, p.parent, p.key.1)?
    {
        db.prepare_cached(
            "SELECT id,pid,born,name,parent,path,seen,ended,line FROM runs
          LEFT JOIN commands ON run=id WHERE id=? AND seen>=?",
        )?
        .query_row((id, p.key.1), read_run)
        .optional()?
    } else {
        None
    };
    Ok(Detail {
        parent,
        older,
        key: p.key,
        samples,
        network,
    })
}

#[test]
fn reopen_and_expire_only_the_local_test_archive()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    use crate::{
        activity,
        monitor::{Tab, View},
    };
    let dir = tempfile::Builder::new()
        .prefix(".check.")
        .tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
    let path = dir.path().join("archive.sqlite");
    let mut p = Process {
        key: Key(42, 1),
        ..Default::default()
    };
    {
        let db = Connection::open(&path)?;
        init(&db)?;
        p.id = track(&db, &p, 1)?;
        for at in [99, 100] {
            point(&db, &p, at)?;
            record(&db, p.id, at, &format!("DNS A {at}.example"), 0, 0)?;
        }
        finish(&db, p.key, 102)?;
    }

    let db = Connection::open(&path)?;
    init(&db)?;
    let v = View {
        tab: Tab::Net,
        run: Some(p.key),
        ..Default::default()
    };
    assert_eq!(activity::query(&db, &v, 105)?.len(), 2);
    let week = 7 * 86400 * 10_000_000;
    activity::trim(&db, week + 100)?;
    cleanup(&db, week + 100)?;
    let d = detail(&db, &p, 0, None)?;
    assert_eq!((d.samples.len(), d.samples[0].at), (1, 100));
    assert_eq!(d.network.len(), 1);
    assert_eq!(activity::query(&db, &v, 105)?[0].target, "100.example");
    cleanup(&db, week + 103)?;
    assert!(lookup(&db, p.key)?.is_none());
    for table in ["samples", "network", "activity"] {
        let count: i64 =
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
        assert_eq!(count, 0, "{table}");
    }

    let other = Process {
        key: Key(42, 110),
        ..Default::default()
    };
    let id = track(&db, &other, 110)?;
    assert_eq!(id, p.id);
    record(&db, id, 111, "DNS A new.example", 0, 0)?;
    assert!(activity::query(&db, &v, 112)?.is_empty());
    assert!(!db.prepare("PRAGMA foreign_key_check")?.exists([])?);
    drop(db);
    dir.close()?;
    Ok(())
}

#[test]
fn parent_never_reverts_to_a_previous_launch() -> Result<()> {
    let db = Connection::open_in_memory()?;
    init(&db)?;
    let mut parent = Process {
        key: Key(42, 10),
        ..Default::default()
    };
    track(&db, &parent, 10)?;
    // The next snapshot noticed the old process was gone after a short second run.
    finish(&db, parent.key, 40)?;
    parent.key.1 = 20;
    track(&db, &parent, 20)?;
    finish(&db, parent.key, 25)?;
    parent.key.1 = 35;
    track(&db, &parent, 36)?;
    for (born, expected) in [
        (15, Some(10)),
        (20, Some(20)),
        (25, Some(20)),
        (26, None),
        (35, Some(35)),
        (37, None),
    ] {
        let child = Process {
            key: Key(70, born),
            parent: 42,
            ..Default::default()
        };
        let found = detail(&db, &child, 0, None)?.parent;
        assert_eq!(found.map(|p| p.key.1), expected, "child born at {born}");
    }
    Ok(())
}

#[test]
fn latest_exit_blocks_an_older_run_with_unknown_end() -> Result<()> {
    let db = Connection::open_in_memory()?;
    init(&db)?;
    let mut p = Process {
        key: Key(42, 10),
        ..Default::default()
    };
    let first = track(&db, &p, 11)?;
    p.key.1 = 20;
    let second = track(&db, &p, 21)?;
    finish(&db, p.key, 25)?;
    assert_eq!(resolve(&db, 42, 9)?, None);
    assert_eq!(resolve(&db, 42, 11)?, Some(first));
    assert_eq!(resolve(&db, 42, 20)?, Some(second));
    assert_eq!(resolve(&db, 42, 25)?, Some(second));
    assert_eq!(resolve(&db, 42, 26)?, None);
    Ok(())
}

#[test]
fn an_exit_between_snapshots_keeps_its_timestamp() -> Result<()> {
    let db = Connection::open_in_memory()?;
    init(&db)?;
    let mut p = Process {
        key: Key(42, 10),
        ..Default::default()
    };
    p.id = track(&db, &p, 11)?;
    point(&db, &p, 11)?;
    point(&db, &p, 11)?;
    finish(&db, p.key, 15)?;
    point(&db, &p, 20)?;
    finish(&db, p.key, 20)?;
    let row = &runs(&db, "42", 0, None)?[0];
    assert_eq!((row.ended, row.seen), (Some(15), 15));
    assert_eq!(lookup(&db, p.key)?.unwrap().ended, Some(15));
    assert_eq!(detail(&db, &p, 0, None)?.samples.len(), 1);
    Ok(())
}

#[test]
fn snapshot_replaces_missing_image_name_for_the_same_run() -> Result<()> {
    let db = Connection::open_in_memory()?;
    init(&db)?;
    let mut p = Process {
        key: Key(42, 10),
        name: "PID 42".into(),
        ..Default::default()
    };
    let run = track(&db, &p, 10)?;
    p.name = "editor.exe".into();
    p.path = r"C:\editor.exe".into();
    assert_eq!(track(&db, &p, 12)?, run);
    let rows = runs(&db, "", 0, None)?;
    assert_eq!(rows.len(), 1);
    assert_eq!((&rows[0].name, &rows[0].path), (&p.name, &p.path));
    Ok(())
}

#[test]
fn history_search_matches_unicode_names_and_paths() -> Result<()> {
    let db = Connection::open_in_memory()?;
    init(&db)?;
    let p = Process {
        key: Key(42, 10),
        name: "Редактор.exe".into(),
        path: r"C:\Проекты\Редактор.exe".into(),
        ..Default::default()
    };
    let id = track(&db, &p, 11)?;
    for query in ["редактор", "проекты", "42"] {
        let rows = runs(&db, query, 0, None)?;
        assert_eq!(rows.len(), 1, "{query}");
        assert_eq!(rows[0].id, id);
    }
    Ok(())
}

#[test]
fn retention_counts_rows_after_cascade_deletions() -> Result<()> {
    let db = Connection::open_in_memory()?;
    init(&db)?;
    db.execute_batch(
        "INSERT INTO runs(id,pid,born,seen) VALUES(1,42,1,5);
         INSERT INTO samples(id,run,at) VALUES(1,1,2),(1200002,1,4);
         INSERT INTO network(id,run,at,minute,target,rx,tx)
           VALUES(1,1,2,0,'a',1,0),(150002,1,4,0,'b',2,0);",
    )?;
    cleanup(&db, 5)?;
    for table in ["samples", "network"] {
        let count: i64 =
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
        assert_eq!(count, 2, "{table}");
    }
    Ok(())
}

#[test]
fn pid_reuse_late_events_and_retention() -> Result<()> {
    let db = Connection::open_in_memory()?;
    init(&db)?;
    let mut p = Process {
        key: Key(20, 10),
        ..Default::default()
    };
    p.id = track(&db, &p, 10)?;
    point(&db, &p, 11)?;
    assert_eq!(recent(&db, p.id, 20)?, vec![(11, 0)]);
    for t in 0..120 {
        point(&db, &p, 21 + t)?;
    }
    let first = detail(&db, &p, 0, None)?;
    assert!(first.older);
    assert_eq!(first.samples.len(), 120);
    point(&db, &p, 149)?;
    let older = detail(&db, &p, 1, Some(first.samples[0].id))?;
    assert_eq!(older.samples.len(), 1);
    assert_eq!(older.samples[0].at, 11);
    assert_eq!(detail(&db, &p, 0, None)?.samples[0].at, 149);
    finish(&db, p.key, 150)?;
    let second = Process {
        key: Key(20, 180),
        ..Default::default()
    };
    track(&db, &second, 180)?;
    for t in [11, 14, 160, 190] {
        if let Some(run) = resolve(&db, 20, t)? {
            record(&db, run, t, "TCP example", 1, 2)?;
        }
    }
    assert_eq!(network(&db, None, "", 0)?.len(), 2);
    assert_eq!(network(&db, Some(p.id), "", 0)?[0].rx, 2);
    assert_eq!(recent(&db, p.id, 190)?.len(), 20);
    cleanup(&db, 8 * 86400 * 10_000_000)?;
    assert!(runs(&db, "", 0, None)?.is_empty());
    assert!(network(&db, None, "", 0)?.is_empty());
    Ok(())
}
