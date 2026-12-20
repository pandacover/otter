use anyhow::{bail, ensure, Result};
use reqwest::Url;
use scraper::{ElementRef, Html, Node};
use serde::{Deserialize, Serialize};

pub enum Page {
    Live(Url),
    Answer(String),
    #[cfg(test)]
    InteractiveFixture(String),
}

pub fn address(text: &str) -> Result<Url> {
    ensure!(
        text.len() <= 4096 && !text.contains(['\\', '\n', '\r', '\t']),
        "Check the preview address."
    );
    let url = Url::parse(text.trim())
        .map_err(|_| anyhow::anyhow!("Enter an absolute HTTP or HTTPS URL."))?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none()
            && !matches!(
                url.host_str(),
                None | Some("tauri.localhost" | "ipc.localhost" | "asset.localhost")
            ),
        "Use an HTTP or HTTPS address without embedded credentials."
    );
    Ok(url)
}

pub fn allowed(origin: Option<&str>, target: &str) -> bool {
    match origin {
        Some(origin) => {
            address(target).is_ok_and(|url| url.origin().ascii_serialization() == origin)
        }
        None => target == "about:blank",
    }
}

#[derive(Deserialize, Serialize, Debug)]
pub struct Selection {
    selector: String,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    color: String,
    font: String,
}

// Treat even our own script's return value as page-controlled. Never read text or input values.
pub fn selection(result: &str) -> Option<Selection> {
    if result.len() > 4096 {
        return None;
    }
    let value = serde_json::from_str::<Selection>(result).ok()?;
    let clean = |s: &str, max| {
        s.len() <= max
            && !s.chars().any(|c| {
                c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
    };
    (clean(&value.selector, 512)
        && !value.selector.is_empty()
        && clean(&value.color, 96)
        && clean(&value.font, 192))
    .then_some(value)
}

const HEAD: &str = r#"<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'; frame-src 'none'; object-src 'none'"><meta name="referrer" content="no-referrer"><style>body{margin:24px;font:15px/1.5 system-ui;color:#242925}svg,img{max-width:100%}summary,label,button{cursor:pointer}</style></head><body>"#;

pub fn answer(raw: &str) -> Result<String> {
    ensure!(
        !raw.trim().is_empty() && raw.len() <= 256 * 1024,
        "Paste up to 256 KiB of HTML."
    );
    let tree = Html::parse_document(raw);
    let mut out = HEAD.to_owned();
    render(tree.root_element(), &mut out, 0, &mut 0)?;
    out.push_str("</body></html>");
    ensure!(out.len() < 900_000, "The expanded diagram is too large.");
    Ok(out)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

// Rebuild from a parsed tree. No href, form, meta, link hints, file input, animation
// mutation, nested browsing context, event handler, script or unquoted attribute.
fn render(node: ElementRef<'_>, out: &mut String, depth: u32, count: &mut u32) -> Result<()> {
    *count += 1;
    if *count > 6000 || depth > 64 {
        bail!("Simplify the diagram before previewing it.")
    }
    let tag = node.value().name();
    let wrapper = matches!(tag, "html" | "head" | "body");
    if tag == "style" {
        let css: String = node.text().collect();
        if !css.contains('<') {
            out.push_str("<style>");
            out.push_str(&css);
            out.push_str("</style>");
        }
        return Ok(());
    }
    if !wrapper {
        const TAGS:&str = "main div span section header footer nav aside article figure figcaption h1 h2 h3 h4 h5 h6 p small strong em b i u s del sub sup mark pre code kbd blockquote br hr ul ol li dl dt dd table thead tbody tfoot tr td th caption details summary button label input select option progress meter img svg g path rect circle ellipse line polyline polygon text tspan title desc defs marker linearGradient radialGradient stop clipPath pattern";
        if !TAGS.split_ascii_whitespace().any(|name| name == tag) {
            return Ok(());
        }
        if tag == "input" && !matches!(node.attr("type"), Some("radio" | "checkbox" | "range")) {
            return Ok(());
        }
        out.push('<');
        out.push_str(tag);
        for (key, value) in node.value().attrs() {
            const ATTRS:&str = "id class style lang dir role aria-label title open checked selected disabled type name for value min max step colspan rowspan width height viewBox preserveAspectRatio d x y dx dy x1 x2 y1 y2 cx cy r rx ry points transform fill fill-rule stroke stroke-width stroke-dasharray stroke-linecap stroke-linejoin opacity fill-opacity text-anchor dominant-baseline font-size font-family font-weight marker-start marker-end markerWidth markerHeight refX refY orient offset stop-color stop-opacity clip-path";
            let embedded = tag == "img"
                && key == "src"
                && [
                    "data:image/png;base64,",
                    "data:image/jpeg;base64,",
                    "data:image/webp;base64,",
                ]
                .iter()
                .any(|prefix| value.starts_with(prefix));
            if embedded || ATTRS.split_ascii_whitespace().any(|name| name == key) {
                out.push(' ');
                out.push_str(key);
                out.push_str("=\"");
                out.push_str(&escape(value));
                out.push('"');
            }
        }
        out.push('>');
    }
    for child in node.children() {
        if let Some(element) = ElementRef::wrap(child) {
            render(element, out, depth + 1, count)?;
        } else if let Node::Text(text) = child.value() {
            out.push_str(&escape(text));
        }
    }
    if !wrapper && !matches!(tag, "br" | "hr" | "input" | "img") {
        out.push_str("</");
        out.push_str(tag);
        out.push('>');
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn navigation_is_origin_bound() {
        for denied in [
            "file:///C:/path",
            "javascript:void(0)",
            "https://tauri.localhost",
            "https://ipc.localhost",
            "http://u:p@localhost",
            "data:text/html,a",
            "blob:https://a.test/42",
        ] {
            assert!(address(denied).is_err());
        }
        assert!(allowed(
            Some("http://localhost:3000"),
            "http://localhost:3000/a?b"
        ));
        for next in [
            "https://localhost:3000",
            "http://localhost:3001",
            "http://localhost.example:3000",
            "file:///C:/",
            "http://localhost:3000@other.test",
        ] {
            assert!(!allowed(Some("http://localhost:3000"), next));
            assert!(!allowed(None, next));
        }
    }
    #[test]
    fn answers_are_inert_but_controls_and_diagrams_survive() {
        let html=answer(r#"<script>while(true){window.__TAURI__.invoke("quit")}</script>
            <link rel=preconnect href=https://example.test><meta http-equiv=refresh content="0;url=file:///">
            <iframe srcdoc="<script>alert(1)</script>"></iframe><form><input type=file></form>
            <img src="https://example.test" onerror="fail()"><a download href=blob:foo>link</a>
            <details open><summary>More</summary><input type=checkbox></details>
            <svg viewBox="0 0 40 40"><path d="M0 0 L40 40"/></svg>"#).unwrap();
        for bad in [
            "script",
            "https://",
            "file:",
            "onerror",
            "__TAURI__",
            "iframe",
            "download",
            "refresh",
            "blob:",
        ] {
            assert!(!html.contains(bad), "{bad}");
        }
        for good in [
            "default-src 'none'",
            "<details",
            "<summary>More",
            "type=\"checkbox\"",
            "viewBox=",
            "<path",
        ] {
            assert!(html.contains(good), "{good}");
        }
    }
    #[test]
    fn resource_and_selection_limits() {
        assert!(answer(&"a".repeat(262145)).is_err());
        assert!(answer(&"<div>".repeat(100)).is_err());
        let item = r#"{"selector":"body","width":30,"height":50,"x":-1,"y":0,"font":"12px","color":"black"}"#;
        assert!(selection(item).is_some());
        assert!(selection(&item.replace("body", "line\\nbreak")).is_none());
        assert!(selection(&item.replace("body", &"x".repeat(513))).is_none());
    }
}
