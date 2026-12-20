//! Exclusive writer reservations shared by interactive turns and scheduled jobs.
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};
static WRITERS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

#[derive(Debug)]
pub struct Lease(PathBuf);

fn identity(cwd: &Path) -> Result<PathBuf, String> {
    let resolved = cwd
        .canonicalize()
        .map_err(|_| "This workspace is missing or inaccessible.")?;
    if !resolved.is_dir() {
        return Err("Choose a directory.".into());
    }
    let root = resolved
        .ancestors()
        .find(|p| p.join(".git").exists())
        .unwrap_or(&resolved);
    Ok(PathBuf::from(root.to_string_lossy().to_lowercase()))
}
pub fn acquire(cwd: &Path) -> Result<Lease, String> {
    let key = identity(cwd)?;
    let mut writers = WRITERS
        .lock()
        .map_err(|_| "Workspace reservation unavailable.")?;
    if writers
        .iter()
        .any(|p| key.starts_with(p) || p.starts_with(&key))
    {
        return Err(
            "Another task is changing this workspace. Wait for it or choose a separate worktree."
                .into(),
        );
    }
    writers.push(key.clone());
    Ok(Lease(key))
}
impl Drop for Lease {
    fn drop(&mut self) {
        WRITERS
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|k| k != &self.0);
    }
}
/// Hold through the final installer handoff. New writers cannot race restart.
pub fn freeze_for_update() -> Result<impl Drop, String> {
    let writers = WRITERS
        .lock()
        .map_err(|_| "Workspace reservation unavailable.")?;
    if !writers.is_empty() {
        return Err("A workspace operation started. Retry after it finishes.".into());
    }
    Ok(writers)
}
pub fn active() -> bool {
    WRITERS.lock().map(|v| !v.is_empty()).unwrap_or(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overlapping_checkouts_share_one_writer() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path();
        for folder in [".git", "a", "b"] {
            std::fs::create_dir(path.join(folder)).unwrap();
        }
        let lock = acquire(&path.join("a")).unwrap();
        assert!(acquire(&path.join("b")).is_err());
        let other = tempfile::tempdir().unwrap();
        let _independent = acquire(other.path()).unwrap();
        drop(lock);
        assert!(acquire(&path.join("b")).is_ok());
    }
}
