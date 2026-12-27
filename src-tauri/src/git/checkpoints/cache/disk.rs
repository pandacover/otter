//! One optional manifest per checkout. Each slot corresponds to a file in the
//! stable after-snapshot's sorted map. No file names, contents or extra blob
//! references survive deletion of that turn.
use super::*;

// Bump the format when eligibility, secret detection or stamp semantics change.
pub(super) const VERSION: &str = concat!("1/", env!("CARGO_PKG_VERSION"));

pub(super) fn exists(db: &Connection, root: &Path) -> bool {
    db.query_row(
        "SELECT 1 FROM checkpoint_cache WHERE root=? AND version=?",
        params![root.to_string_lossy(), VERSION],
        |_| Ok(true),
    )
    .unwrap_or(false)
}

fn checksum(encoded: &str, slots: &[u8]) -> Vec<u8> {
    Sha256::new()
        .chain_update(encoded)
        .chain_update([0])
        .chain_update(slots)
        .finalize()
        .to_vec()
}

pub(super) fn save(
    db: &Connection,
    id: i64,
    snap: &Snapshot,
    encoded: &str,
    entries: &Entries,
) -> Result<()> {
    if snap.unstable || entries.is_empty() || encoded.len() > MAX_OUTPUT * 2 {
        return Ok(());
    }
    let ordered: Vec<_> = snap
        .files
        .keys()
        .map(|name| entries.get(name).map(|(stamp, _)| stamp))
        .collect();
    let slots = serde_json::to_vec(&ordered)?;
    if slots.len() > MAX_OUTPUT {
        return Ok(());
    }
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS checkpoint_cache (
            root TEXT PRIMARY KEY, turn INTEGER NOT NULL REFERENCES turns(id) ON DELETE CASCADE,
            version TEXT NOT NULL, slots BLOB NOT NULL, checksum BLOB NOT NULL
        );",
    )?;
    db.execute(
        "INSERT OR REPLACE INTO checkpoint_cache (root,turn,version,slots,checksum) VALUES (?,?,?,?,?)",
        params![snap.state.root.to_string_lossy(), id, VERSION, slots, checksum(encoded, &slots)],
    )?;
    Ok(())
}

pub(super) fn load(db: &Connection, root: &Path) -> Result<Entries> {
    let (id, encoded, slots, digest): (i64, String, Vec<u8>, Vec<u8>) = db.query_row(
        "SELECT t.id,t.after,c.slots,c.checksum
         FROM checkpoint_cache c JOIN turns t ON t.id=c.turn AND t.root=c.root
         WHERE c.root=? AND c.version=? AND length(c.slots)<=?
         AND length(CAST(t.after AS BLOB))<=? AND length(c.checksum)=32",
        params![
            root.to_string_lossy(),
            VERSION,
            MAX_OUTPUT as i64,
            MAX_OUTPUT as i64 * 2
        ],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    ensure!(
        checksum(&encoded, &slots) == digest,
        "Damaged checkpoint cache"
    );
    let snap: Snapshot = serde_json::from_str(&encoded)?;
    ensure!(
        snap.state.root == root && !snap.unstable && snap.files.len() <= 50_000,
        "Invalid cache source"
    );
    let stamps: Vec<Option<Stamp>> = serde_json::from_slice(&slots)?;
    ensure!(
        stamps.len() == snap.files.len(),
        "Incomplete checkpoint cache"
    );

    // Only a real, still-linked blob can be reused. SQLite can obtain a BLOB's
    // length without loading its contents into this process.
    let mut stmt = db.prepare(
        "SELECT i.hash,length(b.data) FROM images i JOIN blobs b ON i.hash=b.hash WHERE i.turn=?",
    )?;
    let linked = stmt
        .query_map([id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<rusqlite::Result<BTreeMap<_, _>>>()?;
    let mut entries = Entries {
        source: Some((id, snap.state.identity)),
        files: Manifest::new(),
    };
    for ((name, key), stamp) in snap.files.into_iter().zip(stamps) {
        let Some(stamp) = stamp else { continue };
        if stamp.identity.1 != 0
            && stamp.change > 0
            && stamp.modified > 0
            && stamp.len <= MAX_FILE
            && key.len() == 64
            && key.bytes().all(|b| b.is_ascii_hexdigit())
            && linked.get(&key) == Some(&(stamp.len as i64))
            && files::valid_path(&name)
            && !sensitive(&name)
        {
            entries.insert(name, (stamp, key));
        }
    }
    Ok(entries)
}
