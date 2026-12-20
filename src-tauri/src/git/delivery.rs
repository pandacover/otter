use super::*;

fn plan(mut preview: Value, s: &State, p: &Value, action: &str) -> Result<Value> {
    let token = hash(serde_json::to_vec(&(
        action,
        &preview,
        s,
        p.get("message"),
        p.get("title"),
        p.get("body"),
    ))?);
    preview["token"] = json!(token);
    preview["head"] = json!(s.head);
    preview["branch"] = json!(s.branch);
    Ok(preview)
}

fn checkout(dir: &Path, db: &Connection, s: &State, p: &Value, preview: bool) -> Result<Value> {
    let branch = field(p, "branch")?;
    ensure!(
        !branch.starts_with('-') && !branch.contains("@{") && branch != "HEAD",
        "Choose a new branch name."
    );
    git(
        &s.root,
        &["check-ref-format", &format!("refs/heads/{branch}")],
    )?;
    let base = p["base"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("HEAD");
    let commit = line(
        &s.root,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{base}^{{commit}}"),
        ],
    )?;
    let reference = format!("refs/heads/{branch}");
    let branches = git(
        &s.root,
        &["for-each-ref", "--format=%(refname)", "refs/heads"],
    )?;
    ensure!(
        !branches.lines().any(|r| r.eq_ignore_ascii_case(&reference)),
        "Branch already exists."
    );
    let target = dir
        .join("worktrees")
        .join(&hash(format!("{:?}/{branch}", s.root))[..16]);
    ensure!(
        !target.try_exists()?,
        "Worktree destination already exists. Choose another branch."
    );
    let path = target.to_str().context("Invalid destination")?;
    let info = plan(
        json!({"path":path,"base":commit,"newBranch":branch}),
        s,
        p,
        "worktree",
    )?;
    if preview {
        return Ok(info);
    }
    if p.get("token").is_some() {
        ensure!(info["token"] == field(p, "token")?, "{GAP}");
    }
    fs::create_dir_all(target.parent().context("Missing worktree directory")?)?;
    db.execute(
        "INSERT INTO owned(path,repo,base,branch) VALUES(?,?,?,?)",
        params![path, s.identity, commit, branch],
    )
    .context("Destination reserved. Inspect prior worktree creation.")?;
    git(
        &s.root,
        &["worktree", "add", "-b", branch, "--", path, &commit],
    )
    .with_context(|| {
        format!("Worktree creation incomplete. Inspect {path} and {branch} before retrying.")
    })?;
    let created = state(&canonical(&target)?)?;
    ensure!(
        created.head == commit && created.branch == branch,
        "Unexpected checkout. Inspect {path}"
    );
    db.execute(
        "UPDATE owned SET identity=? WHERE path=?",
        params![created.identity, path],
    )?;
    Ok(info)
}

fn worktrees(db: &Connection, s: &State) -> Result<Value> {
    let mut statement = db.prepare(
        "SELECT path,branch,base,identity IS NOT NULL FROM owned WHERE repo=? ORDER BY rowid DESC",
    )?;
    let entries=statement.query_map([&s.identity],|row|{
        Ok(json!({"path":row.get::<_,String>(0)?,"branch":row.get::<_,String>(1)?,"base":row.get::<_,String>(2)?,"ready":row.get::<_,bool>(3)?}))
    })?;
    Ok(Value::Array(entries.collect::<rusqlite::Result<_>>()?))
}

fn remove(db: &Connection, s: &State, p: &Value) -> Result<Value> {
    let path = field(p, "path")?;
    let (branch,base,identity):(String,String,String)=db.query_row(
        "SELECT branch,base,identity FROM owned WHERE repo=? AND path=? AND identity IS NOT NULL",
        params![s.identity,path],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).context("Worktree ownership could not be verified.")?;
    let target = canonical(Path::new(path))?;
    let _lease = crate::lease::acquire(&target).map_err(anyhow::Error::msg)?;
    idle(&target)?;
    let now = state(&target)?;
    ensure!(
        now.identity == identity && now.branch == branch && now.head == base,
        "Branch, revision or ownership changed. Preserve the worktree manually."
    );
    // Porcelain deliberately hides paths marked skip-worktree or assume-unchanged.
    // Never rely on a clean status when Git has been told to skip inspection.
    ensure!(
        git(&target, &["ls-files", "-v", "-z"])?
            .split_terminator('\0')
            .all(|entry| entry.starts_with("H ")),
        "Some paths are hidden from status. Inspect the worktree manually."
    );
    ensure!(
        now.changes.is_empty()
            && git(
                &target,
                &[
                    "status",
                    "--porcelain=v1",
                    "-z",
                    "--ignored",
                    "--untracked-files=all"
                ]
            )?
            .is_empty(),
        "Worktree contains edits, ignored or untracked files. Preserve them first."
    );
    ensure!(
        field(p, "base")? == base && field(p, "branch")? == branch,
        "{GAP}"
    );
    git(&s.root, &["worktree", "remove", "--", path])?;
    db.execute("DELETE FROM owned WHERE path=?", [path])?;
    Ok(json!({"retainedBranch":branch}))
}

fn origin(root: &Path) -> Result<String> {
    let url = line(root, &["remote", "get-url", "--push", "--all", "origin"])?;
    ensure!(
        !url.is_empty()
            && !url.contains(['\n', '\r', '?', '#'])
            && !url.starts_with('-')
            && !url.contains("::")
            && !(url.contains("://") && url.contains('@') && !url.starts_with("ssh://git@")),
        "Use one origin push URL without embedded credentials."
    );
    Ok(url)
}

fn upstream(root: &Path, url: &str, branch: &str) -> Result<String> {
    let result = line(
        root,
        &[
            "ls-remote",
            "--refs",
            "--",
            url,
            &format!("refs/heads/{branch}"),
        ],
    )?;
    Ok(result.split_whitespace().next().unwrap_or_default().into())
}

fn github(url: &str) -> Result<&str> {
    let slug = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("git@github.com:"))
        .or_else(|| url.strip_prefix("ssh://git@github.com/"))
        .context("Set origin to a GitHub.com repository.")?;
    let slug = slug.strip_suffix(".git").unwrap_or(slug);
    ensure!(
        regex::Regex::new(r"^[\w.-]+/[\w.-]+$")?.is_match(slug),
        "Invalid GitHub repository"
    );
    Ok(slug)
}

fn prs(root: &Path, repo: &str, branch: &str) -> Result<Value> {
    let raw = run(
        root,
        "gh",
        &[
            "pr",
            "list",
            "--repo",
            repo,
            "--head",
            branch,
            "--state",
            "open",
            "--json",
            "number,title,url,headRefOid,baseRefName,isDraft,reviewDecision,mergeable",
        ],
        false,
    )?;
    Ok(serde_json::from_str(&raw)?)
}

fn preview(s: &State, p: &Value, op: &str) -> Result<Value> {
    let root = &s.root;
    let data = match op {
        "stage" | "unstage" => {
            let name = field(p, "path")?;
            let row = s.changes.iter().find(|r| r.path == name).context(GAP)?;
            ensure!(
                row.from.is_none() && row.staged != "U" && row.unstaged != "U",
                "Handle renames and conflicts externally."
            );
            ensure!(
                if op == "stage" {
                    !row.unstaged.is_empty()
                } else {
                    !row.staged.is_empty()
                },
                "{GAP}"
            );
            let working =
                if row.unstaged == "D" || row.staged == "D" && !root.join(name).try_exists()? {
                    ensure!(!root.join(name).try_exists()?, "{GAP}");
                    String::new()
                } else {
                    hash(files::read_path(root, name)?)
                };
            let mut query = p.clone();
            query["mode"] = json!(if op == "stage" { "unstaged" } else { "staged" });
            let diff = files::handle(root, root, "diff", &query)?;
            json!({"path":name,"working":working,"diff":diff["text"]})
        }
        "commit" => {
            ensure!(
                !s.branch.is_empty(),
                "Check out a branch before committing."
            );
            let message = field(p, "message")?;
            ensure!(message.len() < 12000, "Shorten the commit message.");
            let paths: Vec<_> = s
                .changes
                .iter()
                .filter(|r| !r.staged.is_empty())
                .map(|r| r.path.as_str())
                .collect();
            ensure!(!paths.is_empty(), "Stage your changes first.");
            ensure!(
                git(root, &["ls-files", "-u", "-z"])?.is_empty(),
                "Resolve conflicts first."
            );
            let mut working = BTreeMap::new();
            for name in &paths {
                let digest = if root.join(name).try_exists()? {
                    Some(hash(files::read_path(root, name)?))
                } else {
                    None
                };
                working.insert(name, digest);
            }
            let diff = git(
                root,
                &[
                    "diff",
                    "--cached",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--no-color",
                    "--find-renames",
                ],
            )?;
            ensure!(
                diff.len() <= MAX_FILE,
                "Staged diff exceeds 1 MiB. Split the commit."
            );
            json!({"paths":paths,"working":working,"diff":diff,"message":message})
        }
        "push" | "pr" => {
            ensure!(
                !s.branch.is_empty() && !s.head.is_empty(),
                "Check out a branch with a commit."
            );
            let url = origin(root)?;
            let remote = upstream(root, &url, &s.branch)?;
            if op == "pr" {
                let repo = github(&url)?;
                ensure!(
                    remote == s.head,
                    "Push this branch before opening a pull request."
                );
                let base = field(p, "base")?;
                git(root, &["check-ref-format", &format!("refs/heads/{base}")])?;
                ensure!(
                    !base.starts_with('-') && base != s.branch,
                    "Choose another base branch."
                );
                let oid = upstream(root, &url, base)?;
                ensure!(!oid.is_empty(), "Base branch missing on origin.");
                let existing = prs(root, repo, &s.branch)?;
                ensure!(
                    existing.as_array().is_some_and(Vec::is_empty),
                    "An open pull request already exists for this branch."
                );
                json!({"url":url,"repo":repo,"base":base,"baseOid":oid,"title":field(p,"title")?,"body":p["body"]})
            } else {
                ensure!(remote != s.head, "The remote already has this revision.");
                json!({"url":url,"remote":remote})
            }
        }
        _ => bail!("Unknown Git operation"),
    };
    plan(data, s, p, op)
}

pub(super) fn handle(
    dir: &Path,
    db: &Connection,
    root: &Path,
    action: &str,
    p: &Value,
) -> Result<Value> {
    let s = state(root)?;
    match action {
        "worktree" | "worktreePreview" => {
            return checkout(dir, db, &s, p, action.ends_with("Preview"))
        }
        "worktrees" => return worktrees(db, &s),
        "remove" => return remove(db, &s, p),
        "prs" => return prs(root, github(&origin(root)?)?, &s.branch),
        _ => {}
    }
    let op = action.strip_suffix("Preview").unwrap_or(action);
    let info = preview(&s, p, op)?;
    if action != op {
        return Ok(info);
    }
    ensure!(
        field(p, "token")? == info["token"] && s == state(root)?,
        "{GAP}"
    );
    match op {
        "stage" => {
            git(root, &["add", "--", field(p, "path")?])?;
        }
        "unstage" => {
            let name = field(p, "path")?;
            if s.head.is_empty() {
                git(root, &["rm", "--cached", "--", name])?;
            } else {
                git(root, &["restore", "--staged", "--", name])?;
            }
        }
        "commit" => {
            git(root, &["commit", "-m", field(p, "message")?])?;
        }
        "push" => {
            let url = field(&info, "url")?;
            ensure!(origin(root)? == url, "{GAP}");
            let spec = format!("{}:refs/heads/{}", s.head, s.branch);
            if let Err(e) = git(
                root,
                &[
                    "-c",
                    "push.followTags=false",
                    "push",
                    "--no-follow-tags",
                    "--",
                    url,
                    &spec,
                ],
            ) {
                match upstream(root, url, &s.branch) {
                    Ok(head) if head == s.head => return Ok(json!({"reconciled":true})),
                    Ok(head) => bail!(
                        "Push failed. Remote revision is {head:?}. Review before retrying. {e}"
                    ),
                    Err(_) => bail!("Push outcome unknown. Check origin before retrying. {e}"),
                }
            }
        }
        "pr" => {
            let repo = field(&info, "repo")?;
            let result = run(
                root,
                "gh",
                &[
                    "pr",
                    "create",
                    "--repo",
                    repo,
                    "--head",
                    &s.branch,
                    "--base",
                    field(p, "base")?,
                    "--title",
                    field(p, "title")?,
                    "--body",
                    p["body"].as_str().unwrap_or(""),
                ],
                false,
            );
            match result {
                Ok(url) => return Ok(json!({"url":url.trim()})),
                Err(e) => {
                    let list = prs(root, repo, &s.branch)
                        .context("Creation outcome unknown. Inspect GitHub before retrying.")?;
                    bail!("GitHub reported an error. Found {} open pull requests for this branch. Review before retrying. {e}",list.as_array().map_or(0,Vec::len));
                }
            }
        }
        _ => bail!("Unknown operation"),
    }
    Ok(json!({"ok":true}))
}
