//! The artifacts as the user's browser sees them. `GET /artifacts/[@<machine>/]<thread>/<name>`
//! is the page of an artifact's newest version, of this machine or fetched from `machine`;
//! the page asks `GET /artifact-versions/…` (the same path after it) every second and
//! loads again, where it was scrolled to, once there is a newer one.
//!
//! The page is an agent's, with scripts from public CDNs, and is served beside the MCP
//! endpoint that drives the IDE, so it runs sandboxed: its origin is opaque (requests
//! from it say `Origin: null`, which the server refuses for MCP), and it may only reach
//! its own version, the CDNs Claude's artifacts allow, and Google's fonts.

use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use serde_json::{Value, json};

use crate::server::Response;
use crate::tools::{Tool, ToolId};
use crate::caller::Origin;
use crate::protocol::Router;

/// What an artifact's page is asked at.
pub(crate) const PAGES: &str = "/artifacts/";
/// What a page asks its newest version at.
pub(crate) const VERSIONS: &str = "/artifact-versions/";

/// The CDNs a page may load scripts and styles from.
const CDNS: &str = "https://cdnjs.cloudflare.com https://cdn.jsdelivr.net https://unpkg.com https://cdn.tailwindcss.com https://cdn.plot.ly https://code.jquery.com";

/// What a machine's name escapes in a path segment.
const SEGMENT: &AsciiSet = &CONTROLS.add(b' ').add(b'/').add(b'?').add(b'#').add(b'%').add(b'"').add(b'<').add(b'>').add(b'`');

/// `machine` as a segment of a page's path.
pub(crate) fn path_segment(machine: &str) -> String {
    utf8_percent_encode(machine, SEGMENT).to_string()
}

/// The artifact a path names.
#[derive(Debug, PartialEq)]
struct Named {
    machine: Option<String>,
    thread: String,
    name: String,
}

impl Named {
    /// The artifact `path` names after `prefix`: `[@<machine>/]<thread>/<name>`.
    fn parse(path: &str, prefix: &str) -> Option<Named> {
        let mut segments: Vec<&str> = path.strip_prefix(prefix)?.split('/').filter(|segment| !segment.is_empty()).collect();
        let machine = match segments.first() {
            Some(first) if first.starts_with('@') => Some(percent_decode_str(&first[1..]).decode_utf8().ok()?.into_owned()),
            _ => None,
        };
        if machine.is_some() {
            segments.remove(0);
        }
        let [thread, name] = segments[..] else {
            return None;
        };
        Some(Named { machine, thread: thread.to_string(), name: name.to_string() })
    }

    /// Where it is, after [`PAGES`] or [`VERSIONS`].
    fn path(&self) -> String {
        match &self.machine {
            Some(machine) => format!("@{}/{}/{}", path_segment(machine), self.thread, self.name),
            None => format!("{}/{}", self.thread, self.name),
        }
    }

    /// Ask the engine for it, with its page when `content`.
    fn fetch(&self, content: bool, router: &Router) -> Result<Value, Response> {
        let mut arguments = json!({ "thread": self.thread, "name": self.name, "content": content });
        if let Some(machine) = &self.machine {
            arguments["machine"] = json!(machine);
        }
        match router.run(ToolId::Server(Tool::GetArtifact), arguments, Origin::default()) {
            Ok(Ok(artifact)) => Ok(artifact),
            Ok(Err(message)) => Err(Response::text(404, message)),
            Err(message) => Err(Response::text(503, message)),
        }
    }
}

/// The answer to a `GET` of `path`, one of the artifacts' paths, asked of `host`; `None`
/// for any other path.
pub(crate) fn answer(path: &str, host: &str, router: &Router) -> Option<Response> {
    if let Some(named) = Named::parse(path, VERSIONS) {
        let response = match named.fetch(false, router) {
            Ok(artifact) => Response::text(200, artifact["version"].to_string()).header("Access-Control-Allow-Origin", "*".into()),
            Err(response) => response,
        };
        return Some(response.header("Cache-Control", "no-store".into()));
    }
    let named = Named::parse(path, PAGES)?;
    let response = match named.fetch(true, router) {
        Ok(artifact) => {
            let versions = format!("{VERSIONS}{}", named.path());
            let version = artifact["version"].as_u64().unwrap_or_default();
            let html = following(artifact["html"].as_str().unwrap_or_default(), &versions, version);
            Response::html(html).header("Content-Security-Policy", policy(&format!("http://{host}{versions}")))
        }
        Err(response) => response,
    };
    Some(response.header("Cache-Control", "no-store".into()))
}

/// What a page may do: run sandboxed, its scripts and styles inline or from the CDNs,
/// reaching nothing but `versions`.
fn policy(versions: &str) -> String {
    format!(
        "sandbox allow-scripts allow-popups allow-modals allow-downloads; default-src 'none'; \
         script-src 'unsafe-inline' 'unsafe-eval' {CDNS}; style-src 'unsafe-inline' {CDNS} https://fonts.googleapis.com; \
         font-src data: https://fonts.gstatic.com {CDNS}; img-src data: blob:; media-src data: blob:; connect-src {versions}; \
         form-action 'none'; base-uri 'none'"
    )
}

/// `html`, version `version` of a page, with what makes it load again, where it was
/// scrolled to, once `versions` says there is a newer one.
fn following(html: &str, versions: &str, version: u64) -> String {
    let script = format!(
        "<script>(() => {{\
         const kept = new URLSearchParams(location.search).get('code-code-scroll');\
         if (kept) addEventListener('load', () => scrollTo(0, Number(kept)));\
         const versions = new URL('{versions}', location.href);\
         setInterval(async () => {{\
           try {{\
             const newest = Number(await (await fetch(versions, {{ cache: 'no-store' }})).text());\
             if (newest > {version}) location.replace(location.pathname + '?code-code-scroll=' + Math.round(scrollY));\
           }} catch (_) {{}}\
         }}, 1000);\
         }})();</script>"
    );
    match html.to_ascii_lowercase().rfind("</body>") {
        Some(end) => format!("{}{script}{}", &html[..end], &html[end..]),
        None => format!("{html}{script}"),
    }
}

#[cfg(test)]
mod tests {
    use super::{Named, PAGES, VERSIONS, following, path_segment};

    #[test]
    fn a_path_names_an_artifact_of_this_machine_or_another() {
        let here = Named::parse("/artifacts/t1/schema-diagram", PAGES).unwrap();
        assert_eq!(here, Named { machine: None, thread: "t1".into(), name: "schema-diagram".into() });
        let path = format!("/artifact-versions/@{}/t1/report", path_segment("andrei@box:2222"));
        let there = Named::parse(&path, VERSIONS).unwrap();
        assert_eq!(there.machine.as_deref(), Some("andrei@box:2222"));
        assert_eq!(format!("{VERSIONS}{}", there.path()), path);
        assert_eq!(Named::parse("/artifacts/t1", PAGES), None);
        assert_eq!(Named::parse("/mcp", PAGES), None);
    }

    #[test]
    fn the_page_follows_its_newer_versions() {
        let page = following("<html><BODY><p>hi</p></BODY></html>", "/artifact-versions/t1/n", 3);
        assert!(page.starts_with("<html><BODY><p>hi</p><script>"));
        assert!(page.ends_with("</script></BODY></html>"));
        assert!(page.contains("newest > 3"));
        assert!(following("<p>fragment</p>", "/v", 1).starts_with("<p>fragment</p><script>"));
    }
}
