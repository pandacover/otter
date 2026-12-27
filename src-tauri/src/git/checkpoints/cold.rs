//! Cold snapshots in ordinary Git for Windows checkouts. Materialize clean
//! stage-zero files from Git's object database in one batch. Dirty paths,
//! unknown transformations and ambiguous index stats stay on the live reader.
use super::*;

struct Candidate {
    path: String,
    oid: String,
    stamp: cache::Stamp,
}

fn batch(root: &Path, args: &[&str], input: Vec<u8>, limit: usize) -> Option<Vec<u8>> {
    let mut cmd = program("git", root);
    cmd.env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", "1");
    Some(
        run_bytes(cmd, "git", args, false, Some(input), limit)
            .ok()?
            .0,
    )
}

fn attributes(root: &Path, candidates: &[Candidate]) -> Option<Paths> {
    let mut input = Vec::new();
    for item in candidates {
        input.extend_from_slice(item.path.as_bytes());
        input.push(0);
    }
    let out = batch(
        root,
        &["check-attr", "-z", "--stdin", "--all"],
        input,
        MAX_OUTPUT,
    )?;
    let mut attrs = std::str::from_utf8(&out).ok()?.split_terminator('\0');
    let mut transformed = Paths::new();
    while let Some(name) = attrs.next() {
        let attr = attrs.next()?;
        let _value = attrs.next()?;
        if matches!(attr, "filter" | "ident" | "working-tree-encoding") {
            transformed.insert(name.to_owned());
        }
    }
    Some(transformed)
}

fn materialize(root: &Path, candidates: &[Candidate]) -> Option<Vec<u8>> {
    let mut input = Vec::new();
    for item in candidates {
        input.extend_from_slice(item.oid.as_bytes());
        input.push(b'\n');
    }
    batch(
        root,
        &["cat-file", "--batch", "--buffer"],
        input,
        BUDGET + MAX_OUTPUT,
    )
}

pub(super) fn prepare(root: &Path, state: &State, clean: &[String]) -> Option<warm::Prefetch> {
    // Two Git process launches are not worth it for tiny checkouts.
    if clean.len() < 64
        || state.changes.iter().any(|change| {
            change
                .path
                .rsplit('/')
                .next()
                .is_some_and(|s| s.eq_ignore_ascii_case(".gitattributes"))
        })
    {
        return None;
    }
    let mut remaining = BUDGET;
    let mut candidates = Vec::new();
    let mut parents = BTreeMap::new();
    use std::os::windows::fs::MetadataExt;
    let index_time = i128::from(
        root.join(".git/index")
            .symlink_metadata()
            .ok()?
            .last_write_time(),
    );
    let index = native::cold_index(root, state, |name, oid, stat, flags| {
        if remaining == 0
            || flags & 0x8000 != 0
            || !files::valid_path(name)
            || sensitive(name)
            || clean.binary_search_by(|p| p.as_str().cmp(name)).is_err()
        {
            return;
        }
        if let Some((parent, _)) = name.rsplit_once('/') {
            if !*parents
                .entry(parent.to_owned())
                .or_insert_with(|| files::resolve(root, parent).is_ok())
            {
                return;
            }
        }
        let Some(stamp) = watch::indexed_stamp(&root.join(name), stat) else {
            return;
        };
        // Entries as recent as the index can still be racily clean.
        if stamp.modified >= index_time || stamp.len > MAX_FILE || stamp.len > remaining {
            return;
        }
        remaining -= stamp.len;
        candidates.push(Candidate {
            path: name.into(),
            oid: oid.into(),
            stamp,
        });
    })?;
    if candidates.len() < 64 {
        return None;
    }
    let (transformed, out) = std::thread::scope(|scope| {
        let attrs = scope.spawn(|| attributes(root, &candidates));
        let data = materialize(root, &candidates);
        Some((attrs.join().ok()??, data?))
    })?;
    let mut rest = out.as_slice();
    let mut result = warm::Prefetch::default();
    for Candidate { path, oid, stamp } in candidates {
        let end = rest.iter().position(|&b| b == b'\n')?;
        let header = std::str::from_utf8(&rest[..end]).ok()?;
        let len = header
            .strip_prefix(&oid)?
            .strip_prefix(" blob ")?
            .parse::<usize>()
            .ok()?;
        rest = &rest[end + 1..];
        let data = rest.get(..len)?;
        rest = rest[len..].strip_prefix(b"\n")?;
        // CRLF normalization changes byte length. Other conversions can
        // preserve length so exclude them regardless of object size.
        if len != stamp.len
            || transformed.contains(&path)
            || files::binary(data)
            || scan::SECRET.is_match(data)
        {
            continue;
        }
        result.stamps.insert(path.clone(), (stamp, hash(data)));
        result.bytes.insert(path, data.to_vec());
    }
    // The stage digest ignores flags and cached file stats. Reject concurrent
    // changes to those fields even if Git still reports the same object IDs.
    (rest.is_empty() && native::same_index(root, &index)).then_some(result)
}
