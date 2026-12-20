use super::*;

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
}

impl Store {
    pub(super) fn lookup(&self, id: &str) -> Result<Value> {
        self.db
            .query_row("SELECT * FROM threads WHERE id=?", [id], thread_row)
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
            .prepare("SELECT * FROM threads ORDER BY pinned DESC,updated DESC,rowid DESC")?
            .query_map([], thread_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let active: Option<String> =
            self.db
                .query_row("SELECT active_id FROM selection", [], |r| r.get(0))?;
        let mut result = json!({"activeId":active});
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
        let read_only = inherited || flag(p, "readOnly", false)?;
        let id = Uuid::new_v4().to_string();
        let title = label(p, "title", "New task")?;
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT INTO threads(id,project_id,title,cwd,native_id,model,effort,parent_id,
            read_only,inherited_read_only,updated) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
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
                now()
            ],
        )?;
        tx.execute("UPDATE selection SET active_id=?", [&id])?;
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
        let read_only = flag(p, "readOnly", old["readOnly"] == true)?;
        let model = p.get("model").unwrap_or(&old["model"]).as_str();
        let effort = p.get("effort").unwrap_or(&old["effort"]).as_str();
        if old["readOnly"] != read_only
            || model != old["model"].as_str()
            || effort != old["effort"].as_str()
        {
            ensure!(
                editable(&old),
                "Wait for the run to finish before changing options."
            );
            if !read_only {
                let locked=self.db.query_row("SELECT inherited_read_only OR EXISTS(
                    SELECT 1 FROM threads parent WHERE parent.id=threads.parent_id AND parent.read_only
                    ) FROM threads WHERE id=?",[id],|r|r.get::<_,bool>(0))?;
                ensure!(
                    !locked,
                    "This task inherits read-only access from its parent."
                );
            }
        }
        self.db.execute(
            "UPDATE threads SET title=?,pinned=?,archived=?,read_only=?,model=?,effort=?
            WHERE id=?",
            params![title, pinned, archived, read_only, model, effort, id],
        )?;
        self.lookup(id)
    }
}
