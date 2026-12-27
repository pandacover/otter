use super::{files::read_path, Path};
use base64::{engine::general_purpose::STANDARD, Engine};
use scraper::{Html, Selector};

// Resolve local image references only. Never execute project markup, request
// remote icons, or follow links outside the checkout.
fn icon(root: &Path, name: &str) -> Option<String> {
    let mime = match name.rsplit('.').next()?.to_ascii_lowercase().as_str() {
        "svg" => "image/svg+xml",
        "ico" => "image/x-icon",
        "png" => "image/png",
        "webp" => "image/webp",
        "jpg" | "jpeg" => "image/jpeg",
        _ => return None,
    };
    let bytes = read_path(root, name).ok()?;
    let valid = match mime {
        "image/svg+xml" => std::str::from_utf8(&bytes).is_ok_and(|s| s.contains("<svg")),
        "image/x-icon" => bytes.starts_with(&[0, 0, 1, 0]),
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/webp" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
        _ => bytes.starts_with(&[255, 216, 255]),
    };
    valid.then(|| format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
}

pub(super) fn find(root: &Path) -> Option<String> {
    let links = Selector::parse("link[rel][href]").ok()?;
    for prefix in ["", "public/", "static/"] {
        let Ok(bytes) = read_path(root, &format!("{prefix}index.html")) else {
            continue;
        };
        let html = Html::parse_document(&String::from_utf8_lossy(&bytes));
        for link in html
            .select(&links)
            .filter(|el| {
                el.attr("rel")
                    .is_some_and(|s| s.split_whitespace().any(|v| v.eq_ignore_ascii_case("icon")))
            })
            .take(8)
        {
            let href = link.attr("href")?.split(['?', '#']).next()?.trim();
            if href.contains([':', '\\']) || href.starts_with("//") {
                continue;
            }
            let name = href
                .trim_start_matches("%PUBLIC_URL%/")
                .trim_start_matches('/')
                .trim_start_matches("./");
            for base in [prefix, "", "public/", "static/"] {
                if let Some(src) = icon(root, &format!("{base}{name}")) {
                    return Some(src);
                }
            }
        }
    }
    for base in ["", "public/", "static/", "app/", "src/app/"] {
        for file in [
            "favicon.svg",
            "favicon.ico",
            "favicon.png",
            "icon.svg",
            "icon.png",
        ] {
            if let Some(src) = icon(root, &format!("{base}{file}")) {
                return Some(src);
            }
        }
    }
    icon(root, "src-tauri/icons/icon.png")
}

#[test]
fn honors_local_favicon_and_ignores_remote_and_escaping_links() {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("project");
    fs::create_dir_all(root.join("public")).unwrap();
    let svg = "<svg xmlns='http://www.w3.org/2000/svg'/>";
    fs::write(dir.path().join("outside.svg"), svg).unwrap();
    fs::write(root.join("index.html"),r#"<link rel="icon" href="../outside.svg"><link rel="icon" href="https://example.com/x.svg">"#).unwrap();
    assert!(find(&root).is_none());
    fs::write(root.join("public/favicon.svg"), svg).unwrap();
    assert!(find(&root)
        .unwrap()
        .starts_with("data:image/svg+xml;base64,"));
    fs::write(
        root.join("index.html"),
        r#"<link rel="shortcut icon" href="/custom.ico?v=2">"#,
    )
    .unwrap();
    fs::write(root.join("public/custom.ico"), [0, 0, 1, 0, 2, 0]).unwrap();
    assert!(find(&root)
        .unwrap()
        .starts_with("data:image/x-icon;base64,"));
}
