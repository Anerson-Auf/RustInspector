use crate::{Key, Process, stamp};
use rusqlite::{Connection, OptionalExtension, Result, params};

#[derive(Default, Clone)]
pub struct Detail {
    pub key: Key,
    pub older: bool,
    pub samples: Vec<Point>,
    pub network: Vec<String>,
}

#[derive(Clone, Default)]
pub struct Point {
    pub at: i64,
    pub cpu: f32,
    pub rss: i64,
    pub private: i64,
    pub input: i64,
    pub output: i64,
}

pub fn init(db: &Connection) -> Result<()> {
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
    db.prepare_cached(
        "INSERT INTO runs(pid,born,name,parent,path,seen) VALUES(?,?,?,?,?,?)
        ON CONFLICT(pid,born) DO UPDATE SET seen=max(seen,excluded.seen),
        path=CASE WHEN path='' THEN excluded.path ELSE path END RETURNING id",
    )?
    .query_row(
        params![p.key.0, p.key.1, p.name, p.parent, p.path, at],
        |r| r.get(0),
    )
}

pub fn finish(db: &Connection, key: Key, at: i64) -> Result<()> {
    db.prepare_cached("UPDATE runs SET ended=?,seen=? WHERE pid=? AND born=?")?
        .execute(params![at, at, key.0, key.1])?;
    Ok(())
}

pub fn point(db: &Connection, p: &Process, at: i64) -> Result<()> {
    db.prepare_cached("INSERT INTO samples(run,at,cpu,rss,private,rd,wr) VALUES(?,?,?,?,?,?,?)")?
        .execute(params![
            p.id, at, p.cpu, p.rss, p.private, p.input, p.output
        ])?;
    db.prepare_cached("UPDATE runs SET seen=?,ended=NULL WHERE id=?")?
        .execute((at, p.id))?;
    Ok(())
}

pub fn resolve(db: &Connection, pid: u32, time: i64) -> Result<Option<i64>> {
    let id: Option<i64> = db
        .prepare_cached(
            "SELECT id FROM runs WHERE pid=? AND born<=?
        AND (ended IS NULL OR ended>=?) ORDER BY born DESC LIMIT 1",
        )?
        .query_row((pid, time, time), |r| r.get(0))
        .optional()?;
    Ok(id)
}
pub fn record(db: &Connection, pid: u32, time: i64, target: &str, rx: i64, tx: i64) -> Result<()> {
    if let Some(id) = resolve(db, pid, time)? {
        let changed=
        db.prepare_cached("INSERT INTO network(run,minute,at,target,rx,tx) VALUES(?,?,?,?,?,?)
         ON CONFLICT(run,minute,target) DO UPDATE SET at=max(at,excluded.at),rx=rx+excluded.rx,tx=tx+excluded.tx WHERE excluded.rx>0 OR excluded.tx>0")?
          .execute(params![id,time/600_000_000,time,target,rx,tx])?;
        let socket = target.starts_with("TCP ") || target.starts_with("UDP ");
        if changed > 0 && socket {
            crate::activity::net(db, id, time, target, rx, tx)?;
        }
    }
    Ok(())
}

pub fn cleanup(db: &Connection, now: i64) -> Result<()> {
    db.execute(
        "DELETE FROM runs WHERE seen<?",
        [now - 7 * 86400 * 10_000_000],
    )?;
    db.execute_batch(
        "DELETE FROM samples WHERE id <= (SELECT max(id) FROM samples)-1200000;
        DELETE FROM network WHERE id <= (SELECT max(id) FROM network)-150000;
        DELETE FROM runs WHERE ended IS NOT NULL AND id <= (SELECT max(id) FROM runs)-50000;",
    )?;
    for table in ["samples", "network"] {
        db.execute(
            &format!("DELETE FROM {table} WHERE at<?"),
            [now - 7 * 86400 * 10_000_000],
        )?;
    }
    Ok(())
}

pub fn runs(db: &Connection, query: &str, page: usize) -> Result<Vec<Process>> {
    let mut stmt = db.prepare_cached(
        "SELECT id,pid,born,name,parent,path,seen,ended FROM runs
      WHERE ?1='' OR instr(lower(name),?1) OR instr(lower(path),?1) OR instr(pid,?1)
      ORDER BY born DESC,id DESC LIMIT 501 OFFSET ?2",
    )?;
    stmt.query_map((query, page as i64 * 500), |r| {
        Ok(Process {
            id: r.get(0)?,
            key: Key(r.get(1)?, r.get(2)?),
            name: r.get(3)?,
            parent: r.get(4)?,
            path: r.get(5)?,
            seen: r.get(6)?,
            ended: r.get(7)?,
            ..Default::default()
        })
    })?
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
      JOIN runs r ON r.id=n.run WHERE {filter} AND (?2='' OR instr(lower(target),?2) OR instr(lower(name),?2) OR instr(pid,?2))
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

pub fn detail(db: &Connection, p: &Process, offset: usize) -> Result<Detail> {
    let mut stmt = db.prepare_cached(
        "SELECT at,cpu,rss,private,rd,wr FROM samples WHERE run=? ORDER BY id DESC LIMIT 121 OFFSET ?",
    )?;
    let mut samples: Vec<Point> = stmt
        .query_map([p.id, offset as i64 * 120], |r| {
            Ok(Point {
                at: r.get(0)?,
                cpu: r.get(1)?,
                rss: r.get(2)?,
                private: r.get(3)?,
                input: r.get(4)?,
                output: r.get(5)?,
            })
        })?
        .collect::<Result<_>>()?;
    let older = samples.len() > 120;
    samples.truncate(120);
    let network = db
        .prepare_cached("SELECT at,target FROM network WHERE run=? ORDER BY at DESC LIMIT 12")?
        .query_map([p.id], |r| {
            Ok(format!(
                "{}   {}",
                stamp(r.get(0)?, false),
                r.get::<_, String>(1)?
            ))
        })?
        .collect::<Result<_>>()?;
    Ok(Detail {
        older,
        key: p.key,
        samples,
        network,
    })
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
    finish(&db, p.key, 15)?;
    let second = Process {
        key: Key(20, 18),
        ..Default::default()
    };
    track(&db, &second, 18)?;
    for t in [11, 14, 16, 19] {
        record(&db, 20, t, "example", 1, 2)?;
    }
    assert_eq!(network(&db, None, "", 0)?.len(), 2);
    assert_eq!(network(&db, Some(p.id), "", 0)?[0].rx, 2);
    assert_eq!(detail(&db, &p, 0)?.samples.len(), 1);
    assert_eq!(recent(&db, p.id, 20)?, vec![(11, 0)]);
    for t in 0..120 {
        point(&db, &p, 21 + t)?;
    }
    assert!(detail(&db, &p, 0)?.older);
    assert_eq!(detail(&db, &p, 1)?.samples[0].at, 11);
    cleanup(&db, 8 * 86400 * 10_000_000)?;
    assert!(runs(&db, "", 0)?.is_empty());
    assert!(network(&db, None, "", 0)?.is_empty());
    Ok(())
}
