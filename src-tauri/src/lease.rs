//! Allow parallel conversations. Keep destructive Git operations and updates exclusive.
use std::{
    path::{Path, PathBuf},
    sync::Mutex,
};
static WORK: Mutex<Vec<(PathBuf, bool)>> = Mutex::new(Vec::new());

#[derive(Debug)]
pub struct Lease {
    root: PathBuf,
    exclusive: bool,
}

fn checkout(cwd: &Path) -> Result<PathBuf, String> {
    let dir = cwd.canonicalize().map_err(|_| "Workspace unavailable.")?;
    if !dir.is_dir() {
        return Err("Choose a directory.".into());
    }
    let root = dir
        .ancestors()
        .find(|p| p.join(".git").exists())
        .unwrap_or(&dir);
    #[cfg(windows)]
    return Ok(PathBuf::from(root.to_string_lossy().to_lowercase()));
    #[cfg(not(windows))]
    Ok(root.to_owned())
}
fn start(cwd: &Path, exclusive: bool) -> Result<Lease, String> {
    let root = checkout(cwd)?;
    let mut work = WORK.lock().map_err(|_| "Workspace unavailable.")?;
    if work.iter().any(|(path, writing)| {
        (*writing || exclusive) && (path.starts_with(&root) || root.starts_with(path))
    }) {
        return Err("This workspace is busy. Wait for active work to finish.".into());
    }
    work.push((root.clone(), exclusive));
    Ok(Lease { root, exclusive })
}
pub fn acquire(cwd: &Path) -> Result<Lease, String> {
    start(cwd, true)
}
pub fn interactive(cwd: &Path) -> Result<Lease, String> {
    start(cwd, false)
}
impl Drop for Lease {
    fn drop(&mut self) {
        let mut work = WORK.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = work
            .iter()
            .position(|(p, x)| p == &self.root && *x == self.exclusive)
        {
            work.swap_remove(i);
        }
    }
}
pub fn freeze_for_update() -> Result<impl Drop, String> {
    let work = WORK.lock().map_err(|_| "Workspace unavailable.")?;
    if !work.is_empty() {
        return Err("Work in progress.".into());
    }
    Ok(work)
}
pub fn active() -> bool {
    WORK.lock().map_or(true, |w| !w.is_empty())
}
