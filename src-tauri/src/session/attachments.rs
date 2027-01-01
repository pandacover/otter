use super::*;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rusqlite::params;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
};

const LIMIT: usize = 10 * 1024 * 1024;
const FILE_LIMIT: u64 = 2 * 1024 * 1024 * 1024;

fn is_image(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp"
    )
}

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

// Desktop files are local attachments. Never buffer a large non-image in IPC.
fn copy_attachment(path: &Path, mut output: impl Write) -> R<(u64, String)> {
    let mut file = open(path)?;
    let size = file.metadata().msg()?.len();
    if !(1..=FILE_LIMIT).contains(&size) {
        return Err("Choose a nonempty file up to 2 GiB.".into());
    }
    let mut buf = vec![0; 128 * 1024];
    let mut hash = Sha256::new();
    let mut copied = 0;
    loop {
        let n = file.read(&mut buf).msg()?;
        if n == 0 {
            break;
        }
        if copied == 0 && video(path) {
            validate_video(path, &buf[..n])?;
        }
        copied += n as u64;
        if copied > size {
            break;
        }
        hash.update(&buf[..n]);
        output.write_all(&buf[..n]).msg()?;
    }
    if copied != size {
        return Err("The file changed during upload.".into());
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
        return Err("Choose a nonempty file up to 10 MiB.".into());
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
        "gif" => data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a"),
        _ => return Ok(false),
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
            if data.len() > 4 * (32 * 1024 * 1024_usize).div_ceil(3) {
                return Err("Use Attach files for video clips over 32 MiB.".into());
            }
            (name.to_owned(), None, Some(STANDARD.decode(data).msg()?))
        } else if let Some(raw) = p["data"].as_str() {
            if raw.len() > 14_000_000 {
                return Err("Pasted image exceeds 10 MiB.".into());
            }
            let bytes = STANDARD
                .decode(raw.strip_prefix("data:image/png;base64,").unwrap_or(raw))
                .msg()?;
            if bytes.len() > LIMIT {
                return Err("Pasted image exceeds 10 MiB.".into());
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
            let bytes = if is_image(path) {
                Some(read(path)?)
            } else {
                None
            };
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
        copy_attachment(
            Path::new(source.as_deref().ok_or("Missing attachment.")?),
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
        if text.encode_utf16().count() > 120_000 {
            return Err("Message exceeds 120,000 characters.".into());
        }
        input.push(json!({"type":"text","text":text}))
    }
    let mut total_images = 0;
    if !p["attachments"].is_null() {
        let files = p["attachments"].as_array().ok_or("Invalid attachments.")?;
        if files.len() > 100 {
            return Err("Use up to 100 attachments.".into());
        }
        for file in files {
            let raw = file.as_str().ok_or("Invalid file path.")?;
            s.db.query_row("SELECT 1 FROM files WHERE path=?", [raw], |_| Ok(()))
                .map_err(|_| "Reattach this file before sending.")?;
            let path = Path::new(raw);
            if is_image(path) {
                let bytes = read(path)?;
                image(path, &bytes)?;
                total_images += bytes.len();
                if total_images > 80 * 1024 * 1024 {
                    return Err("Images exceed 80 MiB in total.".into());
                }
                input.push(json!({"type":"localImage","path":raw}));
            } else {
                open(path)?;
                let kind = if video(path) { "video" } else { "file" };
                input.push(
                    json!({"type":"text","text":format!("Attached {kind} (local file): {raw}")}),
                );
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
    s.db.query_row("SELECT 1 FROM files WHERE path=?", [&raw], |_| Ok(()))
        .map_err(|_| "Unknown attachment.")?;
    let path = Path::new(&raw);
    if video(path) {
        open(path)?;
        return Ok(json!({"video":raw}));
    }
    if !is_image(path) {
        let mut bytes = Vec::new();
        open(path)?.take(256 * 1024).read_to_end(&mut bytes).msg()?;
        let text = String::from_utf8(bytes)
            .ok()
            .filter(|s| !s.contains('\0'))
            .unwrap_or_else(|| "Preview unavailable for this file type.".into());
        return Ok(json!({"text":text}));
    }
    let bytes = read(path)?;
    if image(path, &bytes)? {
        let mime = if bytes.starts_with(&[137]) {
            "png"
        } else if bytes.starts_with(&[255]) {
            "jpeg"
        } else {
            if bytes.starts_with(b"GIF") {
                "gif"
            } else {
                "webp"
            }
        };
        Ok(json!({"data":format!("data:image/{mime};base64,{}",STANDARD.encode(bytes))}))
    } else {
        Ok(json!({"text":String::from_utf8(bytes).msg()?}))
    }
}
