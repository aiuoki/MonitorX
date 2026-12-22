//! mac-panel: one local agent for two dashboards, Mac resources and Claude Code usage.
//! It serves both the API and the pages, on 127.0.0.1 only.
mod claude;
mod db;
mod http;
mod mac;
mod settings;
mod statusline;
#[cfg(test)]
mod testing;
mod util;

use claude::Claude;
use http::{Request, Response};
use mac::Mac;
use settings::Settings;
use std::io::{self, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use util::{home, is_day, iso, log, now_ms, release_memory};

const MAX_IMPORT_BYTES: u64 = 4 << 30;
const HTML: &str = "text/html; charset=utf-8";
const JS: &str = "text/javascript; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";
const MAC_PAGE: &str = include_str!("../web/mac/index.html");
const CLAUDE_PAGE: &str = include_str!("../web/claude/index.html");
/// The link each page has to the other.
const CLAUDE_LINK: &str = r#"<a class="ghost-btn" href="/claude/" data-i18n>Claude usage</a>"#;
const MAC_LINK: &str = r#"<a class="ghost-btn" href="/mac/" data-i18n>Mac resources</a>"#;

fn asset(path: &str) -> Option<(&'static str, &'static str)> {
    Some(match path {
        "/mac/" => (HTML, MAC_PAGE),
        "/mac/app.js" => (JS, include_str!("../web/mac/app.js")),
        "/mac/es.js" => (JS, include_str!("../web/mac/es.js")),
        "/mac/styles.css" => (CSS, include_str!("../web/mac/styles.css")),
        "/mac/guide" => (HTML, include_str!("../web/docs/mac.html")),
        "/claude/" => (HTML, CLAUDE_PAGE),
        "/claude/app.js" => (JS, include_str!("../web/claude/app.js")),
        "/claude/es.js" => (JS, include_str!("../web/claude/es.js")),
        "/claude/styles.css" => (CSS, include_str!("../web/claude/styles.css")),
        "/claude/guide" => (HTML, include_str!("../web/docs/claude.html")),
        "/shared/i18n.js" => (JS, include_str!("../web/shared/i18n.js")),
        "/shared/live.js" => (JS, include_str!("../web/shared/live.js")),
        _ => return None,
    })
}

struct App {
    mac: Arc<Mac>,
    claude: Arc<Claude>,
    settings: Settings,
    port: u16,
}

type Reply = io::Result<()>;

impl App {
    fn handle(&self, mut req: Request, res: &mut Response) -> Reply {
        if !req.is_local() {
            return res.error("403 Forbidden", "forbidden");
        }
        let path = std::mem::take(&mut req.path);
        if let Some(name) = path.strip_prefix("/api/") {
            if req.is_foreign() {
                return res.error("403 Forbidden", "forbidden");
            }
            return self.api(name, req, res);
        }
        // A page whose half is off sends to the other one, which then has no link back.
        let on = self.settings.parts();
        match path.as_str() {
            "/mac/" if !on.mac => return res.redirect("/claude/"),
            "/claude/" if !on.claude => return res.redirect("/mac/"),
            "/mac/" if !on.claude => return res.send("200 OK", HTML, MAC_PAGE.replace(CLAUDE_LINK, "").as_bytes()),
            "/claude/" if !on.mac => return res.send("200 OK", HTML, CLAUDE_PAGE.replace(MAC_LINK, "").as_bytes()),
            _ => {}
        }
        if let Some((kind, body)) = asset(&path) {
            return res.send("200 OK", kind, body.as_bytes());
        }
        match path.as_str() {
            "/" | "/claude" => res.redirect("/claude/"),
            "/mac" => res.redirect("/mac/"),
            "/guide" => res.redirect("/claude/guide"),
            _ => res.send("404 Not Found", "text/plain", b"Not found"),
        }
    }

    fn api(&self, name: &str, req: Request, res: &mut Response) -> Reply {
        let import = name.ends_with("/history/import");
        if name == "settings" && req.method == "POST" {
            return self.change_settings(&req, res);
        }
        if (req.method == "POST") != import || !matches!(req.method.as_str(), "GET" | "POST") {
            return res.error("405 Method Not Allowed", if import { "POST a history file" } else { "GET only" });
        }
        match name {
            "health" => res.json(&serde_json::json!({"app": "mac-panel", "version": env!("CARGO_PKG_VERSION"), "pid": std::process::id(), "uid": unsafe { libc::getuid() }}).to_string()),
            "settings" => res.json(&serde_json::json!(self.settings.parts()).to_string()),
            "mac/state" => res.json(&self.mac.state_json()),
            "mac/now" => res.json(&self.mac.now_json(req.param("live").map(|v| v.parse().unwrap_or(0)))),
            "mac/traffic" => {
                let body = self.mac.store.lock().unwrap_or_else(|e| e.into_inner()).traffic();
                match body {
                    Ok(v) => res.json(&v.to_string()),
                    Err(e) => res.error("500 Internal Server Error", &e.to_string()),
                }
            }
            "mac/events" => self.mac_events(res),
            "mac/window" => match req.param("seconds").unwrap_or("300") {
                "start" => res.json(&self.mac.window_json(None)),
                s @ ("60" | "300" | "900" | "1800") => res.json(&self.mac.window_json(s.parse().ok())),
                _ => res.error("400 Bad Request", "seconds must be 60, 300, 900, 1800 or start"),
            },
            "mac/history" => self.mac_history(&req, res),
            "mac/peaks" => self.mac_peaks(&req, res),
            "mac/history/export" => {
                export(res, self.mac.dir(), "recursos-mac-history", |to| self.mac.store.lock().unwrap_or_else(|e| e.into_inner()).export(to))
            }
            "mac/history/import" => {
                self.import(req, res, self.mac.dir(), |from| self.mac.store.lock().unwrap_or_else(|e| e.into_inner()).import(from))
            }
            "claude/history/export" => export(res, self.claude.dir(), "claude-uso-history", |to| self.claude.export(to)),
            "claude/history/import" => self.import(req, res, self.claude.dir(), |from| self.claude.import(from)),
            "claude/events" => self.claude_events(res),
            _ => self.claude_api(name, &req, res),
        }
    }

    /// `POST /api/settings?mac=true&claude=false`. Browsers name the page that asks; the menu bar app does not.
    fn change_settings(&self, req: &Request, res: &mut Response) -> Reply {
        if !req.origin.is_empty() && !self.own_page(req) {
            return res.error("403 Forbidden", "forbidden");
        }
        let flag = |k| req.param(k).map(str::parse::<bool>).transpose();
        let (Ok(mac), Ok(claude)) = (flag("mac"), flag("claude")) else {
            return res.error("400 Bad Request", "mac and claude must be true or false");
        };
        let changed = self.settings.change(mac, claude, |on| {
            self.mac.set_on(on.mac);
            self.claude.set_on(on.claude);
        });
        match changed {
            Ok(on) => res.json(&serde_json::json!(on).to_string()),
            Err(e) => res.error("400 Bad Request", &e),
        }
    }

    fn own_page(&self, req: &Request) -> bool {
        ["localhost", "127.0.0.1"].iter().any(|h| req.origin == format!("http://{h}:{}", self.port))
    }

    fn mac_peaks(&self, req: &Request, res: &mut Response) -> Reply {
        let Some((from, to)) = period(req, 2) else { return res.error("400 Bad Request", "from and to must be times in ms, at most 2 days apart") };
        let body = self.mac.store.lock().unwrap_or_else(|e| e.into_inner()).peaks(from, to);
        match body {
            Ok(v) => res.json(&v.to_string()),
            Err(e) => res.error("500 Internal Server Error", &e.to_string()),
        }
    }

    fn mac_history(&self, req: &Request, res: &mut Response) -> Reply {
        let Some((from, to)) = period(req, 400) else { return res.error("400 Bad Request", "from and to must be times in ms") };
        let q: String = req.param("q").unwrap_or("").chars().take(100).collect();
        let store = self.mac.store.lock().unwrap_or_else(|e| e.into_inner());
        let body = store.query(from, to, &q, req.param("app"));
        drop(store);
        match body {
            Ok(v) => res.json(&v.to_string()),
            Err(e) => res.error("500 Internal Server Error", &e.to_string()),
        }
    }

    fn claude_api(&self, name: &str, req: &Request, res: &mut Response) -> Reply {
        let (from, to) = (req.param("from"), req.param("to"));
        if ![from, to].iter().flatten().all(|d| is_day(d)) {
            return res.error("400 Bad Request", "bad date");
        }
        let int = |k| req.param(k).and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
        let body = match name {
            "claude/summary" => self.claude.summary(from, to),
            "claude/usage" => self.claude.usage(),
            "claude/history" => self.claude.search(from, to, req.param("q").unwrap_or(""), int("limit"), int("offset")),
            "claude/history/conversation" => match self.claude.conversation(req.param("id").unwrap_or(""), from, to) {
                Ok(None) => return res.error("404 Not Found", "no such conversation"),
                Ok(Some(v)) => Ok(v),
                Err(e) => Err(e),
            },
            _ => return res.error("404 Not Found", "no such endpoint"),
        };
        let sent = match body {
            Ok(v) => {
                let text = v.to_string();
                drop(v);
                res.json(&text)
            }
            Err(e) => {
                log(&format!("{name}: {e}"));
                res.error("500 Internal Server Error", &e)
            }
        };
        release_memory();
        sent
    }

    fn mac_events(&self, res: &mut Response) -> Reply {
        res.head("200 OK", "text/event-stream", None, "")?;
        res.0.write_all(b"retry: 2000\n\n")?;
        let _viewer = self.mac.watch();
        let mut seen = 0;
        while !res.closed() {
            if let Some(data) = self.mac.next_sample(&mut seen, Duration::from_millis(mac::LIVE_MS * 2)) {
                res.0.write_all(format!("event: sample\ndata: {data}\n\n").as_bytes())?;
            }
        }
        Ok(())
    }

    fn claude_events(&self, res: &mut Response) -> Reply {
        res.head("200 OK", "text/event-stream", None, "")?;
        res.0.write_all(b"retry: 2000\n\n")?;
        let _viewer = self.claude.watch();
        let mut seen = self.claude.seq();
        while !res.closed() {
            if self.claude.next_update(&mut seen, Duration::from_secs(2)) {
                res.0.write_all(format!("event: update\ndata: {}\n\n", now_ms()).as_bytes())?;
            }
        }
        Ok(())
    }

    fn import(&self, mut req: Request, res: &mut Response, dir: &Path, add: impl FnOnce(&Path) -> Result<serde_json::Value, String>) -> Reply {
        // Only these pages may import: a form on another site could otherwise post to localhost.
        if !self.own_page(&req) {
            return res.error("403 Forbidden", "forbidden");
        }
        let Some(length) = req.length else { return res.error("411 Length Required", "no content length") };
        if length > MAX_IMPORT_BYTES {
            return res.error("413 Content Too Large", "file too large");
        }
        let tmp = TempFile::new(dir, "import");
        let copied = std::fs::File::create(&tmp.0).and_then(|mut f| io::copy(&mut req.body.by_ref().take(length), &mut f));
        match copied {
            Ok(n) if n == length => {}
            Ok(_) => return res.error("400 Bad Request", "upload interrupted"),
            Err(e) => return res.error("500 Internal Server Error", &e.to_string()),
        }
        match add(&tmp.0) {
            Ok(added) => {
                log(&format!("history imported: {added}"));
                res.json(&added.to_string())
            }
            Err(e) => res.error("400 Bad Request", &e),
        }
    }
}

/// The `from` and `to` of a request, in ms.
fn period(req: &Request, max_days: i64) -> Option<(i64, i64)> {
    let time = |k| req.param(k).and_then(|v| v.parse::<f64>().ok()).map(|v| v as i64);
    let (from, to) = (time("from")?, time("to")?);
    (from >= 0 && to > from && to - from <= max_days * 86_400_000).then_some((from, to))
}

/// A working file in a data folder, removed (with SQLite's side files) when done.
struct TempFile(PathBuf);
impl TempFile {
    fn new(dir: &Path, kind: &str) -> Self {
        Self(dir.join(format!("{kind}-{}-{}.db", std::process::id(), now_ms())))
    }
}
impl Drop for TempFile {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.0.display()));
        }
    }
}

fn export(res: &mut Response, dir: &Path, name: &str, write: impl FnOnce(&Path) -> Result<(), String>) -> Reply {
    let tmp = TempFile::new(dir, "export");
    let file = write(&tmp.0).and_then(|()| std::fs::File::open(&tmp.0).map_err(|e| e.to_string()));
    let mut file = match file {
        Ok(f) => f,
        Err(e) => return res.error("500 Internal Server Error", &e),
    };
    let disposition = format!("content-disposition: attachment; filename=\"{name}-{}.db\"\r\n", &iso(now_ms())[..10]);
    res.head("200 OK", "application/vnd.sqlite3", Some(file.metadata()?.len()), &disposition)?;
    io::copy(&mut file, res.0).map(|_| ())
}

fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn data_dir(var: &str, name: &str) -> PathBuf {
    std::env::var_os(var).map_or_else(|| home().join("Library/Application Support").join(name), PathBuf::from)
}

/// Starts a worker again if it ever panics: the API would keep answering with frozen data.
fn keep_running(name: &str, work: impl Fn()) {
    loop {
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(&work)).is_ok() {
            return;
        }
        log(&format!("{name} stopped unexpectedly; starting it again"));
        std::thread::sleep(Duration::from_secs(5));
    }
}

fn run() -> Result<(), String> {
    let port: u16 = env_or("MAC_PANEL_PORT", 4711);
    // The port first: a second copy must stop before it touches the databases.
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("port {port}: {e}"))?;
    let mac = Arc::new(Mac::new(data_dir("RECURSOS_DATA", "recursos-mac"))?);
    let claude = Arc::new(Claude::new(data_dir("CLAUDE_USO_DATA", "claude-uso"))?);
    let settings = Settings::load(&data_dir("MAC_PANEL_DATA", "mac-panel"));
    mac.set_on(settings.parts().mac);
    claude.set_on(settings.parts().claude);

    let (m, c, l) = (mac.clone(), claude.clone(), claude.clone());
    let spawn = |name: &str, f: Box<dyn FnOnce() + Send>| std::thread::Builder::new().name(name.into()).spawn(f).map_err(|e| e.to_string());
    spawn("sampler", Box::new(move || keep_running("sampler", || m.run())))?;
    spawn("claude", Box::new(move || keep_running("claude", || c.run())))?;
    spawn("limits", Box::new(move || keep_running("limits", || l.run_limits())))?;

    // The old address of the Mac resources page keeps working (0 turns it off).
    let old: u16 = env_or("MAC_PANEL_OLD_PORT", 4712);
    if old != 0 {
        match TcpListener::bind(("127.0.0.1", old)) {
            Ok(l) => {
                let to = format!("http://localhost:{port}/mac/");
                spawn("redirect", Box::new(move || http::serve(&l, Arc::new(move |_: Request, res: &mut Response| res.redirect(&to)))))?;
            }
            Err(e) => log(&format!("port {old} not redirected: {e}")),
        }
    }
    log(&format!("mac-panel on http://localhost:{port}/mac/ and http://localhost:{port}/claude/"));
    let app = App { mac, claude, settings, port };
    http::serve(&listener, Arc::new(move |req, res: &mut Response| app.handle(req, res)));
    Ok(())
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        None => {
            if let Err(e) = run() {
                eprintln!("mac-panel: {e}");
                std::process::exit(1);
            }
        }
        Some("statusline") => statusline::run(&data_dir("CLAUDE_USO_DATA", "claude-uso")),
        Some("--version") => println!("mac-panel {}", env!("CARGO_PKG_VERSION")),
        Some(_) => {
            println!("Usage: mac-panel             run the agent (http://localhost:4711)");
            println!("       mac-panel statusline  Claude Code status line; saves the real share of the limits used");
            println!("       mac-panel --version");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_page_has_the_link_that_is_removed_when_the_other_is_off() {
        assert_eq!(MAC_PAGE.matches(CLAUDE_LINK).count(), 1);
        assert_eq!(CLAUDE_PAGE.matches(MAC_LINK).count(), 1);
    }
}
