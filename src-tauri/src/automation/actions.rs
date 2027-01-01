use super::*;
use std::{fs, io::Read};

#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Icon {
    #[default]
    Play,
    Test,
    Lint,
    Configure,
    Build,
    Debug,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Definition {
    pub name: String,
    pub command: String,
    #[serde(default)]
    icon: Icon,
    #[serde(default)]
    run_on_worktree_create: bool,
    #[serde(default)]
    run_on_settle: bool,
    #[serde(default)]
    stop_on_settle: bool,
    #[serde(default = "async_default")]
    r#async: bool,
    #[serde(
        default,
        deserialize_with = "preview",
        skip_serializing_if = "Option::is_none"
    )]
    preview_url: Option<String>,
    #[serde(default)]
    auto_open_preview: bool,
}

fn async_default() -> bool {
    true
}

fn preview<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

impl Definition {
    fn normalize(mut self) -> Result<Self> {
        self.name = self.name.trim().to_owned();
        self.command = self.command.trim().to_owned();
        ensure!(!self.name.is_empty(), "Name is required.");
        ensure!(!self.command.is_empty(), "Command is required.");
        // Invisible direction overrides and control characters can disguise what will run.
        for text in [&self.name, &self.command] {
            ensure!(
                !text
                    .chars()
                    .any(|c| (c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
                        || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')),
                "Action contains unsupported control characters"
            );
        }
        if let Some(url) = &mut self.preview_url {
            *url = url.trim().to_owned();
            ensure!(!url.is_empty(), "Preview URL cannot be blank");
        } else {
            self.auto_open_preview = false;
        }
        if !self.run_on_worktree_create {
            self.r#async = true;
        }
        Ok(self)
    }
}

#[derive(Serialize)]
pub(super) struct Action {
    pub key: String,
    pub definition: Definition,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Step {
    pub key: String,
    pub name: String,
    pub command: String,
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

// Strip comments outside strings, replacing them with whitespace so tokens
// cannot join. Hold the last comma until the next non-whitespace byte.
fn jsonc(source: &str) -> Result<Vec<u8>> {
    let mut bytes = source.trim_start_matches('\u{feff}').bytes().peekable();
    let mut out = Vec::with_capacity(source.len());
    let mut previous = None;
    let mut comma = None;
    while let Some(b) = bytes.next() {
        if b == b'/' && bytes.peek() == Some(&b'/') {
            for c in bytes.by_ref() {
                if matches!(c, b'\r' | b'\n') {
                    break;
                }
            }
            out.push(b' ');
            continue;
        }
        if b == b'/' && bytes.peek() == Some(&b'*') {
            bytes.next();
            loop {
                if bytes.next().context("Unclosed comment")? == b'*' && bytes.peek() == Some(&b'/')
                {
                    bytes.next();
                    break;
                }
            }
            out.push(b' ');
            continue;
        }
        if !b.is_ascii_whitespace() {
            if let Some(at) = comma.take() {
                if matches!(b, b']' | b'}') {
                    out[at] = b' ';
                }
            }
            if b == b',' && !matches!(previous, None | Some(b'[' | b'{' | b',')) {
                comma = Some(out.len());
            }
            previous = Some(b);
        }
        out.push(b);
        if b == b'"' {
            loop {
                let c = bytes.next().context("Unclosed string")?;
                out.push(c);
                match c {
                    b'\\' => out.push(bytes.next().context("Incomplete escape")?),
                    b'"' => break,
                    _ => {}
                }
            }
        }
    }
    Ok(out)
}

fn definitions(root: &Path) -> Result<Vec<Definition>> {
    let file = root.join("t3.json");
    if !file.try_exists()? {
        return Ok(vec![]);
    }
    let file = scoped(root, &file)?;
    ensure!(file.is_file(), "Expected a regular file");
    let mut source = String::new();
    fs::File::open(file)?
        .take(1_048_577)
        .read_to_string(&mut source)?;
    ensure!(source.len() <= 1_048_576, "t3.json exceeds 1 MiB");
    let value: Value = serde_json::from_slice(&jsonc(&source)?)?;
    let fields = value.as_object().context("Expected a project object")?;
    for (key, max) in [("iconPath", 512), ("worktreeSparsePatternsPath", 512)] {
        if let Some(path) = fields.get(key) {
            let path = path.as_str().context("Expected a path")?;
            ensure!(
                !path.trim().is_empty() && path.encode_utf16().count() <= max,
                "Invalid {key}"
            );
        }
    }
    if let Some(mode) = fields.get("defaultThreadEnvMode") {
        ensure!(
            matches!(mode.as_str(), Some("worktree" | "local")),
            "Invalid thread mode"
        );
    }
    if let Some(mode) = fields.get("worktreeSubmodules") {
        ensure!(
            matches!(mode.as_str(), Some("none" | "top-level" | "recursive")),
            "Invalid submodule mode"
        );
    }
    if let Some(schema) = fields.get("$schema") {
        ensure!(schema.is_string(), "Invalid schema URL");
    }
    if let Some(ignore) = fields.get("ignoreRepositories") {
        ensure!(
            ignore
                .as_array()
                .is_some_and(|a| a.iter().all(Value::is_string)),
            "Expected repository paths"
        );
    }
    if let Some(layout) = fields.get("worktreeLayout") {
        for key in ["create", "remove"] {
            if key == "create" || layout.get(key).is_some() {
                let cmd = field(layout, key)?;
                ensure!(
                    !cmd.trim().is_empty() && cmd.encode_utf16().count() <= 4096,
                    "Invalid worktree command"
                );
            }
        }
    }
    let Some(scripts) = fields.get("scripts") else {
        return Ok(vec![]);
    };
    let scripts = scripts.as_array().context("Expected a scripts array")?;
    ensure!(scripts.len() <= 50, "At most 50 scripts");
    scripts
        .iter()
        .map(|v| Definition::deserialize(v)?.normalize())
        .collect()
}

pub(super) fn list(db: &Connection, project: &str) -> Result<Value> {
    let mut actions = Vec::new();
    for row in db
        .prepare("SELECT id, body FROM scripts WHERE project=? ORDER BY rowid")?
        .query_map([project], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
    {
        let (key, body) = row?;
        actions.push(Action {
            key,
            definition: serde_json::from_str(&body)?,
        });
    }
    let (mut imports, error) = match definitions(Path::new(project)) {
        Ok(defs) => (defs, None),
        Err(e) => (vec![], Some(e.to_string())),
    };
    imports.retain(|d| {
        !actions.iter().any(|a| {
            a.definition.name.to_lowercase() == d.name.to_lowercase()
                || a.definition.command == d.command
        })
    });
    Ok(json!({"actions":actions,"imports":imports,"error":error}))
}

// A plan can refer only to a user-saved action. Never resolve commands from
// repository files by name, even after a restart or while awaiting approval.
pub(super) fn checked(db: &Connection, project: &str, step: &Step) -> Result<()> {
    ensure!(root(project)? == project, "The project moved");
    let raw: String = db
        .query_row(
            "SELECT body FROM scripts WHERE project=? AND id=?",
            params![project, step.key],
            |r| r.get(0),
        )
        .optional()?
        .context("Action removed. Review the workflow.")?;
    let def = serde_json::from_str::<Definition>(&raw)?.normalize()?;
    ensure!(
        def.command == step.command && def.name == step.name,
        "Action changed. Review the command again."
    );
    Ok(())
}

pub(super) fn save(
    db: &Connection,
    project: &str,
    key: Option<&str>,
    def: Definition,
) -> Result<()> {
    let def = def.normalize()?;
    let body = serde_json::to_string(&def)?;
    if let Some(key) = key {
        ensure!(
            db.execute(
                "UPDATE scripts SET name=?, body=? WHERE project=? AND id=?",
                params![def.name, body, project, key],
            )? == 1,
            "Action no longer exists"
        );
        jobs::pause_changed(db, project, key)?;
    } else {
        db.execute(
            "INSERT INTO scripts(id,project,name,body) VALUES(?,?,?,?)",
            params![id(), project, def.name, body],
        )
        .context("Choose an unused action name")?;
    }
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
