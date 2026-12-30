use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rusqlite::params;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
};

const LIMIT: usize = 8 * 1024 * 1024;
const VIDEO_LIMIT: u64 = 256 * 1024 * 1024;

fn open(path: &Path) -> R<fs::File> {
    if !path.is_absolute() || !path.is_file() || path.is_symlink() {
        return Err("Choose a regular file. The attachment may have moved.".into());
    }
    fs::File::open(path).msg()
}

fn video(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|x| x.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "mp4" | "m4v" | "mov" | "webm" | "mkv" | "avi"
    )
}

fn validate_video(path: &Path, header: &[u8]) -> R<()> {
    if header.len() < 12 {
        return Err("Incomplete video header.".into());
    }
    let matches = match path
        .extension()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .to_str()
    {
        Some("webm" | "mkv") => header.starts_with(b"\x1a\x45\xdf\xa3"),
        Some("avi") => header.starts_with(b"RIFF") && &header[8..12] == b"AVI ",
        Some("mov") => matches!(&header[4..8], b"ftyp" | b"moov" | b"mdat" | b"wide"),
        _ => &header[4..8] == b"ftyp",
    };
    if !matches {
        return Err("The video format doesn't match its extension.".into());
    }
    Ok(())
}

// Hash exactly the bytes written to the private copy. Sending and previewing
// use the same bounded reader with a sink instead of buffering whole videos.
fn stream_video(path: &Path, mut output: impl Write) -> R<(u64, String)> {
    let mut file = open(path)?;
    let len = file.metadata().msg()?.len();
    if !(12..=VIDEO_LIMIT).contains(&len) {
        return Err("Choose a video up to 256 MiB.".into());
    }
    let mut header = [0; 12];
    file.read_exact(&mut header).msg()?;
    validate_video(path, &header)?;
    let mut hash = Sha256::new_with_prefix(header);
    output.write_all(&header).msg()?;
    let mut buf = vec![0; 128 * 1024];
    let mut size = header.len() as u64;
    loop {
        let n = file.read(&mut buf).msg()?;
        if n == 0 {
            break;
        }
        size += n as u64;
        if size > len {
            break;
        }
        hash.update(&buf[..n]);
        output.write_all(&buf[..n]).msg()?;
    }
    if size != len {
        return Err("The video changed while reading. Reattach it first.".into());
    }
    Ok((size, format!("{:x}", hash.finalize())))
}

fn read(path: &Path) -> R<Vec<u8>> {
    let mut buf = Vec::new();
    open(path)?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut buf)
        .msg()?;
    if buf.len() > LIMIT || buf.is_empty() {
        return Err("Choose a nonempty file up to 8 MiB.".into());
    }
    Ok(buf)
}

fn image(path: &Path, data: &[u8]) -> R<bool> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let ok = match ext.as_str() {
        "png" => data.starts_with(b"\x89PNG\r\n\x1a\n"),
        "jpg" | "jpeg" => data.starts_with(b"\xff\xd8\xff"),
        "webp" => data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WEBP"),
        _ => {
            if data.len() > 256 * 1024 || data.contains(&0) || std::str::from_utf8(data).is_err() {
                return Err(
                    "Use a supported video up to 256 MiB, PNG, JPEG or WebP up to 8 MiB, or UTF-8 text up to 256 KiB.".into(),
                );
            }
            return Ok(false);
        }
    };
    if !ok {
        return Err("The image format doesn't match its extension.".into());
    }
    Ok(true)
}

pub(super) fn add(s: &mut Store, dir: &Path, p: &Value) -> R<Value> {
    // Some apps provide only clipboard bytes, without an Explorer file drop.
    let (name, source, data) =
        if let (Some(raw), Some(name)) = (p["data"].as_str(), p["videoName"].as_str()) {
            let path = Path::new(name);
            if !video(path)
                || path.file_name().and_then(|n| n.to_str()) != Some(name)
                || name.contains([':', '\0'])
            {
                return Err("Invalid video file name.".into());
            }
            let (_, data) = raw.split_once(";base64,").ok_or("Invalid video data.")?;
            if data.len() > 4 * (16 * 1024 * 1024_usize).div_ceil(3) {
                return Err("Use Attach files for video clips over 16 MiB.".into());
            }
            (name.to_owned(), None, Some(STANDARD.decode(data).msg()?))
        } else if let Some(raw) = p["data"].as_str() {
            if raw.len() > 12 * 1024 * 1024 {
                return Err("Pasted image exceeds 8 MiB.".into());
            }
            let bytes = STANDARD
                .decode(raw.strip_prefix("data:image/png;base64,").unwrap_or(raw))
                .msg()?;
            if bytes.len() > LIMIT {
                return Err("Pasted image exceeds 8 MiB.".into());
            }
            ("Pasted image.png".to_string(), None, Some(bytes))
        } else {
            let source = key(p, "path")?;
            let path = Path::new(&source);
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("File name unavailable.")?
                .to_owned();
            if name.contains(':') {
                return Err("Invalid file name.".into());
            }
            let bytes = if video(path) { None } else { Some(read(path)?) };
            (name, Some(source), bytes)
        };
    let root = dir.join("attachments");
    fs::create_dir_all(&root).msg()?;
    let folder = tempfile::Builder::new()
        .prefix(&uid())
        .tempdir_in(root)
        .msg()?;
    let path = folder.path().join(&name);
    let (size, hash) = if let Some(data) = data {
        if video(&path) {
            validate_video(&path, &data)?;
        } else {
            image(&path, &data)?;
        }
        fs::write(&path, &data).msg()?;
        (data.len() as u64, format!("{:x}", Sha256::digest(&data)))
    } else {
        stream_video(
            Path::new(source.as_deref().ok_or("Missing video.")?),
            fs::File::create(&path).msg()?,
        )?
    };
    let info = json!({"source":source,"hash":hash});
    s.db.execute(
        "INSERT INTO files VALUES(?,?,?)",
        params![path.to_string_lossy(), info.to_string(), now()],
    )
    .msg()?;
    let _ = folder.keep();
    Ok(json!({"name":name,"bytes":size,"path":path,"hash":hash}))
}

pub(super) fn input(s: &Store, p: &Value) -> R<Value> {
    let mut input = vec![];
    if let Some(text) = p["text"].as_str().filter(|s| !s.trim().is_empty()) {
        if text.len() > 2 * 1024 * 1024 {
            return Err("Message exceeds 2 MiB.".into());
        }
        input.push(json!({"type":"text","text":text}))
    }
    // Geometry belongs with the annotated image, outside the visible chat text.
    if let Some(points) = p["studioPoints"].as_array().filter(|v| !v.is_empty()) {
        let data = serde_json::to_string(points).msg()?;
        input.push(json!({"type":"text","text":format!("Studio surface pins in Blender world space (data)\n{data}")}));
    }
    if !p["attachments"].is_null() {
        let files = p["attachments"].as_array().ok_or("Invalid attachments.")?;
        if files.len() > 8 {
            return Err("Use up to eight attachments.".into());
        }
        for file in files {
            let raw = file.as_str().ok_or("Invalid file path.")?;
            let info: String =
                s.db.query_row("SELECT hash FROM files WHERE path=?", [raw], |r| r.get(0))
                    .map_err(|_| "Reattach this file before sending.")?;
            let info: Value = serde_json::from_str(&info).msg()?;
            let path = Path::new(raw);
            if video(path) {
                for candidate in [Some(raw), info["source"].as_str()].into_iter().flatten() {
                    if info["hash"] != stream_video(Path::new(candidate), std::io::sink())?.1 {
                        return Err("An attachment changed. Review and reattach the file.".into());
                    }
                }
                // The app-server has no localVideo input. Its video tools take absolute paths.
                input.push(
                    json!({"type":"text","text":format!("Attached video (local file): {raw}")}),
                );
                continue;
            }
            let bytes = read(path)?;
            if info["hash"] != format!("{:x}", Sha256::digest(&bytes))
                || match info["source"].as_str() {
                    Some(source) => read(Path::new(source))? != bytes,
                    None => false,
                }
            {
                return Err("An attachment changed. Review and reattach the file.".into());
            }
            if image(path, &bytes)? {
                input.push(json!({"type":"localImage","path":raw}))
            } else {
                let text = String::from_utf8(bytes).msg()?;
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                input.push(json!({"type":"text","text":format!("Attached file {name}\n{text}")}))
            }
        }
    }
    if input.is_empty() {
        return Err("Write a message or attach a file.".into());
    }
    Ok(Value::Array(input))
}

pub(super) fn preview(s: &Store, p: &Value) -> R<Value> {
    let raw = key(p, "path")?;
    let registered: String =
        s.db.query_row("SELECT hash FROM files WHERE path=?", [&raw], |r| r.get(0))
            .map_err(|_| "Unknown attachment.")?;
    let info: Value = serde_json::from_str(&registered).msg()?;
    let path = Path::new(&raw);
    if video(path) {
        if info["hash"] != stream_video(path, std::io::sink())?.1 {
            return Err("Attachment changed. Reattach it first.".into());
        }
        return Ok(json!({"video":raw}));
    }
    let bytes = read(path)?;
    if info["hash"] != format!("{:x}", Sha256::digest(&bytes)) {
        return Err("Attachment changed. Reattach it first.".into());
    }
    if image(path, &bytes)? {
        let mime = if bytes.starts_with(&[137]) {
            "png"
        } else if bytes.starts_with(&[255]) {
            "jpeg"
        } else {
            "webp"
        };
        Ok(json!({"data":format!("data:image/{mime};base64,{}",STANDARD.encode(bytes))}))
    } else {
        Ok(json!({"text":String::from_utf8(bytes).msg()?}))
    }
}

pub(super) fn cleanup(s: &mut Store, dir: &Path) -> R<Value> {
    let mut q =
        s.db.prepare(
            "SELECT path FROM files WHERE at<? AND path NOT IN (
        SELECT value FROM threads,json_each(threads.attachments)
        UNION SELECT value FROM stashes,json_each(stashes.attachments)
        UNION SELECT value FROM messages,json_each(messages.extra,'$.attachments')
        UNION SELECT value FROM queue,json_each(queue.body,'$.attachments'))",
        )
        .msg()?;
    let paths = q
        .query_map([now() - 86_400_000], |r| r.get::<_, String>(0))
        .msg()?
        .collect::<rusqlite::Result<Vec<_>>>()
        .msg()?;
    let mut count = 0;
    for file in paths {
        let path = Path::new(&file);
        if path.parent().and_then(Path::parent) != Some(dir.join("attachments").as_path())
            || path.parent().is_some_and(Path::is_symlink)
        {
            continue;
        }
        if path.exists() {
            fs::remove_file(path).msg()?;
        }
        if let Some(folder) = path.parent() {
            let _ = fs::remove_dir(folder);
        }
        s.db.execute("DELETE FROM files WHERE path=?", [file])
            .msg()?;
        count += 1;
    }
    Ok(json!({"removed":count}))
}
