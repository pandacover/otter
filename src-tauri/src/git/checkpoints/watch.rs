//! Synchronous change detection for cached clean paths. Directory enumeration
//! can show stale times while a writer still has the file open. Query the file
//! itself by name instead, without opening it for data or retaining watchers.
use super::cache;
use std::{collections::HashSet, path::Path};

#[cfg(all(test, windows))]
#[test]
fn by_name_hits_clean_files_and_rejects_live_edits_and_aliases() -> anyhow::Result<()> {
    use std::{fs, io::Write};
    if native::query().is_none() {
        return Ok(());
    }
    let tmp = tempfile::tempdir()?;
    let root = crate::git::canonical(tmp.path())?;
    fs::create_dir(root.join("src"))?;
    let mut prior = cache::Entries::new();
    for n in 0..40 {
        let name = format!("src/file{n}");
        let path = root.join(&name);
        fs::write(&path, b"a")?;
        prior.insert(
            name,
            (
                cache::stamp(&fs::File::open(&path)?).unwrap(),
                String::new(),
            ),
        );
    }
    assert_eq!(unchanged(&root, &prior).len(), prior.len());
    std::thread::sleep(std::time::Duration::from_millis(30));
    let mut writer = fs::OpenOptions::new()
        .write(true)
        .open(root.join("src/file0"))?;
    writer.write_all(b"b")?;
    writer.flush()?;
    fs::hard_link(root.join("src/file1"), root.join("alias"))?;
    fs::remove_file(root.join("src/file2"))?;
    let hits = unchanged(&root, &prior);
    for n in 0..40 {
        assert_eq!(hits.contains(&format!("src/file{n}")), n >= 3);
    }
    Ok(())
}

#[cfg(not(windows))]
pub(super) fn unchanged(_root: &Path, _prior: &cache::Entries) -> HashSet<String> {
    HashSet::new()
}

#[cfg(windows)]
pub(super) fn unchanged(root: &Path, prior: &cache::Entries) -> HashSet<String> {
    use super::{files, scan};
    use std::collections::HashMap;
    let Some(query) = native::query() else {
        return HashSet::new();
    };
    if prior.is_empty() || !native::directory(root) {
        return HashSet::new();
    }

    // Only keys from successful open_regular calls can enter the manifest.
    // Resolve each distinct parent again to reject new links or junctions.
    let mut parents = HashMap::new();
    let mut candidates = Vec::with_capacity(prior.len());
    for (name, (stamp, _)) in prior {
        if let Some((parent, _)) = name.rsplit_once('/') {
            let valid = parents.entry(parent).or_insert_with(|| {
                files::resolve(root, parent).is_ok_and(|p| native::directory(&p))
            });
            if !*valid {
                continue;
            }
        }
        candidates.push((name, stamp, false));
    }
    let inspect = |batch: &mut [(&String, &cache::Stamp, bool)]| {
        for (name, stamp, hit) in batch {
            *hit = native::matches(query, &root.join(name.as_str()), stamp);
        }
    };
    if let Some(pool) = scan::READERS.as_ref().filter(|_| candidates.len() >= 32) {
        pool.scope(|scope| {
            for batch in candidates.chunks_mut(16) {
                scope.spawn(move |_| inspect(batch));
            }
        });
    } else {
        inspect(&mut candidates);
    }
    candidates
        .into_iter()
        .filter_map(|(name, _, hit)| hit.then(|| name.clone()))
        .collect()
}

#[cfg(windows)]
mod native {
    use super::{cache::Stamp, Path};
    use std::{
        os::windows::{ffi::OsStrExt, fs::MetadataExt},
        sync::LazyLock,
    };
    use windows_sys::{
        core::w,
        Win32::{
            Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT},
            System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
        },
    };

    // Windows SDK winnt.h FILE_STAT_BASIC_INFORMATION. This API is absent
    // from windows-sys 0.61. Resolve it at runtime so older Windows releases
    // keep using the existing open-handle checks.
    #[repr(C)]
    #[derive(Default)]
    struct Stat {
        id: u64,
        created: i64,
        accessed: i64,
        modified: i64,
        changed: i64,
        allocation: i64,
        len: i64,
        attributes: u32,
        reparse_tag: u32,
        links: u32,
        device_type: u32,
        device_flags: u32,
        reserved: u32,
        volume: u64,
        id128: [u8; 16],
    }
    pub(super) type Query =
        unsafe extern "system" fn(*const u16, i32, *mut std::ffi::c_void, u32) -> i32;
    pub(super) fn query() -> Option<Query> {
        // SAFETY: kernel32 stays loaded for process lifetime. The named
        // function's signature matches GetFileInformationByName in WinBase.h.
        static QUERY: LazyLock<Option<Query>> = LazyLock::new(|| unsafe {
            let kernel = GetModuleHandleW(w!("kernel32.dll"));
            if kernel.is_null() {
                return None;
            }
            let address = GetProcAddress(kernel, c"GetFileInformationByName".as_ptr().cast())?;
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                Query,
            >(address))
        });
        *QUERY
    }

    pub(super) fn directory(path: &Path) -> bool {
        path.symlink_metadata()
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
    }

    pub(super) fn matches(query: Query, path: &Path, stamp: &Stamp) -> bool {
        read(query, path).is_some_and(|(_, current)| *stamp == current)
    }

    pub(super) fn read(query: Query, path: &Path) -> Option<(i128, Stamp)> {
        const FILE_STAT_BASIC_BY_NAME_INFO: i32 = 3;
        let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut stat = Stat::default();
        // SAFETY: the UTF-16 path is nul-terminated and the given writable
        // buffer is exactly the declared information class's size.
        let ok = unsafe {
            query(
                wide.as_ptr(),
                FILE_STAT_BASIC_BY_NAME_INFO,
                (&mut stat as *mut Stat).cast(),
                size_of::<Stat>() as u32,
            )
        };
        if ok == 0
            || stat.attributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT) != 0
            || stat.reparse_tag != 0
            || stat.links != 1
            || stat.id == 0
            || stat.changed <= 0
        {
            return None;
        }
        Some((
            stat.created.into(),
            Stamp {
                identity: (u64::from(stat.volume as u32), stat.id),
                change: stat.changed.into(),
                modified: stat.modified.into(),
                len: usize::try_from(stat.len).ok()?,
            },
        ))
    }
}

/// Git for Windows records creation and last-write times in the v2 index.
/// A different NTFS change time can indicate an edit with restored mtime.
#[cfg(windows)]
pub(super) fn indexed_stamp(path: &Path, stat: &[u8]) -> Option<cache::Stamp> {
    fn time(raw: &[u8]) -> Option<i128> {
        let secs = u32::from_be_bytes(raw[..4].try_into().ok()?);
        let nanos = u32::from_be_bytes(raw[4..8].try_into().ok()?);
        if nanos >= 1_000_000_000 || nanos % 100 != 0 {
            return None;
        }
        Some((i128::from(secs) + 11_644_473_600) * 10_000_000 + i128::from(nanos) / 100)
    }
    let (created, stamp) = native::read(native::query()?, path)?;
    let len = u32::from_be_bytes(stat[36..40].try_into().ok()?) as usize;
    (len == stamp.len
        && stamp.change == stamp.modified
        && created == time(stat)?
        && stamp.modified == time(&stat[8..])?)
    .then_some(stamp)
}

#[cfg(all(test, windows))]
pub(super) fn available() -> bool {
    native::query().is_some()
}
