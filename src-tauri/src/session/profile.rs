//! Zero owns the child processes' Codex state. Never change the environment
//! of the desktop process, copy sign-in tokens or reopen the shared database
//! for writing. Rollouts are the portable source for Codex's own indexes.
use super::*;
use anyhow::{ensure, Context, Result};
use rusqlite::{Connection, OpenFlags};
use std::{
    env, fs,
    io::{BufRead, BufReader, Read},
};

pub(super) fn home(dir: &Path) -> PathBuf {
    dir.join("codex")
}

pub(super) fn configure(command: &mut tokio::process::Command, dir: &Path) -> R<()> {
    let dest = home(dir);
    let old = env::var_os("CODEX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("USERPROFILE").map(|v| PathBuf::from(v).join(".codex")));
    initialize(dir, old.as_deref())
        .map_err(|e| format!("Could not prepare Zero's private Codex profile. {e:#}"))?;
    command
        .env("CODEX_HOME", &dest)
        .env("CODEX_SQLITE_HOME", &dest)
        .args(["-c", &format!("sqlite_home={}", json!(dest))])
        .args(["-c", &format!("log_dir={}", json!(dest.join("log")))]);
    Ok(())
}

fn initialize(dir: &Path, old: Option<&Path>) -> Result<()> {
    let dest = home(dir);
    let marker = dest.join(".zero-import-v1");
    fs::create_dir_all(&dest)?;
    let private = dest.canonicalize()?;
    ensure!(
        private == dir.canonicalize()?.join("codex"),
        "Unexpected profile directory."
    );
    if marker.is_file() {
        return Ok(());
    }
    if let Some(old) = old.filter(|d| d.is_dir()) {
        let source = old.canonicalize()?;
        ensure!(
            source != private,
            "Choose a separate shared Codex directory."
        );
        // Keep settings, sandbox choice and local instructions. Never copy
        // auth.json, remote enrollments, caches or the shared state database.
        for name in ["config.toml", "AGENTS.md", "AGENTS.override.md"] {
            let file = source.join(name);
            if file.is_file() {
                ensure!(
                    file.canonicalize()? == file,
                    "Unexpected Codex configuration path."
                );
                copy_once(&file, &private.join(name), None)?;
            }
        }
        let rules = source.join("rules");
        if rules.is_dir() {
            let output = private.join("rules");
            fs::create_dir_all(&output)?;
            ensure!(
                output.canonicalize()? == output,
                "Unexpected rules directory."
            );
            for file in fs::read_dir(&rules)? {
                let file = file?;
                if file.path().extension().is_some_and(|ext| ext == "rules") {
                    ensure!(
                        file.path().canonicalize()? == file.path(),
                        "Unexpected rule path."
                    );
                    copy_once(&file.path(), &output.join(file.file_name()), None)?;
                }
            }
        }
        let sessions = dir.join("session.sqlite");
        let state = source.join("state_5.sqlite");
        if sessions.is_file() && state.is_file() {
            import(&sessions, &source, &state, &private)?;
        }
    }
    // Publish last so an interrupted first launch can resume, without
    // replacing a file the private server has already written.
    fs::write(marker, b"1")?;
    Ok(())
}

fn import(sessions: &Path, source: &Path, state: &Path, dest: &Path) -> Result<()> {
    let open = |p: &Path| Connection::open_with_flags(p, OpenFlags::SQLITE_OPEN_READ_ONLY);
    let local = open(sessions)?;
    let mut ids = local.prepare("SELECT native_id FROM threads WHERE native_id IS NOT NULL")?;
    let shared = open(state)?;
    let mut trees = shared.prepare(
        "WITH RECURSIVE owned(id) AS (
            SELECT ?1 UNION SELECT e.child_thread_id FROM thread_spawn_edges e JOIN owned o ON e.parent_thread_id=o.id
        ) SELECT t.id,t.rollout_path FROM threads t JOIN owned o ON o.id=t.id")?;
    let mut paths = HashMap::new();
    for id in ids.query_map([], |r| r.get::<_, String>(0))? {
        for row in trees.query_map([id?], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })? {
            let (id, path) = row?;
            paths.insert(id, PathBuf::from(path));
        }
    }
    for (id, path) in paths {
        if !path.try_exists()? {
            continue;
        }
        let path = path.canonicalize()?;
        let Some(relative) = path
            .strip_prefix(source.join("sessions"))
            .ok()
            .or_else(|| path.strip_prefix(source.join("archived_sessions")).ok())
        else {
            continue;
        };
        let file = relative.file_name().context("Invalid session file.")?;
        ensure!(
            uuid::Uuid::parse_str(&id).is_ok()
                && file.to_string_lossy().ends_with(&format!("-{id}.jsonl")),
            "Mismatched Codex session filename."
        );
        let target = dest.join("sessions").join(relative);
        let parent = target.parent().context("Invalid session directory.")?;
        fs::create_dir_all(parent)?;
        ensure!(
            parent.canonicalize()? == parent,
            "Unexpected session directory."
        );
        copy_once(&path, &target, Some(&id))?;
    }
    Ok(())
}

fn copy_once(source: &Path, target: &Path, id: Option<&str>) -> Result<()> {
    if target.try_exists()? {
        return Ok(());
    }
    let mut input = fs::File::open(source)?;
    let before = input.metadata()?;
    if let Some(id) = id {
        use std::io::Seek;
        let mut first = String::new();
        BufReader::new((&mut input).take(8 * 1024 * 1024)).read_line(&mut first)?;
        let header: Value = serde_json::from_str(&first)?;
        ensure!(
            header["type"] == "session_meta" && header["payload"]["id"] == id,
            "Mismatched Codex session header."
        );
        input.rewind()?;
    }
    let mut out = tempfile::NamedTempFile::new_in(target.parent().unwrap())?;
    let bytes = std::io::copy(&mut input, &mut out)?;
    ensure!(
        bytes == before.len() && input.metadata()?.modified()? == before.modified()?,
        "Session changed during import. Wait for it to finish and reconnect."
    );
    out.as_file().sync_all()?;
    out.persist_noclobber(target)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_only_bound_rollouts_and_descendants_once() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let old = dir.join("shared");
        fs::create_dir_all(old.join("sessions"))?;
        fs::write(old.join("config.toml"), "model='example'")?;
        fs::write(old.join("auth.json"), "dummy")?;
        fs::create_dir(old.join("rules"))?;
        fs::write(old.join("rules/default.rules"), "example")?;
        let local = Connection::open(dir.join("session.sqlite"))?;
        local.execute("CREATE TABLE threads(native_id TEXT)", [])?;
        let db = Connection::open(old.join("state_5.sqlite"))?;
        db.execute_batch("CREATE TABLE threads(id TEXT,rollout_path TEXT);CREATE TABLE thread_spawn_edges(parent_thread_id TEXT,child_thread_id TEXT);")?;
        let (parent, child, other) = (uid(), uid(), uid());
        local.execute("INSERT INTO threads VALUES(?)", [&parent])?;
        db.execute(
            "INSERT INTO thread_spawn_edges VALUES(?,?)",
            [&parent, &child],
        )?;
        let name = |id: &str| format!("sessions/rollout-test-{id}.jsonl");
        for id in [&parent, &child, &other] {
            let path = old.join(name(id));
            fs::write(
                &path,
                json!({"type":"session_meta","payload":{"id":id}}).to_string(),
            )?;
            db.execute(
                "INSERT INTO threads VALUES(?,?)",
                params![id, path.to_str()],
            )?;
        }
        initialize(dir, Some(&old))?;
        let dest = home(dir);
        assert!(dest.join(name(&child)).is_file());
        assert!(!dest.join(name(&other)).exists());
        assert!(!dest.join("auth.json").exists() && !dest.join("state_5.sqlite").exists());
        assert!(dest.join("config.toml").is_file());
        assert!(dest.join("rules/default.rules").is_file());
        fs::write(dest.join(name(&parent)), "local")?;
        fs::write(old.join(name(&parent)), "changed")?;
        initialize(dir, Some(&old))?;
        assert_eq!(fs::read_to_string(dest.join(name(&parent)))?, "local");
        assert_eq!(fs::read_to_string(old.join(name(&parent)))?, "changed");
        Ok(())
    }
}
