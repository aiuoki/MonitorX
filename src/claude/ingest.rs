//! Reads new transcript bytes into the database. Every file is read once: its offset is stored.
use super::config::{Call, Config, ProjectFinder, Usage, message_cost};
use crate::db::{self, Res};
use crate::util::{js_slice, local_day, parse_iso, redact};
use memchr::memmem;
use regex::Regex;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// A different stored version makes the store rebuild from the transcripts. Shared with the
/// Node version of this app: raising it discards history whose transcripts are gone.
const INGEST_VERSION: &str = "2";
const MAX_CALL_TEXT: usize = 300;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT);
-- One row per transcript: how far it has been read, and the turn state at that point.
CREATE TABLE IF NOT EXISTS files (
  path TEXT PRIMARY KEY, offset INTEGER NOT NULL DEFAULT 0, size INTEGER NOT NULL DEFAULT 0,
  turn INTEGER NOT NULL DEFAULT 0, turn_category TEXT, project TEXT
);
-- One row per API response. Usage is the largest seen across its streamed lines.
CREATE TABLE IF NOT EXISTS messages (
  id TEXT PRIMARY KEY, file TEXT NOT NULL, seq INTEGER NOT NULL, turn INTEGER NOT NULL,
  session_id TEXT, agent_id TEXT, is_subagent INTEGER NOT NULL DEFAULT 0, ts TEXT NOT NULL, cwd TEXT,
  day TEXT NOT NULL, model TEXT, speed TEXT,
  input INTEGER NOT NULL DEFAULT 0, output INTEGER NOT NULL DEFAULT 0, cache_creation INTEGER NOT NULL DEFAULT 0,
  cw5m INTEGER NOT NULL DEFAULT 0, cw1h INTEGER NOT NULL DEFAULT 0, cache_read INTEGER NOT NULL DEFAULT 0,
  calls TEXT NOT NULL DEFAULT '[]', project TEXT, category TEXT,
  cost REAL NOT NULL DEFAULT 0, priced INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX IF NOT EXISTS messages_day ON messages(day);
CREATE INDEX IF NOT EXISTS messages_session ON messages(session_id);
CREATE INDEX IF NOT EXISTS messages_file_seq ON messages(file, seq);
CREATE TABLE IF NOT EXISTS sessions (
  session_id TEXT PRIMARY KEY, title TEXT, title_is_custom INTEGER NOT NULL DEFAULT 0, app_title TEXT, first_prompt TEXT
);
CREATE TABLE IF NOT EXISTS agents (agent_id TEXT PRIMARY KEY, session_id TEXT, description TEXT, agent_type TEXT);";

pub fn open_db(path: &Path) -> rusqlite::Result<Connection> {
    let c = db::open(path, SCHEMA)?;
    if get_meta(&c, "ingest_version")?.as_deref() != Some(INGEST_VERSION) {
        c.execute_batch("DELETE FROM files; DELETE FROM messages; DELETE FROM sessions; DELETE FROM agents;")?;
        set_meta(&c, "ingest_version", INGEST_VERSION)?;
    }
    Ok(c)
}

fn get_meta(c: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    c.query_row("SELECT value FROM meta WHERE key = ?", [key], |r| r.get(0)).optional()
}

fn set_meta(c: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    let sql = "INSERT INTO meta(key, value) VALUES(?, ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value";
    c.execute(sql, [key, value]).map(|_| ())
}

/// Files under `dir` accepted by `keep`, at most `depth` folders down.
fn walk(dir: &Path, depth: u32, keep: &dyn Fn(&str) -> bool, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let Ok(kind) = e.file_type() else { continue };
        if kind.is_dir() {
            if depth > 0 {
                walk(&e.path(), depth - 1, keep, out);
            }
        } else if kind.is_file() && e.file_name().to_str().is_some_and(keep) {
            out.push(e.path());
        }
    }
}

/// Running state of one transcript.
struct FileState {
    file: String,
    turn: i64,
    turn_category: Option<String>,
    project: Option<String>,
    sub: bool,
}

/// Category and project of a message, updating the running state of its file.
fn classify(cfg: &Config, finder: &mut ProjectFinder, st: &mut FileState, cwd: Option<&str>, calls: &[Call]) -> (String, String) {
    let cats = &cfg.cats;
    let own = cats.of_calls(calls);
    if own.is_some() {
        st.turn_category.clone_from(&own);
    }
    let category = own.or_else(|| st.turn_category.clone()).unwrap_or_else(|| cats.no_tools.clone());
    let project = cwd
        .and_then(|c| cats.project_from(c))
        .or_else(|| if cats.roots.is_empty() { finder.find(cwd?).map(|p| cats.alias(&p)) } else { None })
        .or_else(|| calls.iter().find_map(|c| cats.project_from(&c.text)));
    if project.is_some() {
        st.project.clone_from(&project);
    }
    (category, project.or_else(|| st.project.clone()).unwrap_or_else(|| cats.unknown.clone()))
}

pub fn parse_calls(json: &str) -> Vec<Call> {
    let v: Vec<Value> = serde_json::from_str(json).unwrap_or_default();
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    v.iter().map(|c| Call { id: c["id"].clone(), name: text(&c["name"]), text: text(&c["text"]) }).collect()
}

fn calls_json(calls: &[Call]) -> String {
    json!(calls.iter().map(|c| json!({"id": c.id, "name": c.name, "text": c.text})).collect::<Vec<_>>()).to_string()
}

/// The text a rule's `input` is matched against, for one tool call.
fn call_text(name: &str, input: &Value) -> String {
    let string = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
    let Value::Object(o) = input else { return if input.is_array() { input.to_string() } else { String::new() } };
    if name == "Bash" {
        return o.get("command").filter(|c| !c.is_null()).map(string).unwrap_or_default();
    }
    let keys = ["file_path", "path", "notebook_path", "pattern", "url", "query"];
    keys.iter().find_map(|k| o.get(*k).filter(|v| !v.is_null())).map_or_else(|| input.to_string(), string)
}

fn text_of(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join(" "),
        _ => String::new(),
    }
}

/// JSON.parse accepts escaped lone surrogates (half an emoji cut by a tool); serde_json does not.
fn parse_line(line: &[u8]) -> Option<Value> {
    serde_json::from_slice(line).ok().or_else(|| {
        static ESCAPE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)\\\\|\\u(d[89ab][0-9a-f]{2})\\u(d[c-f][0-9a-f]{2})|\\ud[89a-f][0-9a-f]{2}").unwrap()
        });
        let text = String::from_utf8_lossy(line);
        let fixed = ESCAPE.replace_all(&text, |c: &regex::Captures| {
            if c.get(1).is_some() || &c[0] == "\\\\" { c[0].to_string() } else { "\\ufffd".to_string() }
        });
        serde_json::from_str(&fixed).ok()
    })
}

pub struct Ingestor<'a> {
    pub db: &'a mut Connection,
    pub cfg: &'a Config,
    pub finder: &'a mut ProjectFinder,
}

impl Ingestor<'_> {
    /// Recomputes cost, category and project of stored rows when a config file changed.
    pub fn apply_config(&mut self) -> rusqlite::Result<bool> {
        let mut changed = false;
        if get_meta(self.db, "pricing_hash")?.as_deref() != Some(&self.cfg.pricing.hash) {
            self.recompute_costs()?;
            changed = true;
        }
        if get_meta(self.db, "categories_hash")?.as_deref() != Some(&self.cfg.categories.hash) {
            self.recompute_categories()?;
            changed = true;
        }
        Ok(changed)
    }

    fn recompute_costs(&mut self) -> rusqlite::Result<()> {
        let tx = self.db.transaction()?;
        {
            let mut st = tx.prepare("SELECT id, model, speed, input, output, cache_creation, cw5m, cw1h, cache_read FROM messages")?;
            let all: Vec<(String, Usage)> = st
                .query_map([], |r| {
                    let text = |i| r.get::<_, Option<String>>(i).map(Option::unwrap_or_default);
                    Ok((r.get(0)?, Usage {
                        model: text(1)?,
                        speed: text(2)?,
                        input: r.get(3)?,
                        output: r.get(4)?,
                        cache_creation: r.get(5)?,
                        cw5m: r.get(6)?,
                        cw1h: r.get(7)?,
                        cache_read: r.get(8)?,
                    }))
                })?
                .collect::<Result<_, _>>()?;
            let mut up = tx.prepare("UPDATE messages SET cost = ?, priced = ? WHERE id = ?")?;
            for (id, u) in all {
                let cost = message_cost(&u, &self.cfg.pricing.data);
                up.execute(params![cost.unwrap_or(0.0), cost.is_some(), id])?;
            }
        }
        set_meta(&tx, "pricing_hash", &self.cfg.pricing.hash)?;
        tx.commit()
    }

    fn recompute_categories(&mut self) -> rusqlite::Result<()> {
        let tx = self.db.transaction()?;
        {
            let ids: Vec<i64> = {
                let mut st = tx.prepare("SELECT rowid FROM messages ORDER BY file, seq")?;
                st.query_map([], |r| r.get(0))?.collect::<Result<_, _>>()?
            };
            let mut get = tx.prepare("SELECT file, turn, cwd, calls FROM messages WHERE rowid = ?")?;
            let mut up = tx.prepare("UPDATE messages SET category = ?, project = ? WHERE rowid = ?")?;
            let mut save = tx.prepare("UPDATE files SET turn_category = ?, project = ? WHERE path = ?")?;
            let mut st: Option<FileState> = None;
            for id in ids {
                let (file, turn, cwd, calls): (String, i64, Option<String>, String) =
                    get.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
                if st.as_ref().is_none_or(|s| s.file != file) {
                    if let Some(s) = &st {
                        save.execute(params![s.turn_category, s.project, s.file])?;
                    }
                    st = Some(FileState { file, turn: -1, turn_category: None, project: None, sub: false });
                }
                let s = st.as_mut().unwrap();
                if s.turn != turn {
                    (s.turn, s.turn_category) = (turn, None);
                }
                let (category, project) = classify(self.cfg, self.finder, s, cwd.as_deref(), &parse_calls(&calls));
                up.execute(params![category, project, id])?;
            }
            if let Some(s) = &st {
                save.execute(params![s.turn_category, s.project, s.file])?;
            }
        }
        set_meta(&tx, "categories_hash", &self.cfg.categories.hash)?;
        tx.commit()
    }

    /// Reads every transcript's new bytes. Returns how many messages were added or updated.
    pub fn scan(&mut self, root: &Path) -> Res<usize> {
        let mut found = Vec::new();
        walk(root, 4, &|n| n.ends_with(".jsonl"), &mut found);
        // Only files whose size differs from the stored offset have something new.
        let mut todo = Vec::new();
        {
            let mut st = self.db.prepare_cached("SELECT offset FROM files WHERE path = ?").map_err(|e| e.to_string())?;
            for p in found {
                let Ok(m) = std::fs::metadata(&p) else { continue };
                let at: Option<i64> = st.query_row([p.to_string_lossy()], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
                if at.unwrap_or(0) != m.len() as i64 {
                    todo.push((m.created().or_else(|_| m.modified()).ok(), p));
                }
            }
        }
        // Oldest first, so the original of a forked or resumed conversation owns its messages.
        todo.sort();
        let mut changed = 0;
        for (_, p) in todo {
            changed += self.ingest_file(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        }
        Ok(changed)
    }

    /// An unreadable file is skipped, so it does not hold back the others, and tried again next
    /// time. A database error is returned: it would be the same for every file.
    fn ingest_file(&mut self, path: &Path) -> Res<usize> {
        let name = path.to_string_lossy().into_owned();
        let Ok(size) = std::fs::metadata(path).map(|m| m.len()) else { return Ok(0) };
        let sql = |e: rusqlite::Error| e.to_string();
        let skip = |e: std::io::Error| {
            crate::util::log(&format!("transcript skipped: {}: {e}", path.display()));
            Ok(0)
        };
        let row: Option<(i64, FileState)> = self
            .db
            .query_row("SELECT offset, turn, turn_category, project FROM files WHERE path = ?", [&name], |r| {
                Ok((r.get(0)?, FileState { file: name.clone(), turn: r.get(1)?, turn_category: r.get(2)?, project: r.get(3)?, sub: false }))
            })
            .optional()
            .map_err(sql)?;
        let known = row.is_some();
        let fresh = || (0, FileState { file: name.clone(), turn: 0, turn_category: None, project: None, sub: false });
        // Truncated or replaced: start over; message ids keep it idempotent.
        let (offset, mut st) = row.filter(|(o, _)| *o as u64 <= size).unwrap_or_else(fresh);
        st.sub = name.contains("/subagents/");
        let mut offset = offset as u64;
        if size == offset {
            return Ok(0);
        }
        let mut file = match std::fs::File::open(path) {
            Ok(f) => f,
            Err(e) => return skip(e),
        };
        if let Err(e) = file.seek(SeekFrom::Start(offset)) {
            return skip(e);
        }
        let mut reader = BufReader::with_capacity(256 * 1024, file.take(size - offset));

        let tx = self.db.transaction().map_err(sql)?;
        if st.sub && !known {
            read_agent_meta(&tx, path).map_err(sql)?;
        }
        let mut changed = 0;
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = match reader.read_until(b'\n', &mut line) {
                Ok(n) => n,
                Err(e) => return skip(e), // rolls back this file
            };
            if n == 0 || line.last() != Some(&b'\n') {
                break; // the last line is still being written; next time
            }
            line.pop();
            if handle_line(&tx, self.cfg, self.finder, &mut st, &line, offset as i64).map_err(sql)? {
                changed += 1;
            }
            offset += n as u64;
        }
        tx.execute(
            "INSERT INTO files(path, offset, size, turn, turn_category, project) VALUES(?,?,?,?,?,?)
             ON CONFLICT(path) DO UPDATE SET offset=excluded.offset, size=excluded.size, turn=excluded.turn,
             turn_category=excluded.turn_category, project=excluded.project",
            params![name, offset as i64, size as i64, st.turn, st.turn_category, st.project],
        )
        .map_err(sql)?;
        tx.commit().map_err(sql)?;
        Ok(changed)
    }

    /// The desktop app keeps its own session titles. Transcript titles are copied into forks,
    /// so the app's title is the better conversation name when it exists.
    pub fn sync_app_titles(&mut self, dir: &Path) -> rusqlite::Result<()> {
        let mut files = Vec::new();
        walk(dir, 3, &|n| n.starts_with("local_") && n.ends_with(".json"), &mut files);
        let tx = self.db.transaction()?;
        for f in files {
            let Some(j) = std::fs::read(&f).ok().and_then(|b| parse_line(&b)) else { continue };
            if let (Some(id), Some(title)) = (j["cliSessionId"].as_str(), j["title"].as_str().filter(|t| !t.is_empty())) {
                tx.prepare_cached(
                    "INSERT INTO sessions(session_id, app_title) VALUES(?1, ?2)
                     ON CONFLICT(session_id) DO UPDATE SET app_title = excluded.app_title WHERE app_title IS NOT excluded.app_title",
                )?
                .execute([id, &js_slice(&redact(title), 140)])?;
            }
        }
        tx.commit()
    }
}

fn read_agent_meta(c: &Connection, path: &Path) -> rusqlite::Result<()> {
    let Some(meta) = std::fs::read(path.with_extension("meta.json")).ok().and_then(|b| parse_line(&b)) else { return Ok(()) };
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    c.execute(
        "INSERT INTO agents(agent_id, session_id, description, agent_type) VALUES(?, NULL, ?, ?) ON CONFLICT(agent_id) DO NOTHING",
        params![stem.strip_prefix("agent-").unwrap_or(&stem), redact(meta["description"].as_str().unwrap_or("")), meta["agentType"].as_str()],
    )
    .map(|_| ())
}

fn has(line: &[u8], needle: &str) -> bool {
    memmem::find(line, needle.as_bytes()).is_some()
}

/// Returns whether a message was added or updated.
fn handle_line(c: &Connection, cfg: &Config, finder: &mut ProjectFinder, st: &mut FileState, line: &[u8], seq: i64) -> rusqlite::Result<bool> {
    let assistant = has(line, r#""type":"assistant""#);
    if !assistant && ![r#""type":"user""#, r#""type":"custom-title""#, r#""type":"agent-name""#].iter().any(|k| has(line, k)) {
        return Ok(false);
    }
    // Tool results are most of the bytes and never start a turn: skip parsing them.
    if !assistant && has(line, r#""tool_use_id""#) && !has(line, r#""kind":"human""#) {
        return Ok(false);
    }
    let Some(d) = parse_line(line) else { return Ok(false) };
    match d["type"].as_str() {
        Some("user") => on_user(c, st, &d).map(|()| false),
        Some("custom-title") => on_title(c, &d, &d["customTitle"], true).map(|()| false),
        Some("agent-name") => on_title(c, &d, &d["agentName"], false).map(|()| false),
        Some("assistant") => on_assistant(c, cfg, finder, st, &d, seq),
        _ => Ok(false),
    }
}

fn on_user(c: &Connection, st: &mut FileState, d: &Value) -> rusqlite::Result<()> {
    static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</?[a-z_-]+(\s[^>]*)?>").unwrap());
    let content = &d["message"]["content"];
    if d["isMeta"] == true || content.as_array().is_some_and(|a| a.iter().any(|b| b["type"] == "tool_result")) {
        return Ok(());
    }
    st.turn += 1;
    st.turn_category = None;
    let Some(id) = d["sessionId"].as_str() else { return Ok(()) };
    if st.sub || d["origin"]["kind"] != "human" {
        return Ok(());
    }
    let text = text_of(content);
    let text = TAGS.replace_all(&text, " ").split_whitespace().collect::<Vec<_>>().join(" ");
    let prompt = js_slice(&redact(&text), 140);
    if !prompt.is_empty() {
        c.prepare_cached(
            "INSERT INTO sessions(session_id, first_prompt) VALUES(?1, ?2) ON CONFLICT(session_id)
             DO UPDATE SET first_prompt = excluded.first_prompt WHERE COALESCE(first_prompt, '') = ''",
        )?
        .execute([id, &prompt])?;
    }
    Ok(())
}

/// A name the user set wins over a generated one.
fn on_title(c: &Connection, d: &Value, title: &Value, custom: bool) -> rusqlite::Result<()> {
    let (Some(id), Some(title)) = (d["sessionId"].as_str(), title.as_str().map(str::trim).filter(|t| !t.is_empty())) else { return Ok(()) };
    c.prepare_cached(
        "INSERT INTO sessions(session_id, title, title_is_custom) VALUES(?1, ?2, ?3) ON CONFLICT(session_id)
         DO UPDATE SET title = excluded.title, title_is_custom = excluded.title_is_custom
         WHERE excluded.title_is_custom = 1 OR title_is_custom = 0",
    )?
    .execute(params![id, js_slice(&redact(title), 140), custom])
    .map(|_| ())
}

fn on_assistant(c: &Connection, cfg: &Config, finder: &mut ProjectFinder, st: &mut FileState, d: &Value, seq: i64) -> rusqlite::Result<bool> {
    let m = &d["message"];
    let (Some(id), Some(model), Some(ts)) = (m["id"].as_str(), m["model"].as_str(), d["timestamp"].as_str()) else { return Ok(false) };
    let Some(at) = parse_iso(ts).filter(|_| model != "<synthetic>") else { return Ok(false) };
    let u = &m["usage"];
    let n = |v: &Value| v.as_i64().unwrap_or(0);
    let mut usage = Usage {
        model: model.into(),
        speed: u["speed"].as_str().filter(|s| !s.is_empty()).unwrap_or("standard").into(),
        input: n(&u["input_tokens"]),
        output: n(&u["output_tokens"]),
        cache_creation: n(&u["cache_creation_input_tokens"]),
        cw5m: n(&u["cache_creation"]["ephemeral_5m_input_tokens"]),
        cw1h: n(&u["cache_creation"]["ephemeral_1h_input_tokens"]),
        cache_read: n(&u["cache_read_input_tokens"]),
    };
    let blocks = m["content"].as_array().map_or(&[][..], Vec::as_slice);
    let calls: Vec<Call> = blocks
        .iter()
        .filter(|b| b["type"] == "tool_use")
        .map(|b| {
            let name = b["name"].as_str().unwrap_or("").to_string();
            let text = js_slice(&redact(&call_text(&name, &b["input"])), MAX_CALL_TEXT);
            Call { id: b["id"].clone(), name, text }
        })
        .collect();
    let cwd = d["cwd"].as_str().filter(|s| !s.is_empty());

    let existing = c
        .prepare_cached("SELECT file, calls, category, project, input, output, cache_creation, cw5m, cw1h, cache_read FROM messages WHERE id = ?")?
        .query_row([id], |r| {
            let seen = [r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get::<_, i64>(9)?];
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?, seen))
        })
        .optional()?;

    let Some((file, prev, category, project, seen)) = existing else {
        let (category, project) = classify(cfg, finder, st, cwd, &calls);
        let cost = message_cost(&usage, &cfg.pricing.data);
        let (session, agent) = (d["sessionId"].as_str(), d["agentId"].as_str());
        c.prepare_cached(
            "INSERT INTO messages(id, file, seq, turn, session_id, agent_id, is_subagent, ts, cwd, day, model, speed,
              input, output, cache_creation, cw5m, cw1h, cache_read, calls, project, category, cost, priced)
             VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
        )?
        .execute(params![
            id, st.file, seq, st.turn, session, agent, st.sub, ts, cwd, local_day(at), usage.model, usage.speed, usage.input, usage.output,
            usage.cache_creation, usage.cw5m, usage.cw1h, usage.cache_read, calls_json(&calls), project, category, cost.unwrap_or(0.0), cost.is_some()
        ])?;
        if let (true, Some(agent)) = (st.sub, agent) {
            c.prepare_cached("UPDATE agents SET session_id = ? WHERE agent_id = ? AND session_id IS NULL")?.execute(params![session, agent])?;
        }
        return Ok(true);
    };
    if file != st.file {
        return Ok(false); // copied history (fork or resume): already counted
    }

    // The same message streamed over several lines: merge tool calls, keep the largest usage.
    let mut merged = parse_calls(&prev);
    let before = merged.len();
    let ids: HashSet<String> = merged.iter().map(|x| x.id.to_string()).collect();
    merged.extend(calls.into_iter().filter(|x| !ids.contains(&x.id.to_string())));
    let slots = [&mut usage.input, &mut usage.output, &mut usage.cache_creation, &mut usage.cw5m, &mut usage.cw1h, &mut usage.cache_read];
    for (slot, old) in slots.into_iter().zip(seen) {
        *slot = old.max(*slot);
    }
    let (category, project) = if merged.len() == before {
        (category, project)
    } else {
        let (a, b) = classify(cfg, finder, st, cwd, &merged);
        (Some(a), Some(b))
    };
    let cost = message_cost(&usage, &cfg.pricing.data);
    c.prepare_cached(
        "UPDATE messages SET input=?, output=?, cache_creation=?, cw5m=?, cw1h=?, cache_read=?, calls=?, project=?, category=?, cost=?, priced=? WHERE id=?",
    )?
    .execute(params![
        usage.input, usage.output, usage.cache_creation, usage.cw5m, usage.cw1h, usage.cache_read, calls_json(&merged), project, category,
        cost.unwrap_or(0.0), cost.is_some(), id
    ])?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;
    use std::io::Write;

    struct Bed {
        dir: TempDir,
        db: Connection,
        cfg: Config,
        finder: ProjectFinder,
    }

    impl Bed {
        fn new() -> Self {
            let dir = TempDir::new();
            std::fs::create_dir_all(dir.path("t/p/s/subagents")).unwrap();
            let db = open_db(&dir.path("usage.db")).unwrap();
            let cfg = Config::load(&dir.path("none")).unwrap();
            Self { dir, db, cfg, finder: ProjectFinder::default() }
        }
        fn append(&self, file: &str, text: &str) {
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.path("t/p").join(file)).unwrap();
            f.write_all(text.as_bytes()).unwrap();
        }
        fn scan(&mut self) -> usize {
            let root = self.dir.path("t");
            Ingestor { db: &mut self.db, cfg: &self.cfg, finder: &mut self.finder }.scan(&root).unwrap()
        }
        fn one<T: rusqlite::types::FromSql>(&self, sql: &str) -> T {
            self.db.query_row(sql, [], |r| r.get(0)).unwrap()
        }
    }

    fn assistant(id: &str, output: i64, call: Option<(&str, &str)>) -> String {
        let content = call.map_or(json!([]), |(cid, cmd)| json!([{"type": "tool_use", "id": cid, "name": "Bash", "input": {"command": cmd}}]));
        json!({"type": "assistant", "sessionId": "S", "timestamp": "2026-12-01T10:00:00.000Z", "cwd": "/w/app",
            "message": {"id": id, "model": "claude-opus-5-5", "usage": {"output_tokens": output}, "content": content}})
        .to_string()
            + "\n"
    }

    fn user(text: &str) -> String {
        json!({"type": "user", "sessionId": "S", "origin": {"kind": "human"}, "message": {"content": text}}).to_string() + "\n"
    }

    #[test]
    fn merges_streamed_lines_and_reads_incrementally() {
        let mut b = Bed::new();
        b.append("a.jsonl", &(user("<b>Fix</b>  the sk-abcdefghijkl bug") + &assistant("m1", 5, Some(("c1", "npm test")))));
        let second = assistant("m1", 100, Some(("c2", "npm test")));
        b.append("a.jsonl", &second[..40]);
        assert_eq!(b.scan(), 1);
        assert_eq!(b.scan(), 0, "a partial last line waits");
        b.append("a.jsonl", &second[40..]);
        assert_eq!(b.scan(), 1);
        assert_eq!(b.one::<i64>("SELECT COUNT(*) FROM messages"), 1);
        assert_eq!(b.one::<i64>("SELECT output FROM messages"), 100);
        assert_eq!(b.one::<f64>("SELECT cost FROM messages"), 0.002);
        assert_eq!(b.one::<String>("SELECT category FROM messages"), "testing");
        assert_eq!(b.one::<String>("SELECT project FROM messages"), "app");
        assert_eq!(parse_calls(&b.one::<String>("SELECT calls FROM messages")).len(), 2);
        assert_eq!(b.one::<String>("SELECT first_prompt FROM sessions"), "Fix the sk-a…[redacted] bug");
        assert_eq!(b.scan(), 0);
    }

    #[test]
    fn an_unreadable_transcript_does_not_hold_back_the_rest() {
        use std::os::unix::fs::PermissionsExt;
        let mut b = Bed::new();
        b.append("a.jsonl", &assistant("m1", 1, None));
        b.append("b.jsonl", &assistant("m2", 1, None));
        let mode = |m| std::fs::set_permissions(b.dir.path("t/p/a.jsonl"), std::fs::Permissions::from_mode(m)).unwrap();
        mode(0o000);
        let root = b.dir.path("t");
        let mut scan = || Ingestor { db: &mut b.db, cfg: &b.cfg, finder: &mut b.finder }.scan(&root).unwrap();
        assert_eq!(scan(), 1);
        mode(0o644);
        assert_eq!(scan(), 1, "read once it can be");
        b.append("c.jsonl", &assistant("m3", 1, None));
        b.db.execute_batch("ALTER TABLE messages RENAME TO away").unwrap();
        let failed = Ingestor { db: &mut b.db, cfg: &b.cfg, finder: &mut b.finder }.scan(&root);
        assert!(failed.is_err(), "a database error is reported, not skipped");
    }

    #[test]
    fn copied_history_counts_once_and_text_inherits_the_turn() {
        let mut b = Bed::new();
        b.append("a.jsonl", &(user("go") + &assistant("m1", 1, Some(("c", "git status"))) + &assistant("m2", 1, None)));
        assert_eq!(b.scan(), 2);
        b.append("fork.jsonl", &(assistant("m1", 1, None) + &user("next") + &assistant("m3", 1, None)));
        assert_eq!(b.scan(), 1);
        assert_eq!(b.one::<String>("SELECT category FROM messages WHERE id = 'm2'"), "github");
        assert_eq!(b.one::<String>("SELECT category FROM messages WHERE id = 'm3'"), "chat");
    }

    #[test]
    fn a_custom_title_wins_and_subagents_are_marked() {
        let mut b = Bed::new();
        let title = |k: &str, f: &str, v: &str| json!({"type": k, "sessionId": "S", f: v}).to_string() + "\n";
        b.append("a.jsonl", &(title("custom-title", "customTitle", "Mine") + &title("agent-name", "agentName", "Generated")));
        std::fs::write(b.dir.path("t/p/s/subagents/agent-x1.meta.json"), r#"{"description":"Look","agentType":"Explore"}"#).unwrap();
        let line = assistant("m9", 1, None).replace(r#""cwd""#, r#""agentId":"x1","cwd""#);
        b.append("s/subagents/agent-x1.jsonl", &line);
        b.scan();
        assert_eq!(b.one::<String>("SELECT title FROM sessions"), "Mine");
        assert_eq!(b.one::<i64>("SELECT is_subagent FROM messages"), 1);
        assert_eq!(b.one::<String>("SELECT session_id || agent_type FROM agents"), "SExplore");
    }

    #[test]
    fn config_changes_recompute_stored_rows() {
        let mut b = Bed::new();
        b.append("a.jsonl", &(user("go") + &assistant("m1", 1_000_000, Some(("c", "git status")))));
        b.scan();
        std::fs::create_dir_all(b.dir.path("u")).unwrap();
        std::fs::write(b.dir.path("u/pricing.json"), r#"{"models":{"claude-opus-5-5":{"output":7}}}"#).unwrap();
        std::fs::write(b.dir.path("u/categories.json"), r#"{"rules":[{"category":"mine","tool":"^Bash$"}],"projects":{"root":"/w"}}"#).unwrap();
        b.cfg = Config::load(&b.dir.path("u")).unwrap();
        let mut run = || Ingestor { db: &mut b.db, cfg: &b.cfg, finder: &mut b.finder }.apply_config().unwrap();
        assert!(run());
        assert!(!run());
        assert_eq!(b.one::<f64>("SELECT cost FROM messages"), 7.0);
        assert_eq!(b.one::<String>("SELECT category FROM messages"), "mine");
    }

    #[test]
    fn accepts_lone_surrogates_like_json_parse() {
        let v = parse_line(br#"{"a":"x\ud83d","b":"\ud83d\ude00","c":"\\ud83d"}"#).unwrap();
        assert_eq!(v, json!({"a": "x\u{fffd}", "b": "😀", "c": "\\ud83d"}));
    }
}
