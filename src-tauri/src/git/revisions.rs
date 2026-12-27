use super::*;

// Resolve user-entered refs once. All following reads use immutable commit IDs.
fn commit(root: &Path, reference: &str) -> Result<String> {
    ensure!(
        reference.len() <= 1024 && !reference.starts_with('-') && !reference.contains(['\r', '\n']),
        "Invalid revision."
    );
    let id = line(
        root,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{reference}^{{commit}}"),
        ],
    )?;
    ensure!(
        matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "Expected one commit."
    );
    Ok(id)
}

fn compare(root: &Path, base: &str, head: &str, path: Option<&str>) -> Result<String> {
    let mut args = if base.is_empty() {
        vec!["diff-tree", "--root", "--no-commit-id", "-r"]
    } else {
        vec!["diff"]
    };
    // Options must precede revisions.
    args.extend([
        "--no-renames",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
    ]);
    if path.is_some() {
        args.push("-p")
    } else {
        args.extend(["--name-status", "-z"])
    }
    if !base.is_empty() {
        args.push(base)
    }
    args.extend([head, "--"]);
    if let Some(name) = path {
        args.push(name)
    }
    git(root, &args)
}

pub(super) fn list(root: &Path, p: &Value) -> Result<Value> {
    let reference = field(p, "reference")?;
    let revision = commit(root, reference)?;
    let (base, head) = match field(p, "mode")? {
        "branch" => {
            let head = commit(root, "HEAD")?;
            (line(root, &["merge-base", &revision, &head])?, head)
        }
        "commit" => {
            let parents = line(root, &["rev-list", "--parents", "-n", "1", &revision])?;
            (
                parents
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_owned(),
                revision,
            )
        }
        _ => bail!("Choose a branch or commit."),
    };
    let raw = compare(root, &base, &head, None)?;
    let mut fields = raw.split_terminator('\0');
    let mut rows = vec![];
    while let Some(kind) = fields.next() {
        let name = fields.next().context("Incomplete Git path")?;
        rows.push(json!({"kind":kind,"path":name}));
    }
    Ok(json!({"baseId":base,"headId":head,"rows":rows}))
}

pub(super) fn diff(root: &Path, p: &Value) -> Result<(String, String)> {
    let base = p["baseId"].as_str().context("Missing base revision")?;
    let head = field(p, "headId")?;
    ensure!(
        commit(root, head)? == head && (base.is_empty() || commit(root, base)? == base),
        "{GAP}"
    );
    let text = compare(root, base, head, Some(field(p, "path")?))?;
    Ok((head.to_owned(), text))
}
