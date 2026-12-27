use super::*;
use rusqlite::Transaction;

pub(super) fn attach(
    tx: &Transaction<'_>,
    turn: i64,
    blobs: BTreeMap<String, Option<Vec<u8>>>,
    same_turn: bool,
) -> Result<()> {
    let mut links = Vec::new();
    let mut add = tx.prepare("INSERT OR IGNORE INTO blobs(hash,data) VALUES(?,?)")?;
    for (key, data) in blobs {
        if let Some(data) = data {
            add.execute(params![key, data])?;
        } else if same_turn {
            // The matching baseline owns this immutable blob already. A cache
            // hit from a different turn still needs its own independent link.
            continue;
        }
        links.push(key);
    }
    if !links.is_empty() {
        // One batch of sorted, unique keys, regardless of SQLite's bind limit.
        tx.execute(
            "INSERT OR IGNORE INTO images(turn,hash) SELECT ?1,value FROM json_each(?2)",
            params![turn, serde_json::to_string(&links)?],
        )?;
    }
    Ok(())
}

pub(super) fn retain_latest(tx: &Transaction<'_>, root: &str, thread: &str) -> Result<()> {
    // Only a new baseline grows the history. Bound the deletion to the oldest
    // current rows instead of scanning all historical markers for this thread.
    let cutoff: Option<i64> = tx
        .query_row(
            "SELECT id FROM turns WHERE root=? AND thread=? ORDER BY id DESC LIMIT 1 OFFSET 8",
            params![root, thread],
            |r| r.get(0),
        )
        .optional()?;
    let Some(cutoff) = cutoff else {
        return Ok(());
    };
    tx.execute(
        "INSERT OR IGNORE INTO expired SELECT root,thread,run FROM turns
         WHERE root=? AND thread=? AND id<=?",
        params![root, thread, cutoff],
    )?;
    tx.execute(
        "DELETE FROM turns WHERE root=? AND thread=? AND id<=?",
        params![root, thread, cutoff],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(db: &Connection, run: i64) -> Result<i64> {
        db.execute(
            "INSERT INTO turns(root,thread,run,started,before) VALUES('project','chat',?,'','{}')",
            [run],
        )?;
        Ok(db.last_insert_rowid())
    }

    #[test]
    fn postimage_links_only_new_blobs_and_cross_turn_reuse_survives_expiry() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = database(dir.path())?;
        db.execute_batch(
            "CREATE TEMP TABLE attempts(hash TEXT);
             CREATE TEMP TRIGGER count_links BEFORE INSERT ON images
             BEGIN INSERT INTO attempts VALUES(NEW.hash); END;",
        )?;
        let tx = db.transaction()?;
        let first = turn(&tx, 1)?;
        let fresh = (0..2_000)
            .map(|n| (hash(n.to_string()), Some(n.to_string().into_bytes())))
            .collect::<BTreeMap<_, _>>();
        let mut cached = fresh
            .keys()
            .map(|key| (key.clone(), None))
            .collect::<BTreeMap<_, _>>();
        attach(&tx, first, fresh, false)?;
        tx.execute("DELETE FROM attempts", [])?;
        let mut after = cached.clone();
        after.insert(hash("edit"), Some(b"edit".to_vec()));
        attach(&tx, first, after, true)?;
        let attempts: i64 = tx.query_row("SELECT count(*) FROM attempts", [], |r| r.get(0))?;
        assert_eq!(attempts, 1);

        for run in 2..=8 {
            turn(&tx, run)?;
        }
        cached.remove(&hash("0"));
        let last = turn(&tx, 9)?;
        attach(&tx, last, cached, false)?;
        retain_latest(&tx, "project", "chat")?;
        let counts: (i64, i64, i64) = tx.query_row(
            "SELECT (SELECT count(*) FROM turns), (SELECT count(*) FROM blobs),
             (SELECT count(*) FROM images WHERE turn=?)",
            [last],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(counts, (8, 1_999, 1_999));
        assert_eq!(
            tx.query_row("SELECT run FROM expired", [], |r| r.get::<_, String>(0))?,
            "1"
        );
        tx.commit()?;
        Ok(())
    }

    #[test]
    fn missing_cached_blob_rolls_back_the_entire_turn() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = database(dir.path())?;
        let tx = db.transaction()?;
        let id = turn(&tx, 1)?;
        let blobs = BTreeMap::from([
            (hash("new"), Some(b"new".to_vec())),
            (hash("missing"), None),
        ]);
        assert!(attach(&tx, id, blobs, false).is_err());
        tx.rollback()?;
        for table in ["turns", "blobs", "images"] {
            let sql = format!("SELECT count(*) FROM {table}");
            assert_eq!(db.query_row(&sql, [], |r| r.get::<_, i64>(0))?, 0);
        }
        Ok(())
    }

    #[test]
    fn targeted_cleanup_removes_legacy_orphans_and_keeps_other_deleted_threads() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let sessions = Connection::open(dir.path().join("session.sqlite"))?;
        sessions.execute_batch("CREATE TABLE threads(id TEXT PRIMARY KEY);")?;
        let mut db = database(dir.path())?;
        let tx = db.transaction()?;
        let first = turn(&tx, 1)?;
        tx.execute("UPDATE turns SET thread='other' WHERE id=?", [first])?;
        let second = turn(&tx, 2)?;
        for (id, key) in [(first, "keep"), (second, "delete")] {
            attach(
                &tx,
                id,
                BTreeMap::from([(hash(key), Some(key.as_bytes().to_vec()))]),
                false,
            )?;
        }
        // Simulate an unreferenced blob predating incremental cleanup.
        tx.execute("INSERT INTO blobs VALUES('legacy',X'00')", [])?;
        tx.commit()?;
        let target = json!({"threadId":"chat","confirmed":true});
        assert_eq!(storage(dir.path(), "purgeDeleted", &target)?["deleted"], 1);
        assert_eq!(storage(dir.path(), "purgeDeleted", &target)?["deleted"], 0);
        assert_eq!(
            storage(dir.path(), "checkpointStorage", &json!({}))?,
            json!({"count":1, "orphaned":1, "bytes":4})
        );
        assert_eq!(
            db.query_row("SELECT hash FROM blobs", [], |r| r.get::<_, String>(0))?,
            hash("keep")
        );
        Ok(())
    }
}
