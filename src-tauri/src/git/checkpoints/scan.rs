use super::{files, hash, sensitive};
use std::{fs::File, path::Path, sync::LazyLock};

// Share a bounded set of I/O workers across batches and concurrent checkouts.
// A cold 2,000-file scan used to create over 400 short-lived threads.
pub(super) static READERS: LazyLock<Option<rayon_core::ThreadPool>> = LazyLock::new(|| {
    rayon_core::ThreadPoolBuilder::new()
        .num_threads(12)
        .thread_name(|n| format!("zero-file-{n}"))
        .build()
        .ok()
});

pub(super) static SECRET: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(
        r"(?i)-----BEGIN [A-Z ]*PRIVATE KEY-----|(?:gh[pousr]_|sk-)[a-z0-9_-]{20,}|AKIA[A-Z0-9]{16}|(?:password|api[_-]?key|secret|token)\s*[:=]\s*\S{8,}",
    )
    .expect("valid credential pattern")
});

pub(super) enum Inspection {
    Data(String, Vec<u8>),
    Reuse(String, usize),
    Skip(&'static str),
}

fn read(
    root: &Path,
    name: &str,
    lookup: &impl Fn(&str, &File) -> Option<Inspection>,
) -> Inspection {
    const UNREADABLE: Inspection = Inspection::Skip("Missing, linked, oversized or unreadable");
    if sensitive(name) {
        return Inspection::Skip("Sensitive path");
    }
    let Ok((file, size)) = files::open_regular(root, name) else {
        return UNREADABLE;
    };
    if let Some(reused) = lookup(name, &file) {
        return reused;
    }
    match files::read_opened(file, size) {
        Ok(data) if SECRET.is_match(&data) => Inspection::Skip("Potential credential"),
        Ok(data) if files::binary(&data) => Inspection::Skip("Binary"),
        Ok(data) => Inspection::Data(hash(&data), data),
        Err(_) => UNREADABLE,
    }
}

// Only inspect one bounded batch at a time. Each file owns its original slot
// so the caller always applies the capture budget and deduplication in order.
pub(super) fn inspect(
    root: &Path,
    names: &[&str],
    lookup: impl Fn(&str, &File) -> Option<Inspection> + Sync,
) -> Vec<Inspection> {
    let Some(pool) = (names.len() >= 4).then(|| READERS.as_ref()).flatten() else {
        return names.iter().map(|name| read(root, name, &lookup)).collect();
    };
    let mut results: Vec<_> = names
        .iter()
        .map(|_| Inspection::Skip("Unreadable"))
        .collect();
    let lookup = &lookup;
    pool.scope(|scope| {
        for (name, slot) in names.iter().zip(&mut results) {
            scope.spawn(move |_| *slot = read(root, name, lookup));
        }
    });
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{canonical, MAX_FILE};
    use std::fs;

    #[test]
    fn only_checked_regular_files_reach_reuse_lookup() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = canonical(tmp.path())?;
        fs::write(root.join("a"), b"abc")?;
        fs::write(root.join(".env"), b"abc")?;
        fs::write(root.join("large"), vec![b'x'; MAX_FILE + 1])?;
        let output = inspect(&root, &["a", ".env", "../a", "large"], |name, file| {
            assert_eq!(name, "a");
            assert_eq!(file.metadata().unwrap().len(), 3);
            Some(Inspection::Reuse(hash(b"abc"), 3))
        });
        assert!(matches!(&output[0], Inspection::Reuse(key, 3) if *key == hash(b"abc")));
        assert!(output[1..]
            .iter()
            .all(|row| matches!(row, Inspection::Skip(_))));
        Ok(())
    }

    #[test]
    fn parallel_inspection_preserves_order_and_exclusions() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = canonical(tmp.path())?;
        fs::write(root.join("first"), vec![b'x'; MAX_FILE])?;
        fs::write(root.join("second"), b"ok")?;
        fs::write(root.join("binary"), [0])?;
        fs::write(root.join("config"), "token = hidden123")?;
        fs::write(root.join("big"), vec![b'x'; MAX_FILE + 1])?;
        let names = [
            "first",
            "second",
            ".env",
            "config",
            "binary",
            "big",
            "missing",
            "../outside",
            ".git/config",
            "second",
        ];
        let output = inspect(&root, &names, |_, _| None);
        assert_eq!(output.len(), names.len());
        for (i, result) in output.into_iter().enumerate() {
            match (i, result) {
                (0, Inspection::Data(key, bytes)) => {
                    assert_eq!(bytes.len(), MAX_FILE);
                    assert_eq!(key, hash(&bytes));
                }
                (1 | 9, Inspection::Data(key, bytes)) => {
                    assert_eq!(bytes, b"ok");
                    assert_eq!(key, hash(b"ok"));
                }
                (2, Inspection::Skip("Sensitive path"))
                | (3, Inspection::Skip("Potential credential"))
                | (4, Inspection::Skip("Binary"))
                | (5..=8, Inspection::Skip("Missing, linked, oversized or unreadable")) => {}
                _ => panic!("unexpected inspection result for {}", names[i]),
            }
        }
        Ok(())
    }
}
