//! The Claude Code usage side. Transcripts are read only when someone asks: on each request, every
//! 2 s while a page is open, and once every 6 h so nothing is lost when Claude Code deletes old
//! transcripts. Between uses the database is closed and its memory returned.
pub mod config;
pub mod ingest;
mod limits;
pub mod report;
pub mod windows;

use crate::db::{self, Res};
use crate::util::{home, log, now_ms, release_memory};
use config::{Config, ProjectFinder};
use ingest::Ingestor;
use rusqlite::Connection;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

const LIVE: Duration = Duration::from_secs(2);
const CATCH_UP: Duration = Duration::from_secs(6 * 3600);
/// How often Claude Code is asked for the real limits while someone is looking, and after a failure.
const LIMITS_EVERY: Duration = Duration::from_secs(5 * 60);
/// While Claude Code is missing or signed out, so that fixing it shows soon.
const LIMITS_SETUP: Duration = Duration::from_secs(20);
const LIMITS_RETRY: Duration = Duration::from_secs(10 * 60);
const CLOSE_AFTER: Duration = Duration::from_secs(60);

struct Engine {
    db: Connection,
    cfg: Config,
    cfg_stamp: Stamp,
    finder: ProjectFinder,
}

type Stamp = [Option<SystemTime>; 2];

#[derive(Default)]
struct Live {
    viewers: usize,
    seq: u64,
    /// A request is waiting for the real limits; not before `limits_next`.
    limits_wanted: bool,
    limits_next: Option<Instant>,
    /// What is missing to read them, if it is up to the user.
    setup: Value,
    /// Turned off in the settings: transcripts and limits are not read.
    off: bool,
}

pub struct Claude {
    dir: PathBuf,
    transcripts: PathBuf,
    app_sessions: PathBuf,
    engine: Mutex<Option<Engine>>,
    /// When the engine was last used, and when transcripts were last read.
    used: Mutex<Instant>,
    last_ingest: Mutex<Option<i64>>,
    live: Mutex<Live>,
    tick: Condvar,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).ok()?.modified().ok()
}

pub struct Viewer<'a>(&'a Claude);
impl Drop for Viewer<'_> {
    fn drop(&mut self) {
        lock(&self.0.live).viewers -= 1;
    }
}

impl Claude {
    pub fn new(dir: PathBuf) -> Res<Self> {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = |var: &str, default: &str| std::env::var_os(var).map_or_else(|| home().join(default), PathBuf::from);
        Ok(Self {
            dir,
            transcripts: path("CLAUDE_USO_TRANSCRIPTS", ".claude/projects"),
            app_sessions: path("CLAUDE_USO_APP_SESSIONS", "Library/Application Support/Claude/claude-code-sessions"),
            engine: Mutex::default(),
            used: Mutex::new(Instant::now()),
            last_ingest: Mutex::default(),
            live: Mutex::default(),
            tick: Condvar::new(),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn set_on(&self, on: bool) {
        lock(&self.live).off = !on;
        self.tick.notify_all();
    }

    fn off(&self) -> bool {
        lock(&self.live).off
    }

    fn db_path(&self) -> PathBuf {
        self.dir.join("usage.db")
    }

    fn readings(&self) -> PathBuf {
        self.dir.join("rate-limits.jsonl")
    }

    fn cfg_stamp(&self) -> Stamp {
        config::FILES.map(|f| modified(&self.dir.join(f)))
    }

    /// Runs `f` with the database open and the user's current settings applied.
    fn with<T>(&self, f: impl FnOnce(&mut Engine) -> Res<T>) -> Res<T> {
        let mut slot = lock(&self.engine);
        let stamp = self.cfg_stamp();
        if slot.as_ref().is_none_or(|e| e.cfg_stamp != stamp) {
            let cfg = match (Config::load(&self.dir), slot.is_some()) {
                (Ok(c), _) => Some(c),
                // A broken edit keeps the settings in use; without any, fail rather than recompute with others.
                (Err(e), true) => {
                    log(&format!("config not reloaded: {e}"));
                    None
                }
                (Err(e), false) => return Err(format!("config error: {e}")),
            };
            match (&mut *slot, cfg) {
                (Some(e), None) => e.cfg_stamp = stamp,
                (Some(e), Some(c)) => (e.cfg, e.cfg_stamp) = (c, stamp),
                (None, Some(cfg)) => {
                    let db = ingest::open_db(&self.db_path()).map_err(|e| e.to_string())?;
                    *slot = Some(Engine { db, cfg, cfg_stamp: stamp, finder: ProjectFinder::default() });
                }
                (None, None) => {}
            }
            let e = slot.as_mut().ok_or("database not open")?;
            let mut ing = Ingestor { db: &mut e.db, cfg: &e.cfg, finder: &mut e.finder };
            if ing.apply_config().map_err(|e| e.to_string())? {
                log("settings changed: stored messages recomputed");
            }
        }
        let out = f(slot.as_mut().ok_or("database not open")?);
        *lock(&self.used) = Instant::now();
        out
    }

    /// Reads whatever the transcripts gained. Returns the number of new or updated messages.
    pub fn refresh(&self, titles: bool) -> Res<usize> {
        self.with(|e| {
            let mut ing = Ingestor { db: &mut e.db, cfg: &e.cfg, finder: &mut e.finder };
            let n = ing.scan(&self.transcripts)?;
            if titles {
                ing.sync_app_titles(&self.app_sessions).map_err(|e| e.to_string())?;
            }
            *lock(&self.last_ingest) = Some(now_ms());
            Ok(n)
        })
    }

    fn fresh(&self) {
        if self.off() {
            return;
        }
        if let Err(e) = self.refresh(true) {
            log(&format!("ingest error: {e}"));
        }
    }

    pub fn summary(&self, from: Option<&str>, to: Option<&str>) -> Res<Value> {
        self.fresh();
        let at = *lock(&self.last_ingest);
        self.with(|e| {
            let mut out = report::summary(&e.db, &e.cfg, from, to, at, &self.readings()).map_err(|e| e.to_string())?;
            out["usage"]["setup"] = self.setup(&e.db)?;
            Ok(out)
        })
    }

    /// What is missing to read the real limits, and whether this Mac has any use of Claude Code.
    fn setup(&self, db: &rusqlite::Connection) -> Res<Value> {
        let mut setup = lock(&self.live).setup.clone();
        if !setup.is_null() {
            let used: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM messages)", [], |r| r.get(0)).map_err(|e| e.to_string())?;
            setup["used"] = used.into();
        }
        Ok(setup)
    }

    /// The usage bars with the last days' totals, for the menu bar.
    pub fn usage(&self) -> Res<Value> {
        self.want_limits(Duration::from_secs(4));
        self.fresh();
        self.with(|e| {
            let (pricing, reading) = (&e.cfg.pricing.data, windows::last_reading(&self.readings()));
            let current = report::current_plan(pricing);
            let [_, _, mut usage] = windows::limit_windows(&e.db, pricing, &current, now_ms(), reading.as_ref()).map_err(|e| e.to_string())?;
            usage["setup"] = self.setup(&e.db)?;
            usage["days"] = report::last_days(&e.db, now_ms(), 7).map_err(|e| e.to_string())?;
            usage["month"] = report::month_so_far(&e.db, now_ms()).map_err(|e| e.to_string())?;
            Ok(usage)
        })
    }

    pub fn search(&self, from: Option<&str>, to: Option<&str>, q: &str, limit: i64, offset: i64) -> Res<Value> {
        self.fresh();
        self.with(|e| report::search(&e.db, &self.db_path(), from, to, q, limit, offset).map_err(|e| e.to_string()))
    }

    pub fn conversation(&self, id: &str, from: Option<&str>, to: Option<&str>) -> Res<Option<Value>> {
        self.with(|e| report::conversation(&e.db, id, from, to).map_err(|e| e.to_string()))
    }

    pub fn export(&self, to: &Path) -> Res<()> {
        self.with(|e| db::export(&e.db, to))
    }

    /// Read positions (`files`) are never imported: they belong to the Mac that made the file.
    pub fn import(&self, from: &Path) -> Res<Value> {
        let tables = [
            (
                "messages",
                "id, file, seq, turn, session_id, agent_id, is_subagent, ts, cwd, day, model, speed, input, output,
                 cache_creation, cw5m, cw1h, cache_read, calls, project, category, cost, priced",
                "true",
            ),
            ("sessions", "session_id, title, title_is_custom, app_title, first_prompt", "true"),
            ("agents", "agent_id, session_id, description, agent_type", "true"),
        ];
        let added = self.with(|e| db::import(&mut e.db, from, &tables, |_, _| Ok(Map::new())))?;
        self.announce();
        Ok(Value::Object(added))
    }

    /// Has the real limits read when they are due, and waits a moment for them.
    fn want_limits(&self, wait: Duration) {
        let mut l = lock(&self.live);
        if !l.off && l.limits_next.is_none_or(|t| t <= Instant::now()) {
            l.limits_wanted = true;
            self.tick.notify_all();
            drop(self.tick.wait_timeout_while(l, wait, |l| l.limits_wanted));
        }
    }

    /// Reads the real limits while a page is open or the menu bar asks. Runs in its own thread.
    pub fn run_limits(&self) {
        let mut failed = false;
        loop {
            let mut l = lock(&self.live);
            loop {
                let left = l.limits_next.map_or(Duration::ZERO, |t| t.saturating_duration_since(Instant::now()));
                l = match (!l.off && (l.viewers > 0 || l.limits_wanted), left.is_zero()) {
                    (true, true) => break,
                    (true, false) => self.tick.wait_timeout(l, left).unwrap_or_else(|e| e.into_inner()).0,
                    (false, _) => self.tick.wait(l).unwrap_or_else(|e| e.into_inner()),
                };
            }
            drop(l);
            let result = limits::query(&self.dir).and_then(|r| crate::statusline::save(&self.dir, &r).map_err(|e| limits::Fail::Other(e.to_string())));
            if let (Err(e), false) = (&result, failed) {
                log(&format!("plan limits not read: {e}"));
            }
            failed = result.is_err();
            let mut l = lock(&self.live);
            l.limits_wanted = false;
            let setup = result.err().map_or(Value::Null, |e| e.setup());
            let wait = if !setup.is_null() { LIMITS_SETUP } else if failed { LIMITS_RETRY } else { LIMITS_EVERY };
            l.limits_next = Some(Instant::now() + wait);
            let same = l.setup == setup;
            l.setup = setup;
            drop(l);
            if failed && same { self.tick.notify_all() } else { self.announce() }
        }
    }

    fn announce(&self) {
        lock(&self.live).seq += 1;
        self.tick.notify_all();
    }

    pub fn watch(&self) -> Viewer<'_> {
        lock(&self.live).viewers += 1;
        self.tick.notify_all();
        Viewer(self)
    }

    /// Waits for something new after `seen`. Returns whether there was.
    pub fn next_update(&self, seen: &mut u64, wait: Duration) -> bool {
        let l = lock(&self.live);
        let (l, _) = self.tick.wait_timeout_while(l, wait, |l| l.seq <= *seen).unwrap_or_else(|e| e.into_inner());
        let new = l.seq > *seen;
        *seen = l.seq;
        new
    }

    pub fn seq(&self) -> u64 {
        lock(&self.live).seq
    }

    /// Keeps the store up to date. Runs in its own thread.
    pub fn run(&self) {
        let watched = || (modified(&self.readings()), self.cfg_stamp());
        let mut stamps = watched();
        let mut caught_up: Option<Instant> = None;
        loop {
            let (viewers, off) = {
                let l = lock(&self.live);
                (l.viewers, l.off)
            };
            if off {
                caught_up = None; // read what was missed as soon as it is on again
            }
            let due = caught_up.is_none_or(|t| t.elapsed() >= CATCH_UP);
            if !off && (viewers > 0 || due) {
                let at = Instant::now();
                let now = watched();
                let changed = now != stamps;
                stamps = now;
                let result = self.refresh(due);
                if due && result.is_ok() {
                    caught_up = Some(Instant::now()); // after a failure, try again in a minute
                }
                match result {
                    Ok(n) if n > 0 || changed => {
                        if due {
                            log(&format!("read {n} message updates in {} ms", at.elapsed().as_millis()));
                        }
                        self.announce();
                    }
                    Ok(_) => {}
                    Err(e) => log(&format!("ingest error: {e}")),
                }
            }
            if viewers == 0 && lock(&self.used).elapsed() >= CLOSE_AFTER {
                let open = lock(&self.engine).take().is_some();
                if open {
                    release_memory();
                }
            }
            if viewers > 0 {
                std::thread::sleep(LIVE);
            } else {
                drop(self.tick.wait_timeout_while(lock(&self.live), CLOSE_AFTER, |l| l.viewers == 0 && l.off == off));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn nothing_new_is_read_while_off() {
        let d = TempDir::new();
        let mut c = Claude::new(d.path("data")).unwrap();
        (c.transcripts, c.app_sessions) = (d.path("projects"), d.path("sessions"));
        let count = |c: &Claude| c.search(None, None, "", 10, 0).unwrap()["total"]["conversations"].as_i64();
        c.set_on(false);
        std::fs::create_dir_all(d.path("projects/p")).unwrap();
        let line = r#"{"type":"assistant","sessionId":"s1","timestamp":"2026-12-01T10:00:00.000Z","cwd":"/x","requestId":"r","message":{"id":"m1","model":"claude-opus-5-5","usage":{"input_tokens":10,"output_tokens":5},"content":[]}}"#;
        std::fs::write(d.path("projects/p/s1.jsonl"), format!("{line}\n")).unwrap();
        assert_eq!(count(&c), Some(0));
        c.set_on(true);
        assert_eq!(count(&c), Some(1));
    }
}
