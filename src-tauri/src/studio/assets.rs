use super::*;
use serde::Deserialize;
use std::io::{self, Write};

const IMPORT_LIMIT: u64 = 128 * 1024 * 1024;
const PREVIEW_LIMIT: u64 = 256 * 1024 * 1024;

pub(super) fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

#[derive(Deserialize)]
struct Gltf {
    #[serde(default)]
    buffers: Vec<Resource>,
    #[serde(default)]
    images: Vec<Resource>,
}
#[derive(Deserialize)]
struct Resource {
    uri: Option<String>,
}

// Neither the importer nor the viewer should resolve arbitrary external
// filenames from a dropped asset.
pub(super) fn validate(bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.len() >= 20
            && &bytes[..8] == b"glTF\x02\0\0\0"
            && &bytes[16..20] == b"JSON"
            && u32::from_le_bytes(bytes[8..12].try_into()?) as usize == bytes.len(),
        "Expected a binary glTF 2.0 model."
    );
    let len = u32::from_le_bytes(bytes[12..16].try_into()?) as usize;
    let data: Gltf = serde_json::from_slice(bytes[20..].get(..len).context("Incomplete model.")?)?;
    for item in data.buffers.iter().chain(&data.images) {
        ensure!(
            item.uri.as_ref().is_none_or(|u| u.starts_with("data:")),
            "External files are disabled. Embed textures and buffers first."
        );
    }
    Ok(())
}

fn load(path: &Path, max: u64) -> Result<Vec<u8>> {
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    ensure!(len <= max, "Model exceeds {} MiB.", max / 1024 / 1024);
    let mut bytes = Vec::with_capacity(len as usize);
    file.take(len).read_to_end(&mut bytes)?;
    validate(&bytes)?;
    Ok(bytes)
}

pub(super) fn import(path: &Path, dest: &Path) -> Result<()> {
    fs::write(dest, load(path, IMPORT_LIMIT)?)?;
    Ok(())
}

pub(super) fn receive(bytes: &[u8], dest: &Path) -> Result<()> {
    ensure!(bytes.len() as u64 <= IMPORT_LIMIT, "Model exceeds 128 MiB.");
    validate(bytes)?;
    fs::write(dest, bytes)?;
    Ok(())
}

pub(super) fn preview(path: PathBuf) -> Result<Vec<u8>> {
    load(&path, PREVIEW_LIMIT)
}

pub(super) fn save(src: &Path, dest: &Path) -> Result<()> {
    let mut original = File::open(src)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dest.parent().context("Choose a destination.")?)?;
    io::copy(&mut original, tmp.as_file_mut())?;
    tmp.flush()?;
    tmp.persist_noclobber(dest)
        .context("Could not save copy. Choose a new file.")?;
    Ok(())
}
