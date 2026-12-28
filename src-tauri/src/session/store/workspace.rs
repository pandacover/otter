use super::*;
use crate::session::{native_tools::STUDIO_TOOLS_VERSION, permissions, speed};

fn project_row(row: &Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "id":row.get::<_,String>("id")?,
        "name":row.get::<_,String>("name")?,
        "cwd":row.get::<_,String>("cwd")?,
        "scratch":row.get::<_,bool>("scratch")?,
        "pinned":row.get::<_,bool>("pinned")?,
    }))
}

fn thread_row(row: &Row<'_>) -> rusqlite::Result<Value> {
    let mut value = decode(row, "extra")?;
    for (key, column) in [
        ("id", "id"),
        ("projectId", "project_id"),
        ("title", "title"),
        ("cwd", "cwd"),
        ("status", "status"),
        ("model", "model"),
        ("effort", "effort"),
        ("parentId", "parent_id"),
        ("nativeId", "native_id"),
        ("draft", "draft"),
    ] {
        value[key] = Value::from(row.get::<_, Option<String>>(column)?);
    }
    value["readOnly"] = row.get::<_, bool>("read_only")?.into();
    value["permission"] = json!(permissions::mode(&value));
    if value["serviceTier"].is_null() {
        value["serviceTier"] = json!("default");
    }
    value["permissionLocked"] =
        json!(row.get::<_, bool>("inherited_read_only")? || row.get::<_, bool>("parent_locked")?);
    value["pinned"] = row.get::<_, bool>("pinned")?.into();
    value["archived"] = row.get::<_, bool>("archived")?.into();
    value["updated"] = row.get::<_, i64>("updated")?.into();
    value["revision"] = row.get::<_, i64>("revision")?.into();
    value["attachments"] = decode(row, "attachments")?;
    Ok(value)
}

pub(super) fn editable(thread: &Value) -> bool {
    matches!(
        thread["status"].as_str(),
        Some("idle" | "completed" | "stopped" | "failed" | "partial")
    ) && thread["goal"]["status"] != "active"
        && thread["checkpointPending"] != true
}

impl Store {
    pub(super) fn permission_default(&self, p: &Value) -> Result<Value> {
        let scope = if p["projectId"].is_null() {
            ""
        } else {
            key(p, "projectId")?
        };
        if !scope.is_empty() {
            self.lookup_project(scope)?;
        }
        if p["permission"].is_null() {
            self.db
                .execute("DELETE FROM permission_defaults WHERE scope=?", [scope])?;
        } else {
            let mode = key(p, "permission")?;
            ensure!(permissions::valid(mode), "Unknown permission mode.");
            self.db.execute(
                "INSERT OR REPLACE INTO permission_defaults(scope,mode) VALUES(?,?)",
                [scope, mode],
            )?;
        }
        Ok(Value::Null)
    }

    pub(super) fn lookup(&self, id: &str) -> Result<Value> {
        self.db
            .query_row("SELECT t.*, EXISTS(SELECT 1 FROM threads parent WHERE parent.id=t.parent_id AND parent.read_only) AS parent_locked FROM threads t WHERE t.id=?", [id], thread_row)
            .optional()?
            .context("Thread no longer exists.")
    }

    fn lookup_project(&self, id: &str) -> Result<Value> {
        self.db
            .query_row("SELECT * FROM projects WHERE id=?", [id], project_row)
            .optional()?
            .context("Project no longer exists.")
    }

    pub(super) fn snapshot(&self) -> Result<Value> {
        let projects = self
            .db
            .prepare("SELECT * FROM projects ORDER BY pinned DESC,updated DESC,rowid DESC")?
            .query_map([], project_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let threads = self
            .db
            .prepare(
                "SELECT t.*, EXISTS(SELECT 1 FROM threads parent WHERE parent.id=t.parent_id AND parent.read_only) AS parent_locked,
                 (SELECT substr(m.text,1,120) FROM messages m
                 WHERE m.thread_id=t.id AND m.role='assistant' AND m.text<>''
                 ORDER BY m.seq DESC LIMIT 1) AS preview,
                 t.status='idle' AND t.title='New task' AND t.native_id IS NULL
                 AND t.parent_id IS NULL AND NOT t.archived AND NOT t.pinned
                 AND json_remove(t.extra,'$.permission','$.plan')='{}' AND NOT EXISTS(SELECT 1 FROM messages WHERE thread_id=t.id)
                 AND NOT EXISTS(SELECT 1 FROM stashes WHERE thread_id=t.id) AS placeholder
                 FROM threads t ORDER BY t.pinned DESC,t.updated DESC,t.rowid DESC",
            )?
            .query_map([], |row| {
                let mut thread = thread_row(row)?;
                thread["preview"] = row.get::<_, Option<String>>("preview")?.into();
                thread["placeholder"] = row.get::<_, bool>("placeholder")?.into();
                Ok(thread)
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let active: Option<String> =
            self.db
                .query_row("SELECT active_id FROM selection", [], |r| r.get(0))?;
        let mut result = json!({"activeId":active});
        let mut defaults = json!({});
        let mut rows = self
            .db
            .prepare("SELECT scope,mode FROM permission_defaults")?;
        for pair in rows.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })? {
            let (scope, mode) = pair?;
            defaults[scope] = json!(mode);
        }
        result["permissionDefaults"] = defaults;
        result["projects"] = Value::Array(projects);
        result["threads"] = Value::Array(threads);
        Ok(result)
    }

    pub(super) fn project(&mut self, p: &Value) -> Result<Value> {
        let id = Uuid::new_v4().to_string();
        let scratch = flag(p, "scratch", false)?;
        let path = if scratch {
            let name = label(p, "name", "Scratch")?;
            let slug: String = name
                .chars()
                .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
                .take(24)
                .collect();
            let root = self.dir.join("scratch");
            fs::create_dir_all(&root)?;
            let path = root.join(format!("{slug}-{}", &id[..12]));
            fs::create_dir(&path)?;
            path
        } else {
            PathBuf::from(key(p, "cwd")?)
        };
        let cwd = canonical_directory(&path)?;
        if let Some(existing) = self
            .db
            .query_row("SELECT id FROM projects WHERE cwd=?", [&cwd], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
        {
            let mut update = p.clone();
            update["projectId"] = Value::String(existing);
            update["scratch"] = false.into();
            return self.update_project(&update);
        }
        let fallback = if scratch {
            "Scratch"
        } else {
            Path::new(&cwd)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&cwd)
        };
        let name = label(p, "name", fallback)?;
        if let Err(e) = self.db.execute(
            "INSERT INTO projects(id,name,cwd,scratch,updated)
            VALUES(?,?,?,?,?)",
            params![id, name, cwd, scratch, now()],
        ) {
            // remove_dir only succeeds while this newly created folder is empty.
            if scratch {
                let _ = fs::remove_dir(&path);
            }
            return Err(e.into());
        }
        self.lookup_project(&id)
    }

    pub(super) fn update_project(&mut self, p: &Value) -> Result<Value> {
        let id = key(p, "projectId")?;
        let old = self.lookup_project(id)?;
        let name = label(p, "name", key(&old, "name")?)?;
        let pinned = flag(p, "pinned", old["pinned"] == true)?;
        let scratch = flag(p, "scratch", old["scratch"] == true)?;
        let original = key(&old, "cwd")?;
        let cwd = if p["cwd"].is_null() {
            original.to_owned()
        } else {
            canonical_directory(Path::new(key(p, "cwd")?))?
        };
        ensure!(
            !scratch || (old["scratch"] == true && cwd == original),
            "Promote a scratch folder before changing its location."
        );
        let tx = self.db.transaction()?;
        if cwd != original {
            let busy = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM threads WHERE project_id=? AND
                (status IN ('starting','running','waiting','stopping','needsReview')
                OR json_extract(extra,'$.checkpointPending')=1
                OR json_extract(extra,'$.goal.status')='active'))",
                [id],
                |r| r.get::<_, bool>(0),
            )?;
            ensure!(
                !busy,
                "Resolve active and interrupted tasks before moving a project."
            );
            // Worktrees have separate destinations that remain bound to their original paths.
            tx.execute(
                "UPDATE threads SET cwd=? WHERE project_id=? AND cwd=?",
                params![cwd, id, original],
            )?;
        }
        tx.execute(
            "UPDATE projects SET name=?,pinned=?,scratch=?,cwd=?,updated=? WHERE id=?",
            params![name, pinned, scratch, cwd, now(), id],
        )?;
        tx.commit()?;
        self.lookup_project(id)
    }

    pub(super) fn create(&mut self, p: &Value, linked: bool) -> Result<Value> {
        let project_id = key(p, "projectId")?;
        let project = self.lookup_project(project_id)?;
        let project_path = key(&project, "cwd")?;
        let cwd = canonical_directory(Path::new(p["cwd"].as_str().unwrap_or(project_path)))?;
        let native = p["nativeId"].as_str();
        let parent = p["parentId"].as_str();
        ensure!(
            linked || (parent.is_none() && native.is_none() && cwd == project_path),
            "Create a new project for this folder or start a fork."
        );
        let inherited = if let Some(parent_id) = parent {
            let base = self.lookup(parent_id)?;
            ensure!(
                base["projectId"] == project_id,
                "Choose a parent in the same project."
            );
            base["readOnly"] == true
        } else {
            false
        };
        let permission = if inherited || flag(p, "readOnly", false)? {
            "readOnly".to_string()
        } else if let Some(mode) = p["permission"].as_str() {
            mode.to_owned()
        } else if linked || p["readOnly"].is_boolean() {
            "edits".to_string()
        } else {
            self.db.query_row("SELECT mode FROM permission_defaults WHERE scope IN ('',?) ORDER BY scope DESC LIMIT 1",
                [project_id], |r| r.get::<_,String>(0)).optional()?.unwrap_or_else(|| "edits".into())
        };
        ensure!(permissions::valid(&permission), "Unknown permission mode.");
        let read_only = permission == "readOnly";
        let id = Uuid::new_v4().to_string();
        let title = label(p, "title", "New task")?;
        let mut extra = json!({"permission":permission,"plan":flag(p,"plan",false)?});
        // Leave Standard implicit so empty tasks remain reusable placeholders.
        let tier = speed::selection(p, &Value::Null)?;
        if tier != "default" {
            extra["serviceTier"] = json!(tier);
        }
        if linked && native.is_some() {
            if let Some(turn) = p["forkTurnId"].as_str() {
                extra["forkTurnId"] = json!(turn);
            }
            if matches!(
                p["dynamicToolsVersion"].as_u64(),
                Some(1..=STUDIO_TOOLS_VERSION)
            ) {
                extra["dynamicToolsVersion"] = p["dynamicToolsVersion"].clone();
            }
        }
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT INTO threads(id,project_id,title,cwd,native_id,model,effort,parent_id,
            read_only,inherited_read_only,updated,extra) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
            params![
                id,
                project_id,
                title,
                cwd,
                native,
                p["model"].as_str(),
                p["effort"].as_str(),
                parent,
                read_only,
                inherited,
                now(),
                extra.to_string()
            ],
        )?;
        if linked || flag(p, "activate", true)? {
            tx.execute("UPDATE selection SET active_id=?", [&id])?;
        }
        tx.execute(
            "UPDATE projects SET updated=? WHERE id=?",
            params![now(), project_id],
        )?;
        tx.commit()?;
        self.lookup(&id)
    }

    pub(super) fn update(&mut self, p: &Value) -> Result<Value> {
        let id = key(p, "threadId")?;
        let old = self.lookup(id)?;
        let title = label(p, "title", key(&old, "title")?)?;
        let pinned = flag(p, "pinned", old["pinned"] == true)?;
        let archived = flag(p, "archived", old["archived"] == true)?;
        if archived && old["archived"] != true {
            ensure!(
                editable(&old),
                "Stop this task or resolve its outcome before archiving."
            );
        }
        let permission = match p["permission"].as_str() {
            Some(mode) => mode,
            None if p["readOnly"].is_boolean() && old["readOnly"] != p["readOnly"] => {
                if p["readOnly"] == true {
                    "readOnly"
                } else {
                    "edits"
                }
            }
            None => permissions::mode(&old),
        };
        ensure!(permissions::valid(permission), "Unknown permission mode.");
        let read_only = permission == "readOnly";
        let plan = flag(p, "plan", old["plan"] == true)?;
        let model = p.get("model").unwrap_or(&old["model"]).as_str();
        let effort = p.get("effort").unwrap_or(&old["effort"]).as_str();
        let tier = speed::selection(p, &old)?;
        if old["permission"] != permission
            || plan != (old["plan"] == true)
            || model != old["model"].as_str()
            || effort != old["effort"].as_str()
            || tier != old["serviceTier"]
        {
            ensure!(
                editable(&old),
                "Wait for the run to finish before changing options."
            );
            if !read_only {
                ensure!(
                    old["permissionLocked"] != true,
                    "This task inherits read-only access from its parent."
                );
            }
        }
        self.db.execute(
            "UPDATE threads SET title=?,pinned=?,archived=?,read_only=?,model=?,effort=?,
             extra=json_patch(extra,?)
            WHERE id=?",
            params![
                title,
                pinned,
                archived,
                read_only,
                model,
                effort,
                json!({"permission":permission,"plan":plan,"serviceTier":(tier != "default").then_some(tier)}).to_string(),
                id
            ],
        )?;
        self.lookup(id)
    }
}
