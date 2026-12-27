use super::*;

pub(super) fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

pub(super) fn resolve(root: &Path, name: &str) -> Result<PathBuf> {
    resolve_with_metadata(root, name).map(|(path, _)| path)
}

pub(super) fn valid_path(name: &str) -> bool {
    name.split('/').all(|part| {
        !matches!(part, "" | "." | "..")
            && !part.eq_ignore_ascii_case(".git")
            && !part.contains(['\\', ':', '\0'])
            && !part.ends_with([' ', '.'])
    })
}

fn resolve_with_metadata(root: &Path, name: &str) -> Result<(PathBuf, fs::Metadata)> {
    ensure!(valid_path(name), "Invalid workspace path");
    let mut path = root.to_owned();
    let mut leaf = None;
    for part in name.split('/') {
        path.push(part);
        let metadata = fs::symlink_metadata(&path)
            .context("File missing or inaccessible. Refresh the workspace.")?;
        ensure!(
            !linked(&metadata),
            "Links and reparse points cannot be inspected."
        );
        leaf = Some(metadata);
    }
    ensure!(canonical(&path)?.starts_with(root), "Outside workspace");
    Ok((path, leaf.context("Invalid workspace path")?))
}

pub(super) fn read_path(root: &Path, name: &str) -> Result<Vec<u8>> {
    let (file, size) = open_regular(root, name)?;
    read_opened(file, size)
}

pub(super) fn open_regular(root: &Path, name: &str) -> Result<(fs::File, usize)> {
    // The final component was already inspected for links. Use that stat for
    // sizing, and still bound the actual read in case the file grows.
    let (path, meta) = resolve_with_metadata(root, name)?;
    ensure!(meta.is_file(), "Only regular files are supported.");
    ensure!(
        meta.len() <= MAX_FILE as u64,
        "File larger than 1 MiB. Open externally."
    );
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        // Do not follow a leaf replaced with a link between inspection and open.
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    Ok((options.open(path)?, meta.len() as usize))
}

pub(super) fn read_opened(file: fs::File, size: usize) -> Result<Vec<u8>> {
    let mut data = Vec::with_capacity(size);
    file.take(MAX_FILE as u64 + 1).read_to_end(&mut data)?;
    ensure!(
        data.len() <= MAX_FILE,
        "File grew beyond 1 MiB. Open externally."
    );
    Ok(data)
}
pub(super) fn binary(data: &[u8]) -> bool {
    data.contains(&0) || std::str::from_utf8(data).is_err()
}

fn browse(root: &Path, p: &Value) -> Result<Value> {
    let parent = p["path"].as_str().unwrap_or_default();
    let filter = p["filter"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let mut stack = vec![parent.to_owned()];
    let mut entries = vec![];
    let mut visited = 0;
    let mut skipped = 0;
    let mut truncated = false;
    'scan: while let Some(base) = stack.pop() {
        let path = if base.is_empty() {
            root.to_owned()
        } else {
            resolve(root, &base)?
        };
        let listing = match fs::read_dir(path) {
            Ok(it) => it,
            Err(e) if base == parent => return Err(e.into()),
            Err(_) => {
                skipped += 1;
                continue;
            }
        };
        for item in listing {
            visited += 1;
            if visited > 25000 || entries.len() >= 500 {
                truncated = true;
                break 'scan;
            }
            let Ok(entry) = item else {
                skipped += 1;
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else {
                skipped += 1;
                continue;
            };
            if name.eq_ignore_ascii_case(".git") {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                skipped += 1;
                continue;
            };
            let path = if base.is_empty() {
                name.clone()
            } else {
                format!("{base}/{name}")
            };
            let link = linked(&meta);
            let dir = meta.is_dir();
            if !filter.is_empty()
                && dir
                && !link
                && !matches!(name.as_str(), "node_modules" | "target" | ".venv" | "dist")
            {
                stack.push(path.clone());
            }
            if filter.is_empty() || name.to_lowercase().contains(&filter) {
                entries.push(
                    json!({"path":path,"name":name,"folder":dir,"link":link,"size":meta.len()}),
                );
            }
        }
    }
    entries.sort_by(|a, b| {
        b["folder"]
            .as_bool()
            .cmp(&a["folder"].as_bool())
            .then_with(|| a["path"].as_str().cmp(&b["path"].as_str()))
    });
    Ok(json!({"entries":entries,"truncated":truncated,"skipped":skipped}))
}

pub(super) fn compare(a: &[u8], b: &[u8]) -> Result<String> {
    ensure!(
        !binary(a) && !binary(b),
        "Binary or non-UTF-8 content. Open externally."
    );
    let folder = tempfile::tempdir()?;
    fs::write(folder.path().join("before"), a)?;
    fs::write(folder.path().join("after"), b)?;
    run(
        folder.path(),
        "git",
        &[
            "-c",
            "core.autocrlf=false",
            "diff",
            "--no-index",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--",
            "before",
            "after",
        ],
        true,
    )
}

fn view(dir: &Path, root: &Path, p: &Value) -> Result<Value> {
    let name = field(p, "path")?;
    let mode = field(p, "mode")?;
    let (head, text) = match mode {
        "file" => {
            let data = read_path(root, name)?;
            ensure!(!binary(&data), "Binary or non-UTF-8 file. Open externally.");
            (String::new(), String::from_utf8(data)?)
        }
        "branch" | "commit" => revisions::diff(root, p)?,
        "turn" | "live" => {
            let db = database(dir)?;
            (state(root)?.head, checkpoints::diff(&db, root, p)?)
        }
        "staged" | "unstaged" => {
            let s = state(root)?;
            let row = s.changes.iter().find(|c| c.path == name).context(GAP)?;
            ensure!(
                if mode == "staged" {
                    !row.staged.is_empty()
                } else {
                    !row.unstaged.is_empty()
                },
                "{GAP}"
            );
            let diff = if row.unstaged == "?" {
                compare(&[], &read_path(root, name)?)?
            } else {
                let mut args = vec![
                    "diff",
                    "--no-color",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--find-renames",
                ];
                if mode == "staged" {
                    args.push("--cached");
                }
                args.extend(["--", name]);
                if let Some(old) = &row.from {
                    args.push(old);
                }
                git(root, &args)?
            };
            (s.head, diff)
        }
        _ => bail!("Unsupported view"),
    };
    ensure!(
        text.len() <= 2 * MAX_FILE,
        "Diff exceeds 2 MiB. Inspect externally."
    );
    // The plain-file viewer already has the exact live UTF-8 bytes. Diffs
    // still need a separate fingerprint of the current checkout.
    let live = if mode == "file" {
        Some(hash(text.as_bytes()))
    } else {
        read_path(root, name).ok().map(hash)
    };
    let revision = hash(serde_json::to_vec(&(name, mode, &head, &text, live))?);
    Ok(json!({"text":text,"revision":revision,"head":head}))
}

pub(super) fn handle(dir: &Path, root: &Path, action: &str, p: &Value) -> Result<Value> {
    match action {
        "files" => browse(root, p),
        "read" | "diff" => view(dir, root, p),
        "validate" => {
            let items = p["comments"].as_array().context("Missing comments")?;
            ensure!(items.len() <= 32, "Review up to 32 comments at a time.");
            let mut stale = vec![];
            for item in items {
                if view(dir, root, item)
                    .map(|v| v["revision"] != item["revision"])
                    .unwrap_or(true)
                {
                    stale.push(field(item, "path")?);
                }
            }
            Ok(json!({"stale":stale}))
        }
        "open" | "reveal" => {
            let path = resolve(root, field(p, "path")?)?;
            if action == "open" {
                ensure!(path.is_file(), "Choose a regular file");
                crate::desktop::open_editor(&path, "notepad", None).map_err(anyhow::Error::msg)?;
            } else {
                program("explorer.exe", root)
                    .arg("/select,")
                    .arg(path)
                    .spawn()?;
            }
            Ok(Value::Null)
        }
        _ => bail!("Unknown file operation"),
    }
}
