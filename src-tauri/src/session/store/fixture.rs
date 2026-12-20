use super::{canonical_directory, Connection, Path, Result};
use rusqlite::params;

const FIRST: &str = "fixture-thread-0";

pub(super) fn seed(db: &mut Connection, dir: &Path) -> Result<()> {
    let tx = db.transaction()?;
    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM projects)", [], |r| {
        r.get::<_, bool>(0)
    })? {
        for i in 0..20 {
            let name = format!("Workspace {:02}", i + 1);
            let cwd = dir.join("bench-workspaces").join(&name);
            std::fs::create_dir_all(&cwd)?;
            tx.execute(
                "INSERT INTO projects(id,name,cwd,updated) VALUES(?,?,?,?)",
                params![
                    format!("fixture-project-{i}"),
                    name,
                    canonical_directory(&cwd)?,
                    1700000000000_i64 - i
                ],
            )?;
        }
        // Bulk-build FTS inside the very same transaction. Any interruption
        // rolls back both the data and the temporary trigger removal.
        tx.execute_batch("DROP TRIGGER message_insert;")?;
        // The remaining 999 threads contain 90,000 messages in total.
        tx.execute_batch(r#"
            WITH RECURSIVE ids(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM ids WHERE i<999)
            INSERT INTO threads(id,project_id,title,cwd,status,updated)
            SELECT 'fixture-thread-'||i, p.id, CASE i%5
                WHEN 0 THEN 'Investigate startup latency'
                WHEN 1 THEN 'Review the command palette'
                WHEN 2 THEN 'Add tests for offline recovery'
                WHEN 3 THEN 'Refine keyboard navigation'
                ELSE 'Check release artifacts' END || ' #' || (i+1),
                p.cwd, 'completed', 1700000000000-i
            FROM ids JOIN projects p ON p.id='fixture-project-'||(i%20);

            WITH RECURSIVE history(id,seq,n) AS (
                SELECT id,1,CASE WHEN id='fixture-thread-0' THEN 10000
                    WHEN CAST(substr(id,16) AS INTEGER)<=90 THEN 91 ELSE 90 END FROM threads
                UNION ALL SELECT id,seq+1,n FROM history WHERE seq<n
            )
            INSERT INTO messages(id,thread_id,seq,role,text,extra)
            SELECT id||'-'||seq,id,seq,CASE seq%5
                WHEN 1 THEN 'user' WHEN 3 THEN 'tool' ELSE 'assistant' END,
                CASE seq%5
                WHEN 1 THEN 'Can you check the startup trace? Compare the first frame against the saved baseline.'
                WHEN 2 THEN 'I will inspect the capture and run the focused regression tests.'
                WHEN 3 THEN 'cargo test --lib startup' || char(10) || 'test result: ok. 12 passed, 0 failed.'
                WHEN 4 THEN 'The cache now returns early for unchanged files.' || char(10,10) ||
                    '```rust' || char(10) || 'if cached { return Ok(()); }' || char(10) || '```'
                ELSE 'The **startup checks passed**. The next step is to measure a cold launch on the reference machine.' END
                || char(10,10) || 'Trace ' || seq,
                CASE seq%5 WHEN 1 THEN '{"attachments":["startup-trace.png"]}'
                    WHEN 3 THEN '{"exitCode":0,"status":"completed"}' ELSE '{}' END
            FROM history ORDER BY id,seq;
            INSERT INTO message_index(message_index) VALUES('rebuild');
        "#)?;
        tx.execute_batch(include_str!("index_insert.sql"))?;
    }
    tx.execute("UPDATE selection SET active_id=?", [FIRST])?;
    tx.commit()?;
    db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE); PRAGMA shrink_memory;")?;
    Ok(())
}
