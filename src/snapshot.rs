use super::*;
use paths::Root;
use rusqlite::{Connection, params};
use std::collections::HashMap;
const TABLE: &str = "CREATE TABLE IF NOT EXISTS file_snapshot(path TEXT,src_dir TEXT NOT NULL DEFAULT '',dst_dir TEXT NOT NULL DEFAULT '', size INTEGER,mtime REAL,file_hash TEXT,PRIMARY KEY(path,src_dir,dst_dir))";
pub fn open(dir: &Path) -> Result<Connection> {
    let mut db = Connection::open(dir.join("sync_snapshot.db"))?;
    let _ = db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;");
    let tx = db.transaction()?;
    tx.execute_batch(TABLE)?;
    if tx
        .prepare("SELECT src_dir,dst_dir FROM file_snapshot")
        .is_err()
    {
        tx.execute_batch("ALTER TABLE file_snapshot RENAME TO file_snapshot_old")?;
        tx.execute_batch(TABLE)?;
        tx.execute_batch("INSERT OR IGNORE INTO file_snapshot(path,size,mtime,file_hash) SELECT path,size,mtime,file_hash FROM file_snapshot_old; DROP TABLE file_snapshot_old;")?;
    }
    tx.execute_batch("CREATE INDEX IF NOT EXISTS snapshot_pair ON file_snapshot(src_dir,dst_dir)")?;
    let groups = tx
        .prepare("SELECT DISTINCT src_dir,dst_dir FROM file_snapshot")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (s, d) in groups {
        let norm = |v: &str| -> Result<String> {
            if v.is_empty() {
                Ok(String::new())
            } else {
                Ok(canonical_key(&std::path::absolute(v)?))
            }
        };
        let (a, b) = (norm(&s)?, norm(&d)?);
        if s != a || d != b {
            tx.execute("UPDATE OR IGNORE file_snapshot SET src_dir=?,dst_dir=? WHERE src_dir=? AND dst_dir=?",params![a,b,s,d])?;
            tx.execute(
                "DELETE FROM file_snapshot WHERE src_dir=? AND dst_dir=?",
                params![s, d],
            )?;
        }
    }
    tx.commit()?;
    Ok(db)
}
pub fn load(db: &Connection, r: &Root) -> Result<HashMap<String, (u64, f64)>> {
    let mut stmt =
        db.prepare("SELECT path,size,mtime FROM file_snapshot WHERE src_dir=? AND dst_dir=?")?;
    Ok(stmt
        .query_map(
            [canonical_key(&r.source), canonical_key(&r.target)],
            |row| {
                Ok((
                    key(Path::new(&row.get::<_, String>(0)?)),
                    (row.get(1)?, row.get(2)?),
                ))
            },
        )?
        .collect::<rusqlite::Result<_>>()?)
}
pub fn record(db: &Connection, r: &Root, d: &Diff) -> Result<()> {
    let (a, b, p) = (
        canonical_key(&r.source),
        canonical_key(&r.target),
        key(&d.rel),
    );
    if let Some(stamp) = d.source {
        db.prepare_cached("INSERT OR REPLACE INTO file_snapshot(path,src_dir,dst_dir,size,mtime,file_hash) VALUES(?,?,?,?,?,NULL)")?.execute(params![p,a,b,stamp.size,stamp.time()])?;
    } else if d.status == Status::ExtraDir {
        db.prepare_cached(
            "DELETE FROM file_snapshot WHERE src_dir=?1 AND dst_dir=?2 AND
            (path=?3 OR substr(path,1,length(?3)+1)=?3 || '/')",
        )?
        .execute(params![a, b, p])?;
    } else {
        db.prepare_cached("DELETE FROM file_snapshot WHERE path=? AND src_dir=? AND dst_dir=?")?
            .execute(params![p, a, b])?;
    }
    Ok(())
}
