use super::*;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufReader, Read},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Definition {
    pub name: String,
    pub exe: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub inputs: Vec<String>,
}

#[derive(Serialize)]
pub(super) struct Action {
    pub key: String,
    pub source: String,
    pub definition: Definition,
    pub executable: PathBuf,
    pub cwd: PathBuf,
    pub files: Vec<PathBuf>,
    pub revision: String,
    pub grant: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Step {
    pub key: String,
    pub revision: String,
    pub grant: String,
    pub gate: bool,
}

pub(super) fn root(path: &str) -> Result<String> {
    let path = Path::new(path);
    ensure!(
        path.is_absolute() && path.is_dir(),
        "Choose an existing project folder"
    );
    let canonical = path.canonicalize()?;
    Ok(canonical
        .to_str()
        .context("Project path must be Unicode")?
        .to_owned())
}

fn scoped(root: &Path, path: &Path) -> Result<PathBuf> {
    ensure!(path.starts_with(root), "Path outside project");
    let path = path.canonicalize()?;
    ensure!(path.starts_with(root), "Path outside project");
    Ok(path)
}

fn relative(name: &str) -> bool {
    !name.contains(':')
        && Path::new(name).components().all(|part| {
            matches!(
                part,
                std::path::Component::CurDir | std::path::Component::Normal(_)
            )
        })
}

fn contents(root: &Path, path: &Path) -> Result<Vec<u8>> {
    let path = scoped(root, path)?;
    ensure!(path.is_file(), "Expected a regular file");
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(65537).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 65536, "Action file exceeds 64 KiB");
    Ok(bytes)
}

fn definitions(root: &Path) -> Result<(Vec<Definition>, Vec<u8>)> {
    let file = root.join(".zero/actions.json");
    if !file.try_exists()? {
        return Ok((vec![], vec![]));
    }
    let source = contents(root, &file)?;
    let defs: Vec<Definition> = serde_json::from_slice(&source)?;
    ensure!(defs.len() <= 32, "At most 32 repository actions");
    let mut names = std::collections::HashSet::new();
    for def in &defs {
        ensure!(names.insert(&def.name), "Duplicate action name")
    }
    Ok((defs, source))
}

fn program(name: &str) -> Result<PathBuf> {
    let path = Path::new(name);
    let path = if path.is_absolute() {
        path.to_owned()
    } else {
        ensure!(
            path.file_name() == Some(path.as_os_str()),
            "Use an executable name or an absolute path"
        );
        let name = if path.extension().is_none() {
            path.with_extension("exe")
        } else {
            path.to_owned()
        };
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute())
            .map(|p| p.join(&name))
            .find(|p| p.is_file())
            .context("Executable missing from PATH")?
    }
    .canonicalize()?;
    ensure!(
        path.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("exe")),
        "Choose a Windows .exe program"
    );
    Ok(path)
}

fn digest_file(hash: &mut Sha256, path: &Path) -> Result<()> {
    let file = fs::File::open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= 512 * 1024 * 1024,
        "Expected a file up to 512 MiB"
    );
    let mut reader = BufReader::new(file);
    let mut digest = Sha256::new();
    std::io::copy(&mut reader, &mut digest)?;
    hash.update(serde_json::to_vec(path)?);
    hash.update(digest.finalize());
    Ok(())
}

fn resolve(
    db: &Connection,
    project: &str,
    def: Definition,
    source: &str,
    raw: &[u8],
) -> Result<Action> {
    label(&def.name)?;
    ensure!(
        def.args.len() <= 64 && def.inputs.len() <= 16 && serde_json::to_vec(&def)?.len() <= 16384,
        "Action exceeds size limit"
    );
    ensure!(
        !def.args.iter().any(|s| s.contains('\0')),
        "Invalid argument"
    );
    let root = Path::new(project);
    ensure!(relative(&def.folder), "Use a project-relative folder");
    ensure!(
        source != "Repository"
            || (relative(&def.exe) && Path::new(&def.exe).file_name() == Some(def.exe.as_ref())),
        "Repository programs must be .exe names on PATH"
    );
    ensure!(
        !def.exe.starts_with(['\\', '/']),
        "Network and device paths aren't supported"
    );
    let cwd = scoped(root, &root.join(&def.folder))?;
    ensure!(cwd.is_dir(), "Missing action folder");
    let executable = program(&def.exe)?;
    let key = format!("{source}/{}", def.name);
    let mut hash = Sha256::new();
    hash.update(serde_json::to_vec(&(project, &key, &cwd, &def))?);
    hash.update(Sha256::digest(raw));
    digest_file(&mut hash, &executable)?;
    let mut files = Vec::new();
    for input in &def.inputs {
        ensure!(relative(input), "Use project-relative input paths");
        files.push(scoped(root, &cwd.join(input))?);
    }
    // Bind direct script arguments and common package scripts even without explicit inputs.
    for arg in def.args.iter().map(String::as_str).chain(["package.json"]) {
        if arg.is_empty() || arg.starts_with('-') || arg.contains(['\n', '\r']) || !relative(arg) {
            continue;
        }
        let path = cwd.join(arg);
        if path.is_file() {
            files.push(scoped(root, &path)?);
        }
    }
    files.sort();
    files.dedup();
    for path in &files {
        digest_file(&mut hash, path)?
    }
    let revision = format!("{:x}", hash.finalize());
    let grant = db
        .query_row(
            "SELECT token FROM grants WHERE project=? AND key=? AND revision=?",
            params![project, key, revision],
            |r| r.get(0),
        )
        .optional()?;
    Ok(Action {
        key,
        source: source.into(),
        definition: def,
        executable,
        cwd,
        files,
        revision,
        grant,
    })
}

pub(super) fn list(db: &Connection, project: &str) -> Result<(Vec<Action>, Vec<Value>)> {
    // Only revoke tokens observed before the scan. A concurrent review may
    // already have approved a newer revision by the time hashing finishes.
    let prior = db
        .prepare("SELECT key,token FROM grants WHERE project=?")?
        .query_map([project], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut actions = vec![];
    let mut errors = vec![];
    let mut add = |def: Definition, source: &str, raw: &[u8]| {
        let name = def.name.clone();
        match resolve(db, project, def, source, raw) {
            Ok(action) => actions.push(action),
            Err(err) => errors.push(json!({"source":source,"name":name,"message":err.to_string()})),
        }
    };
    for row in db
        .prepare("SELECT body FROM local_actions WHERE project=? ORDER BY name")?
        .query_map([project], |r| r.get::<_, String>(0))?
    {
        add(serde_json::from_str(&row?)?, "Local", &[]);
    }
    match definitions(Path::new(project)) {
        Ok((defs, bytes)) => {
            for def in defs {
                add(def, "Repository", &bytes)
            }
        }
        Err(err) => errors.push(
            json!({"source":"Repository","name":".zero/actions.json","message":err.to_string()}),
        ),
    }
    for (key, token) in prior {
        if !actions
            .iter()
            .any(|a| a.key == key && a.grant.as_ref() == Some(&token))
        {
            revoke_token(db, project, &key, &token)?;
        }
    }
    Ok((actions, errors))
}

fn revoke_token(db: &Connection, project: &str, key: &str, token: &str) -> Result<()> {
    db.execute(
        "DELETE FROM grants WHERE project=? AND key=? AND token=?",
        params![project, key, token],
    )?;
    Ok(())
}

fn current(db: &Connection, project: &str, key: &str, revision: &str) -> Result<Action> {
    ensure!(root(project)? == project, "The project moved");
    let action = if let Some(name) = key.strip_prefix("Local/") {
        let raw: String = db.query_row(
            "SELECT body FROM local_actions WHERE project=? AND name=?",
            params![project, name],
            |r| r.get(0),
        )?;
        resolve(db, project, serde_json::from_str(&raw)?, "Local", &[])?
    } else {
        let name = key.strip_prefix("Repository/").context("Unknown source")?;
        let (defs, raw) = definitions(Path::new(project))?;
        let def = defs
            .into_iter()
            .find(|d| d.name == name)
            .context("Action removed")?;
        resolve(db, project, def, "Repository", &raw)?
    };
    ensure!(
        action.revision == revision,
        "{key} changed. Refresh and review it again."
    );
    Ok(action)
}

pub(super) fn checked(db: &Connection, project: &str, step: &Step) -> Result<Action> {
    let a = match current(db, project, &step.key, &step.revision) {
        Ok(action) => action,
        Err(error) => {
            revoke_token(db, project, &step.key, &step.grant)?;
            return Err(error);
        }
    };
    ensure!(
        a.grant.as_ref() == Some(&step.grant),
        "Review {} before running",
        step.key
    );
    Ok(a)
}

pub(super) fn save(db: &Connection, project: &str, def: Definition) -> Result<()> {
    let a = resolve(db, project, def, "Local", &[])?;
    db.execute(
        "INSERT INTO local_actions(project,name,body) VALUES(?,?,?)",
        params![
            project,
            a.definition.name,
            serde_json::to_string(&a.definition)?
        ],
    )
    .context("Choose an unused action name")?;
    Ok(())
}

pub(super) fn trust(db: &Connection, project: &str, key: &str, revision: &str) -> Result<()> {
    current(db, project, key, revision)?;
    db.execute(
        "INSERT OR REPLACE INTO grants VALUES(?,?,?,?)",
        params![project, key, revision, id()],
    )?;
    Ok(())
}

pub(super) fn skills(project: &str) -> Vec<Value> {
    let mut skills = vec![];
    let mut roots = vec![
        PathBuf::from(project).join(".agents/skills"),
        PathBuf::from(project).join(".codex/skills"),
    ];
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let home = PathBuf::from(home);
        roots.push(home.join(".agents/skills"));
        roots.push(
            std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".codex"))
                .join("skills"),
        );
    }
    for folder in roots {
        let Ok(dir) = folder.canonicalize() else {
            continue;
        };
        if folder.starts_with(project) && !dir.starts_with(project) {
            continue;
        }
        let Ok(entries) = dir.read_dir() else {
            continue;
        };
        for entry in entries.take(128).flatten() {
            let Ok(path) = scoped(&dir, &entry.path().join("SKILL.md")) else {
                continue;
            };
            if path.is_file() {
                skills.push(json!({"name":entry.file_name().to_string_lossy(),"path":path}));
            }
        }
    }
    skills.sort_by_key(|s| s["name"].to_string());
    skills
}
