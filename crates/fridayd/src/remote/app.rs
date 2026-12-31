//! The web app that a phone opens: a few files, which are inside this program (build.rs). They're the
//! same for everyone and have nothing of the user's in them, so they need no pairing.

use axum::extract::State;
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};

use super::Server;

static FILES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/web.rs"));

const NOT_BUILT: &str = "This fridayd was built without the app for phones. On the computer, install Node.js \
    and run scripts/install.sh again.";

pub async fn file(State(server): State<Server>, uri: Uri) -> Response {
    let path = if uri.path() == "/" { "/index.html" } else { uri.path() };
    let Some((path, bytes)) = FILES.iter().find(|(name, _)| *name == path) else {
        return match path {
            "/index.html" => (StatusCode::NOT_FOUND, NOT_BUILT).into_response(),
            _ => StatusCode::NOT_FOUND.into_response(),
        };
    };
    // The names in there have a hash of the contents, so they never change.
    let keep = match path.starts_with("/assets/") {
        true => "public, max-age=31536000, immutable",
        false => "no-cache",
    };
    let headers = [
        (header::CONTENT_TYPE, HeaderValue::from_static(kind(path))),
        (header::CACHE_CONTROL, HeaderValue::from_static(keep)),
        (header::CONTENT_SECURITY_POLICY, policy(server.address.origin())),
    ];
    (headers, *bytes).into_response()
}

fn kind(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, kind)| kind) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("woff2") => "font/woff2",
        Some("png") => "image/png",
        Some("webmanifest") => "application/manifest+json",
        _ => "application/octet-stream",
    }
}

/// Only what's in this program may run there, and the page may talk only to it. So even if something
/// that a model wrote got into the page, it could neither run nor send anything away.
fn policy(origin: &str) -> HeaderValue {
    let socket = origin.replacen("http", "ws", 1);
    let policy = format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; img-src 'self'; \
         manifest-src 'self'; worker-src 'self'; connect-src 'self' {socket}; base-uri 'none'; \
         form-action 'none'; frame-ancestors 'none'"
    );
    // The address was checked when the user gave it, so it has no other characters.
    HeaderValue::from_str(&policy).unwrap_or(HeaderValue::from_static("default-src 'none'"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only when it was built. CI builds it first.
    #[test]
    fn the_app_has_all_it_asks_for_and_nothing_of_tauri() {
        let text = |name: &str| {
            let (_, bytes) = FILES.iter().find(|(path, _)| *path == name)?;
            Some(String::from_utf8_lossy(bytes))
        };
        let Some(page) = text("/index.html") else { return };
        let asked: Vec<_> = page
            .split('"')
            .filter(|part| part.starts_with('/') && part.contains('.'))
            .collect();
        assert!(asked.len() >= 4, "{page}");
        for name in asked {
            assert!(FILES.iter().any(|(path, _)| *path == name), "{name} is missing");
        }
        // The content policy would stop them.
        assert!(!page.contains("<style") && !page.contains("style="));
        for (path, bytes) in FILES {
            assert_ne!(kind(path), "application/octet-stream", "{path}");
            assert!(!String::from_utf8_lossy(bytes).contains("__TAURI"), "{path}");
        }
    }
}
