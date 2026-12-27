//! Small, bounded text operations. Paths are always relative to the cwd
//! captured by the verified session, never a caller-selected root.
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tokio::sync::watch;

const FILE_LIMIT: usize = 1024 * 1024;
const OUTPUT_LIMIT: usize = 48 * 1024;

pub(super) fn specs() -> Vec<Value> {
    let path = json!({"type":"string","description":"Workspace-relative file path using /."});
    let paths = json!({"type":"array","items":path,"minItems":1,"maxItems":16});
    let line = json!({"type":"integer","minimum":1});
    vec![
        json!({"type":"function","name":"zero_read","description":"Read up to 16 UTF-8 workspace files in one call. Optional inclusive 1-based startLine and endLine. Returns text and whole-file SHA256. Limit 1 MiB per file, 48 KiB response.",
            "inputSchema":{"type":"object","properties":{"paths":paths,"startLine":line,"endLine":line,"forEdit":{"type":"boolean","description":"Use true only for files you intend to change. Reserves available paths until turn end. Skip any path with reservedForEdit=false."}},"required":["paths"],"additionalProperties":false}}),
        json!({"type":"function","name":"zero_search","description":"Search workspace text. Omit paths for repository search (respects ignores, skips hidden and generated trees, returns files, skipped and truncated). Optional glob like **/*.rs filters repository paths. Or supply up to 16 exact paths for per-file results. Case-sensitive literal by default, regex=true for Rust regex. Up to 50 matching lines per file, 512 characters each in repository mode.",
            "inputSchema":{"type":"object","properties":{"paths":paths,"glob":{"type":"string"},"regex":{"type":"boolean"},"query":{"type":"string","minLength":1}},"required":["query"],"additionalProperties":false}}),
        json!({"type":"function","name":"zero_edit","description":"Atomically replace unique, exact UTF-8 text snippets in one existing file. Supply whole-file sha256 from zero_read or zero_search. Each old value must occur once in the original, with no overlaps. Verifies saved bytes and returns new SHA256.",
            "inputSchema":{"type":"object","properties":{"path":path,"sha256":{"type":"string"},"edits":{"type":"array","minItems":1,"maxItems":32,"items":{"type":"object","properties":{"old":{"type":"string","minLength":1},"new":{"type":"string"}},"required":["old","new"],"additionalProperties":false}}},"required":["path","sha256","edits"],"additionalProperties":false}}),
    ]
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ReadArgs {
    paths: Vec<String>,
    start_line: Option<usize>,
    end_line: Option<usize>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    paths: Option<Vec<String>>,
    glob: Option<String>,
    #[serde(default)]
    regex: bool,
    query: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditArgs {
    path: String,
    sha256: String,
    edits: Vec<Edit>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    old: String,
    new: String,
}

pub(super) fn workspace(root: &Path) -> Result<PathBuf> {
    ensure!(root.is_absolute(), "Missing workspace");
    let resolved = root.canonicalize()?;
    let normal = resolved.to_string_lossy();
    let expected = root.to_string_lossy();
    ensure!(
        root.is_dir()
            && normal
                .trim_start_matches(r"\\?\")
                .eq_ignore_ascii_case(expected.trim_start_matches(r"\\?\")),
        "Workspace changed"
    );
    Ok(resolved)
}

fn valid_component(name: &str) -> bool {
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !name.is_empty()
        && !name.eq_ignore_ascii_case(".git")
        && !name.ends_with([' ', '.'])
        && !name.contains(['\\', ':', '\0', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(char::is_control)
        && !matches!(
            base.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !["COM", "LPT"].iter().any(|p| {
            base.strip_prefix(p)
                .is_some_and(|n| n.chars().count() == 1 && n.chars().all(char::is_numeric))
        })
}

// Keep the containing directories open without FILE_SHARE_DELETE during
// validation, staging and publication. Do not traverse reparse points.
struct Target {
    path: PathBuf,
    #[cfg(windows)]
    _parents: Vec<File>,
}

impl Target {
    fn resolve(root: &Path, name: &str) -> Result<Self> {
        ensure!(
            name.len() <= 2048
                && name.split('/').count() <= 64
                && name.split('/').all(valid_component),
            "Invalid workspace file path"
        );
        let mut path = root.to_owned();
        #[cfg(windows)]
        let mut parents = Vec::new();
        for part in name.split('/') {
            #[cfg(windows)]
            {
                use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
                use windows_sys::Win32::Storage::FileSystem::*;
                let dir = OpenOptions::new()
                    .access_mode(FILE_READ_ATTRIBUTES)
                    .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
                    .open(&path)?;
                let info = dir.metadata()?;
                ensure!(
                    info.is_dir() && info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
                    "Linked directories are unsupported"
                );
                parents.push(dir);
            }
            path.push(part);
            let meta = fs::symlink_metadata(&path)?;
            ensure!(!meta.is_symlink(), "Linked paths are unsupported");
        }
        ensure!(
            path.canonicalize()? == path && path.is_file(),
            "Expected an ordinary workspace file"
        );
        Ok(Self {
            path,
            #[cfg(windows)]
            _parents: parents,
        })
    }

    fn read(&self) -> Result<(File, String)> {
        let mut opts = OpenOptions::new();
        opts.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            use windows_sys::Win32::Storage::FileSystem::*;
            opts.share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        let file = opts.open(&self.path)?;
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.len() <= FILE_LIMIT as u64,
            "Expected regular file up to 1 MiB"
        );
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::Storage::FileSystem::*;
            let mut info = BY_HANDLE_FILE_INFORMATION::default();
            // SAFETY: file remains open and info matches the output structure.
            ensure!(
                unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0
                    && info.nNumberOfLinks == 1
                    && info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0,
                "Linked files are unsupported"
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(meta.nlink() == 1, "Linked files are unsupported");
        }
        let mut text = String::with_capacity(meta.len() as usize);
        (&file)
            .take(FILE_LIMIT as u64 + 1)
            .read_to_string(&mut text)
            .context("Expected UTF-8 text")?;
        ensure!(
            text.len() == meta.len() as usize && !text.contains('\0'),
            "Binary or changing file"
        );
        Ok((file, text))
    }
}

fn hash(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

fn batch(
    root: &Path,
    paths: Vec<String>,
    cancel: &watch::Receiver<bool>,
    mut each: impl FnMut(&str, &str) -> Value,
) -> Result<Value> {
    ensure!((1..=16).contains(&paths.len()), "Supply 1 to 16 paths");
    let mut out = Vec::new();
    let mut remaining = OUTPUT_LIMIT;
    for name in paths {
        ensure!(!*cancel.borrow(), "Cancelled");
        let (_, text) = Target::resolve(root, &name)?.read()?;
        let row = each(&name, &text);
        remaining = remaining
            .checked_sub(serde_json::to_vec(&row)?.len() + 1)
            .context("Result too large. Request fewer files or a narrower line range.")?;
        out.push(row);
    }
    Ok(Value::Array(out))
}

fn search(root: &Path, a: SearchArgs, cancel: &watch::Receiver<bool>) -> Result<Value> {
    ensure!(
        !a.query.is_empty() && a.query.len() <= 4096 && !a.query.contains(['\r', '\n']),
        "Expected a single-line query"
    );
    let pattern = if a.regex {
        a.query
    } else {
        regex::escape(&a.query)
    };
    let re = regex::RegexBuilder::new(&pattern)
        .size_limit(2 << 20)
        .build()?;
    let repository = a.paths.is_none();
    let row = |path: &str, text: &str| {
        let mut hits = Vec::new();
        let mut count = 0;
        for (i, line) in text.lines().enumerate() {
            if re.is_match(line) {
                count += 1;
                if hits.len() < 50 {
                    if repository && line.chars().nth(512).is_some() {
                        hits.push(json!({"line":i+1,"text":line.chars().take(512).collect::<String>(),"truncated":true}));
                    } else {
                        hits.push(json!({"line":i+1,"text":line}));
                    }
                }
            }
        }
        json!({"path":path,"sha256":hash(text),"count":count,"matches":hits})
    };
    if let Some(paths) = a.paths {
        ensure!(a.glob.is_none(), "Choose paths or glob");
        return batch(root, paths, cancel, row);
    }
    let filter = a
        .glob
        .map(|g| -> Result<_> {
            ensure!(!g.is_empty() && g.len() <= 512, "Invalid glob length");
            Ok(globset::GlobBuilder::new(&g)
                .literal_separator(true)
                .build()?
                .compile_matcher())
        })
        .transpose()?;
    let mut rows = Vec::new();
    let mut budget = OUTPUT_LIMIT - 256;
    let mut bytes = 0;
    let mut skipped = 0;
    let mut truncated = false;
    let walker = ignore::WalkBuilder::new(root)
        .parents(false)
        .git_global(false)
        .git_exclude(false)
        .require_git(false)
        .follow_links(false)
        .max_depth(Some(64))
        .sort_by_file_name(|a, b| a.cmp(b))
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if !e.metadata().is_ok_and(|m| m.file_attributes() & 0x400 == 0) {
                    return false;
                }
            }
            let name = e.file_name().to_string_lossy();
            valid_component(&name)
                && !(e.file_type().is_some_and(|t| t.is_dir())
                    && matches!(name.as_ref(), "node_modules" | "target" | "dist"))
        })
        .build();
    for (index, entry) in walker.enumerate() {
        ensure!(!*cancel.borrow(), "Cancelled");
        if index >= 50000 || bytes >= 64 * FILE_LIMIT {
            truncated = true;
            break;
        }
        let Ok(entry) = entry else {
            skipped += 1;
            continue;
        };
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let relative = entry.path().strip_prefix(root)?;
        if filter.as_ref().is_some_and(|g| !g.is_match(relative)) {
            continue;
        }
        let Some(name) = relative.to_str() else {
            skipped += 1;
            continue;
        };
        let path = name.replace('\\', "/");
        let Ok((_, text)) = Target::resolve(root, &path).and_then(|t| t.read()) else {
            skipped += 1;
            continue;
        };
        bytes += text.len();
        if text.contains('\0') {
            skipped += 1;
            continue;
        }
        let mut result = row(&path, &text);
        if result["count"] == 0 {
            continue;
        }
        while serde_json::to_vec(&result)?.len() + 1 > budget {
            if result["matches"].as_array_mut().unwrap().pop().is_none() {
                break;
            }
        }
        if result["matches"].as_array().unwrap().is_empty() {
            truncated = true;
            break;
        }
        budget -= serde_json::to_vec(&result)?.len() + 1;
        rows.push(result);
    }
    Ok(json!({"files":rows,"skipped":skipped,"truncated":truncated}))
}

#[test]
fn repository_search() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/a.rs"), "abc\na.c").unwrap();
    fs::write(root.join("b.md"), "abc").unwrap();
    fs::write(root.join(".gitignore"), "ignored.rs\n").unwrap();
    fs::write(root.join("ignored.rs"), "abc").unwrap();
    let (tx, rx) = watch::channel(false);
    let run = |args| execute(root, "zero_search", args, &rx);
    let v = run(json!({"query":"a.c","regex":true,"glob":"**/*.rs"})).unwrap();
    assert_eq!(v["files"].as_array().unwrap().len(), 1);
    assert_eq!(v["files"][0]["count"], 2);
    assert_eq!(
        run(json!({"query":"a.c","paths":["src/a.rs"]})).unwrap()[0]["count"],
        1
    );
    assert_eq!(run(json!({"query":"nothing"})).unwrap()["files"], json!([]));
    assert!(run(json!({"query":"[","regex":true})).is_err());
    tx.send(true).unwrap();
    assert!(run(json!({"query":"abc"})).is_err());
}

pub(super) fn execute(
    dir: &Path,
    name: &str,
    args: Value,
    cancel: &watch::Receiver<bool>,
) -> Result<Value> {
    let root = workspace(dir)?;
    match name {
        "zero_read" => {
            let a: ReadArgs = serde_json::from_value(args)?;
            let (start, end) = (a.start_line.unwrap_or(1), a.end_line.unwrap_or(usize::MAX));
            ensure!(start >= 1 && start <= end, "Invalid inclusive line range");
            batch(&root, a.paths, cancel, |path, text| {
                let slice: String = text
                    .split_inclusive('\n')
                    .skip(start - 1)
                    .take(end - start + 1)
                    .collect();
                json!({"path":path,"sha256":hash(text),"text":slice})
            })
        }
        "zero_search" => search(&root, serde_json::from_value(args)?, cancel),
        "zero_edit" => edit(&root, serde_json::from_value(args)?, cancel, false),
        _ => bail!("Unsupported host tool"),
    }
}

pub(super) fn restricted(
    dir: &Path,
    name: &str,
    args: Value,
    cancel: &watch::Receiver<bool>,
) -> Result<Value> {
    if name == "zero_edit" {
        edit(
            &workspace(dir)?,
            serde_json::from_value(args)?,
            cancel,
            true,
        )
    } else {
        execute(dir, name, args, cancel)
    }
}

fn replace_all(text: &str, edits: &[Edit]) -> Result<String> {
    ensure!((1..=32).contains(&edits.len()), "Supply 1 to 32 edits");
    let mut ranges = Vec::new();
    for edit in edits {
        ensure!(
            !edit.old.is_empty() && !edit.new.contains('\0'),
            "Invalid text edit"
        );
        let first = text
            .find(&edit.old)
            .context("Original text does not match")?;
        let end = first + edit.old.len();
        ensure!(
            Some(first) == text.rfind(&edit.old),
            "Original text is ambiguous"
        );
        ranges.push((first, end, edit.new.as_str()));
    }
    ranges.sort_unstable();
    let mut next = String::new();
    let mut cursor = 0;
    for (start, end, new) in ranges {
        ensure!(start >= cursor, "Edits overlap");
        ensure!(
            next.len() + start - cursor + new.len() <= FILE_LIMIT,
            "Edited file too large"
        );
        next.push_str(&text[cursor..start]);
        next.push_str(new);
        cursor = end;
    }
    next.push_str(&text[cursor..]);
    ensure!(
        next.len() <= FILE_LIMIT && next != text,
        "Edited file too large or unchanged"
    );
    Ok(next)
}

fn edit(
    root: &Path,
    args: EditArgs,
    cancel: &watch::Receiver<bool>,
    restricted: bool,
) -> Result<Value> {
    let target = Target::resolve(root, &args.path)?;
    let (guard, before) = target.read()?;
    ensure!(
        !guard.metadata()?.permissions().readonly(),
        "File is read-only"
    );
    ensure!(
        hash(&before) == args.sha256,
        "Content changed. Read the file again."
    );
    let next = replace_all(&before, &args.edits)?;
    let mut staged =
        tempfile::NamedTempFile::new_in(target.path.parent().context("Invalid target")?)?;
    #[cfg(windows)]
    if restricted {
        // A staging file can inherit looser permissions from the directory.
        // Check before copying any text there, then check again at publish.
        same_permissions(&wide(&target.path), &wide(staged.path()))?;
    }
    staged.write_all(next.as_bytes())?;
    staged.as_file().sync_all()?;
    #[cfg(unix)]
    staged
        .as_file()
        .set_permissions(guard.metadata()?.permissions())?;
    let staged = staged.into_temp_path();
    // No published change until all preconditions succeed. An external edit
    // or cancellation during staging invalidates the entire operation.
    let (_current, check) = target.read()?;
    ensure!(check == before, "File changed while staging");
    ensure!(!*cancel.borrow(), "Edit cancelled");
    publish(&target.path, &staged, restricted)
        .context("Replacement failed. Inspect file before retrying.")?;
    let (_, saved) = target
        .read()
        .context("File replaced, verification failed. Inspect file before retrying.")?;
    ensure!(
        saved == next,
        "File replaced but changed during verification. Inspect before retrying."
    );
    Ok(json!({"path":args.path,"sha256":hash(&saved),"verified":true,"edits":args.edits.len()}))
}

#[cfg(windows)]
fn descriptor(path: &[u16]) -> Result<Vec<u8>> {
    use windows_sys::Win32::Security::{
        GetFileSecurityW, DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION,
        OWNER_SECURITY_INFORMATION,
    };
    ensure!(path.last() == Some(&0), "Invalid path");
    let parts = OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut needed = 0;
    // SAFETY: path ends in NUL. First query the descriptor size, then let
    // Windows fill a buffer of exactly that size. Fail closed on any race.
    unsafe {
        GetFileSecurityW(path.as_ptr(), parts, std::ptr::null_mut(), 0, &mut needed);
        ensure!(
            (1..=128 * 1024).contains(&needed),
            "Cannot determine file permissions"
        );
        let mut bytes = vec![0u8; needed as usize];
        ensure!(
            GetFileSecurityW(
                path.as_ptr(),
                parts,
                bytes.as_mut_ptr().cast(),
                needed,
                &mut needed
            ) != 0
                && needed as usize == bytes.len(),
            "Cannot verify file permissions"
        );
        Ok(bytes)
    }
}

#[cfg(windows)]
fn wide(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str().encode_wide().chain([0]).collect()
}

#[cfg(windows)]
fn same_permissions(dest: &[u16], staged: &[u16]) -> Result<Vec<u8>> {
    let before = descriptor(dest)?;
    ensure!(
        descriptor(staged)? == before,
        "Replacement would change file permissions. Use the built-in patch tool."
    );
    Ok(before)
}

#[cfg(windows)]
fn publish(dest: &Path, staged: &Path, restricted: bool) -> Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{ReplaceFileW, REPLACEFILE_IGNORE_ACL_ERRORS};
    let (dest, staged) = (wide(dest), wide(staged));
    // A restricted token cannot rewrite the ACL. Permit a redundant ACL copy
    // to fail only when both files already have identical owner, group and
    // DACL. Leave normal full-access ReplaceFileW behavior unchanged.
    let (flags, security) = if restricted {
        let before = same_permissions(&dest, &staged)?;
        (REPLACEFILE_IGNORE_ACL_ERRORS, Some(before))
    } else {
        (0, None)
    };
    // SAFETY: both paths remain valid, NUL-terminated wide strings.
    let ok = unsafe {
        ReplaceFileW(
            dest.as_ptr(),
            staged.as_ptr(),
            std::ptr::null(),
            flags,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    ensure!(ok != 0, "{}", std::io::Error::last_os_error());
    if let Some(before) = security {
        ensure!(
            descriptor(&dest)? == before,
            "File replaced but permissions changed. Inspect before retrying."
        );
    }
    Ok(())
}

#[cfg(not(windows))]
fn publish(dest: &Path, staged: &Path, _restricted: bool) -> Result<()> {
    fs::rename(staged, dest)?;
    Ok(())
}

#[cfg(test)]
mod tests;
