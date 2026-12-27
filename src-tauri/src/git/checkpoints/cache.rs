//! Fingerprints of clean files backed by checkpoint blobs. A hit always needs
//! fresh Git eligibility and a live file stamp before the blob can be reused.
use super::*;
use std::collections::VecDeque;

mod disk;
#[cfg(test)]
mod tests;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Stamp {
    pub(super) len: usize,
    pub(super) identity: (u64, u64),
    pub(super) change: i128,
    pub(super) modified: i128,
}

// Modified time alone misses same-size writes by tools restoring timestamps.
// Read both the file ID and the filesystem's distinct change time from the
// validated open file, so replacing a path cannot associate its new metadata
// with bytes from the previous object.
#[cfg(windows)]
pub(super) fn stamp(file: &fs::File) -> Option<Stamp> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FileBasicInfo, GetFileInformationByHandle, GetFileInformationByHandleEx,
        BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_BASIC_INFO,
    };
    let mut basic = FILE_BASIC_INFO::default();
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns a live handle for both calls, and each output buffer
    // has the API's matching type and size.
    unsafe {
        if GetFileInformationByHandle(file.as_raw_handle(), &mut info) == 0
            || GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileBasicInfo,
                (&mut basic as *mut FILE_BASIC_INFO).cast(),
                size_of::<FILE_BASIC_INFO>() as u32,
            ) == 0
        {
            return None;
        }
    }
    let id = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    if id == 0
        || info.nNumberOfLinks != 1
        || basic.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || info.nFileSizeHigh != 0
        || info.nFileSizeLow as usize > MAX_FILE
        || basic.ChangeTime <= 0
    {
        return None;
    }
    Some(Stamp {
        len: info.nFileSizeLow as usize,
        identity: (info.dwVolumeSerialNumber.into(), id),
        change: basic.ChangeTime.into(),
        modified: basic.LastWriteTime.into(),
    })
}

#[cfg(unix)]
pub(super) fn stamp(file: &fs::File) -> Option<Stamp> {
    use std::os::unix::fs::MetadataExt;
    let info = file.metadata().ok()?;
    (info.nlink() == 1 && info.len() <= MAX_FILE as u64).then(|| Stamp {
        len: info.len() as usize,
        identity: (info.dev(), info.ino()),
        change: i128::from(info.ctime()) * 1_000_000_000 + i128::from(info.ctime_nsec()),
        modified: i128::from(info.mtime()) * 1_000_000_000 + i128::from(info.mtime_nsec()),
    })
}

#[cfg(not(any(unix, windows)))]
pub(super) fn stamp(_: &fs::File) -> Option<Stamp> {
    None
}

type Manifest = BTreeMap<String, (Stamp, String)>;

#[derive(Default)]
pub(super) struct Entries {
    source: Option<(i64, String)>,
    files: Manifest,
}

impl Entries {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn source_turn(&self) -> Option<i64> {
        self.source.as_ref().map(|(id, _)| *id)
    }

    pub(super) fn matches(&self, identity: &str) -> bool {
        self.source
            .as_ref()
            .is_none_or(|(_, prior)| prior == identity)
    }
}

impl std::ops::Deref for Entries {
    type Target = Manifest;
    fn deref(&self) -> &Self::Target {
        &self.files
    }
}

impl std::ops::DerefMut for Entries {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.files
    }
}

impl<'a> IntoIterator for &'a Entries {
    type Item = <&'a Manifest as IntoIterator>::Item;
    type IntoIter = <&'a Manifest as IntoIterator>::IntoIter;
    fn into_iter(self) -> Self::IntoIter {
        self.files.iter()
    }
}

struct Recent {
    root: PathBuf,
    run: String,
    entries: Entries,
}

// The checkout lock serializes captures of the same root. Move a manifest out
// while scanning so other checkouts never wait for filesystem I/O here.
static RECENT: Mutex<VecDeque<Recent>> = Mutex::new(VecDeque::new());

pub(super) fn has_cached(db: &Connection, root: &Path) -> bool {
    RECENT.lock().is_ok_and(|all| {
        all.iter()
            .any(|old| old.root == root && !old.entries.is_empty())
    }) || disk::exists(db, root)
}

pub(super) fn take(db: &Connection, root: &Path) -> Result<Entries> {
    let prior = RECENT.lock().ok().and_then(|mut all| {
        let i = all.iter().position(|old| old.root == root)?;
        all.remove(i)
    });
    if let Some(old) = prior {
        // Purging a deleted thread may also have freed its unique blobs.
        if db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM turns WHERE id=? AND root=? AND run=?)",
                params![old.entries.source_turn(), root.to_string_lossy(), old.run],
                |row| row.get::<_, bool>(0),
            )
            .unwrap_or(false)
        {
            return Ok(old.entries);
        }
    }
    // Missing schema, older builds, damage or a deleted source cost one scan.
    Ok(disk::load(db, root).unwrap_or_default())
}

pub(super) fn save(db: &Connection, id: i64, snap: &Snapshot, encoded: &str, entries: &Entries) {
    // An optional cache failure must not turn a valid checkpoint into a failure.
    let _ = disk::save(db, id, snap, encoded, entries);
}

pub(super) fn store(root: &Path, id: i64, run: &str, identity: &str, mut entries: Entries) {
    entries.source = Some((id, identity.to_owned()));
    if let Ok(mut all) = RECENT.lock() {
        all.push_back(Recent {
            root: root.into(),
            run: run.into(),
            entries,
        });
        while all.len() > 4 || all.iter().map(|e| e.entries.len()).sum::<usize>() > 50_000 {
            all.pop_front();
        }
    }
}
