//! A single Git status supplies HEAD, branch and changes for ordinary
//! checkouts. Git still enforces ownership and applies its own status rules.
//! Unsupported shapes fall back to the full set of Git queries.
use super::*;

/// Porcelain omits the worktree path. Only accept the shortcut when Git's
/// setup diagnostics independently confirm this exact root and metadata
/// directory. No paths from diagnostics are opened. Missing or changed
/// diagnostic formats merely disable the optimization.
fn ordinary_setup(root: &Path, trace: &[u8]) -> Option<()> {
    let raw = std::str::from_utf8(trace).ok()?;
    let mut fields = raw
        .lines()
        .filter_map(|l| l.split_once(" setup: ").map(|(_, v)| v));
    let path = root.to_str()?;
    #[cfg(windows)]
    let path = path.replace('\\', "/");
    for expected in [
        "git_dir: .git",
        "git_common_dir: .git",
        &format!("worktree: {path}"),
        &format!("cwd: {path}"),
        "prefix: (null)",
    ] {
        if fields.next()? != expected {
            return None;
        }
    }
    Some(())
}

fn small_file(path: &Path, max: usize) -> Option<Vec<u8>> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > max as u64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    fs::File::open(path)
        .ok()?
        .take(max as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() <= max).then_some(bytes)
}

pub(super) fn read(root: &Path) -> Option<(State, String)> {
    let meta = root.join(".git");
    if !meta.symlink_metadata().ok()?.is_dir() || canonical(&meta).ok()? != meta {
        return None;
    }
    let index = small_file(&meta.join("index"), MAX_OUTPUT)?;
    if !index.starts_with(b"DIRC\0\0\0\x02") {
        return None;
    }
    let (status, trace) = run_output(
        root,
        "git",
        &[
            "status",
            "--porcelain=v2",
            "--branch",
            "--no-ahead-behind",
            "-z",
            "--untracked-files=all",
            "--renames",
        ],
        false,
        true,
    )
    .ok()?;
    ordinary_setup(root, &trace)?;
    let mut records = status.split_terminator('\0');
    let head = records.next()?.strip_prefix("# branch.oid ")?;
    let branch = records.next()?.strip_prefix("# branch.head ")?;
    if !matches!(head.len(), 40 | 64) || !head.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let sym = small_file(&meta.join("HEAD"), 4096)?;
    if sym != format!("ref: refs/heads/{branch}\n").as_bytes() {
        return None;
    }
    let mut changes = Vec::new();
    for record in records {
        if record.starts_with("# ") {
            continue;
        }
        let (path, staged, unstaged) = if let Some(path) = record.strip_prefix("? ") {
            (path, "", "?")
        } else {
            // Porcelain v2 record "1 XY sub mH mI mW hH hI path".
            // Leave renames, conflicts and submodule translation to v1.
            let mut parts = record.strip_prefix("1 ")?.splitn(8, ' ');
            let xy = parts.next()?;
            if parts.next()? != "N..."
                || xy.len() != 2
                || !xy.bytes().all(|c| b".MADT".contains(&c))
            {
                return None;
            }
            (
                parts.nth(5)?,
                xy[..1].trim_matches('.'),
                xy[1..].trim_matches('.'),
            )
        };
        changes.push(Change {
            path: path.into(),
            from: None,
            staged: staged.into(),
            unstaged: unstaged.into(),
        });
    }
    let entries = stage(&index, head.len() / 2, |_, _, _, _| {})?;
    // Reopen by path to detect Git's atomic index replacement.
    if index != small_file(&meta.join("index"), MAX_OUTPUT)? {
        return None;
    }
    Some((
        State {
            root: root.into(),
            identity: repository_identity(root, &meta).ok()?,
            head: head.into(),
            branch: branch.into(),
            index: hash(&entries),
            changes,
        },
        entries,
    ))
}

/// Reproduce the precise byte sequence of git ls-files --stage -z for
/// regular stage-zero Git index v2 entries only. See gitformat-index(5).
fn stage(
    index: &[u8],
    oid_bytes: usize,
    mut entry: impl FnMut(&str, &str, &[u8], u16),
) -> Option<String> {
    let data = index.get(..index.len().checked_sub(oid_bytes)?)?;
    let count = u32::from_be_bytes(data.get(8..12)?.try_into().ok()?);
    if count > 50_000 {
        return None;
    }
    let mut rest = data.get(12..)?;
    let mut out = String::with_capacity(data.len());
    for _ in 0..count {
        let mode = u32::from_be_bytes(rest.get(24..28)?.try_into().ok()?);
        let mode = match mode {
            0o100644 => "100644 ",
            0o100755 => "100755 ",
            _ => return None,
        };
        let oid = rest.get(40..40 + oid_bytes)?;
        let flags_at = 40 + oid_bytes;
        let flags = u16::from_be_bytes(rest.get(flags_at..flags_at + 2)?.try_into().ok()?);
        if flags & 0x7000 != 0 {
            return None;
        }
        let len = usize::from(flags & 0x0fff);
        if len == 0 || len == 0xfff {
            return None;
        }
        let start = flags_at + 2;
        let end = start + len;
        let path = std::str::from_utf8(rest.get(start..end)?).ok()?;
        let next = (end + 8) & !7;
        if path.contains('\0') || rest.get(end..next)?.iter().any(|b| *b != 0) {
            return None;
        }
        out.push_str(mode);
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for &b in oid {
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 15) as usize] as char);
        }
        entry(path, &out[out.len() - oid.len() * 2..], &rest[..40], flags);
        out.push_str(" 0\t");
        out.push_str(path);
        out.push('\0');
        rest = rest.get(next..)?;
    }
    // Required extensions, e.g. split and sparse indexes, change how
    // entries resolve. Only uppercase optional extensions may be skipped.
    while !rest.is_empty() {
        if !rest[0].is_ascii_uppercase() {
            return None;
        }
        let size = u32::from_be_bytes(rest.get(4..8)?.try_into().ok()?) as usize;
        rest = rest.get(8..)?.get(size..)?;
    }
    (out.len() <= MAX_OUTPUT).then_some(out)
}

/// The index stat block is useful only when the stage list still agrees
/// with the Git state already collected for this exact checkout.
#[cfg(windows)]
pub(super) fn cold_index(
    root: &Path,
    state: &State,
    entry: impl FnMut(&str, &str, &[u8], u16),
) -> Option<Vec<u8>> {
    let meta = root.join(".git");
    if !meta.symlink_metadata().ok()?.is_dir()
        || canonical(&meta).ok()? != meta
        || !matches!(state.head.len(), 40 | 64)
    {
        return None;
    }
    let index = small_file(&meta.join("index"), MAX_OUTPUT)?;
    if !index.starts_with(b"DIRC\0\0\0\x02") {
        return None;
    }
    let entries = stage(&index, state.head.len() / 2, entry)?;
    (hash(entries) == state.index).then_some(index)
}

#[cfg(windows)]
pub(super) fn same_index(root: &Path, expected: &[u8]) -> bool {
    small_file(&root.join(".git/index"), MAX_OUTPUT).as_deref() == Some(expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_matches_git_for_ordinary_indexes() -> Result<()> {
        for object_format in ["sha1", "sha256"] {
            let tmp = tempfile::tempdir()?;
            let root = canonical(tmp.path())?;
            git(
                &root,
                &[
                    "init",
                    "--initial-branch=topic/test",
                    &format!("--object-format={object_format}"),
                ],
            )?;
            git(&root, &["config", "index.version", "2"])?;
            fs::create_dir(root.join("dir"))?;
            let name = "dir/r\u{e9}sum\u{e9} with spaces.txt";
            fs::write(root.join(name), "before")?;
            fs::write(root.join("other"), "value")?;
            fs::write(root.join(".gitignore"), "ignored\n")?;
            git(&root, &["add", "."])?;
            git(
                &root,
                &[
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=a@b.invalid",
                    "-c",
                    "commit.gpgSign=false",
                    "commit",
                    "-m",
                    "init",
                ],
            )?;
            let check = || -> Result<()> {
                let native = read(&root).context("Expected native index path")?;
                assert_eq!(native, cli_state(&root)?);
                Ok(())
            };
            check()?;
            fs::write(root.join(name), "staged")?;
            git(&root, &["add", name])?;
            fs::write(root.join(name), "additional edits")?;
            fs::write(root.join("new file"), "untracked")?;
            fs::write(root.join("ignored"), "ignored")?;
            fs::remove_file(root.join("other"))?;
            check()?;
            git(&root, &["update-index", "--index-version=4"])?;
            assert!(read(&root).is_none());
            assert_eq!(state(&root)?, cli_state(&root)?.0);
        }
        Ok(())
    }

    #[test]
    fn rejects_unconfirmed_or_redirected_worktree() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = canonical(tmp.path())?;
        assert!(ordinary_setup(&root, b"").is_none());
        let repo = root.join("repo");
        fs::create_dir(&repo)?;
        git(&repo, &["init", "--initial-branch=main"])?;
        fs::write(repo.join("tracked"), "text")?;
        git(&repo, &["add", "."])?;
        git(
            &repo,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=a@b.invalid",
                "-c",
                "commit.gpgSign=false",
                "commit",
                "-m",
                "init",
            ],
        )?;
        git(&repo, &["config", "core.worktree", root.to_str().unwrap()])?;
        assert!(read(&repo).is_none());
        assert!(state(&repo).is_err());
        Ok(())
    }
}
