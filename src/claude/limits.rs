//! The real share of the plan limits, as Claude Code itself reports it. `claude -p /usage` runs no
//! model and uses no tokens; it needs Claude Code installed and signed in to the plan. Its text is
//! not a documented format, so anything unexpected counts as no reading.
use crate::util::{days_from_civil, home, now_ms};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(30);
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Why there is no reading.
#[derive(Debug, PartialEq)]
pub enum Fail {
    /// Claude Code for the terminal is not on this Mac.
    Missing,
    /// It is, at this path, but nobody signed in.
    SignedOut(PathBuf),
    Other(String),
}

impl Fail {
    /// What the user can do about it, for the page and the app.
    pub fn setup(&self) -> Value {
        match self {
            Fail::Missing => json!({"need": "install"}),
            Fail::SignedOut(path) => json!({"need": "signin", "command": path}),
            Fail::Other(_) => Value::Null,
        }
    }
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Fail::Missing => f.write_str("Claude Code not found"),
            Fail::SignedOut(_) => f.write_str("Claude Code is not signed in"),
            Fail::Other(e) => f.write_str(e),
        }
    }
}

/// MAC_PANEL_CLAUDE names the command; "off" disables the readings.
fn command() -> Result<PathBuf, Fail> {
    if let Some(p) = std::env::var_os("MAC_PANEL_CLAUDE") {
        if p == "off" {
            return Err(Fail::Other("turned off".into()));
        }
        return Some(PathBuf::from(p)).filter(|p| p.is_file()).ok_or(Fail::Missing);
    }
    find(&home(), &["/opt/homebrew/bin", "/usr/local/bin"]).ok_or(Fail::Missing)
}

/// Where the installers leave it: the native one, Homebrew, npm, and the usual Node managers.
fn find(home: &Path, system: &[&str]) -> Option<PathBuf> {
    let own = [".local/bin", ".claude/local", ".npm-global/bin", ".bun/bin", ".volta/bin"].map(|d| home.join(d));
    let mut nvm: Vec<_> = std::fs::read_dir(home.join(".nvm/versions/node")).into_iter().flatten().flatten().map(|d| d.path().join("bin")).collect();
    nvm.sort();
    let system = system.iter().map(PathBuf::from);
    let mut all = own[..1].iter().cloned().chain(system).chain(own[1..].iter().cloned()).chain(nvm.into_iter().rev());
    all.find_map(|d| Some(d.join("claude")).filter(|p| p.is_file()))
}

/// Asks Claude Code. No user settings, hooks or MCP servers are loaded and no session is saved.
pub fn query(cwd: &Path) -> Result<Map<String, Value>, Fail> {
    let claude = command()?;
    let ask = |args: &[&str]| run(&claude, args, cwd).map_err(Fail::Other);
    let v = ask(&["-p", "/usage", "--output-format", "json", "--setting-sources", "", "--strict-mcp-config", "--no-session-persistence"])?;
    let r = parse(v["result"].as_str().unwrap_or(""), now_ms());
    if !r.is_empty() {
        return Ok(r);
    }
    // The same empty answer comes from another account type or a changed text: only a clear "no" counts.
    if ask(&["auth", "status"])?["loggedIn"] == false {
        return Err(Fail::SignedOut(claude));
    }
    Err(Fail::Other("no plan limits in the answer".into()))
}

/// Runs Claude Code and reads its JSON answer.
fn run(claude: &Path, args: &[&str], cwd: &Path) -> Result<Value, String> {
    // Installed with npm it is a script that needs the `node` next to it.
    let beside = claude.parent().unwrap_or(Path::new("/")).display();
    let mut cmd = Command::new(claude);
    cmd.args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", format!("/usr/bin:/bin:/usr/sbin:/sbin:/opt/homebrew/bin:/usr/local/bin:{beside}"))
        .env("TZ", "UTC") // reset times come in this zone
        .env("DISABLE_AUTOUPDATER", "1")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped());
    for k in ["HOME", "USER", "CLAUDE_CONFIG_DIR"] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let until = Instant::now() + TIMEOUT;
    // The answer is a few KB, well under what the pipe holds, so it can be read at the end.
    while child.try_wait().map_err(|e| e.to_string())?.is_none() {
        if Instant::now() > until {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Claude Code did not answer in time".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    serde_json::from_slice(&out.stdout).map_err(|_| "unexpected answer from Claude Code".into())
}

/// Reads "Current session: 30% used · … · resets Dec 22 at 3:50pm (UTC)" and the weekly line, in
/// the shape of the status line's `rate_limits`.
fn parse(text: &str, now: i64) -> Map<String, Value> {
    let part = |key: &str, label: &str| {
        let rest = text.lines().find_map(|l| l.trim().strip_prefix(label))?;
        let used: f64 = rest.split_once("% used")?.0.trim().parse().ok()?;
        let at = resets(rest.split_once("resets ")?.1, now)?;
        Some((key.to_string(), json!({"used_percentage": used, "resets_at": at / 1000})))
    };
    [part("five_hour", "Current session:"), part("seven_day", "Current week (all models):")].into_iter().flatten().collect()
}

/// "Dec 22 at 3:50pm (UTC)" in ms. The year is the one that puts it nearest to now.
fn resets(s: &str, now: i64) -> Option<i64> {
    let (when, zone) = s.split_once(" (")?;
    if !zone.starts_with("UTC)") {
        return None;
    }
    let (date, time) = when.split_once(" at ")?;
    let (month, day) = date.split_once(' ')?;
    let month = MONTHS.iter().position(|m| *m == month)? as i64 + 1;
    let day: i64 = day.parse().ok()?;
    let (clock, pm) = time.strip_suffix("pm").map(|c| (c, true)).or_else(|| time.strip_suffix("am").map(|c| (c, false)))?;
    let (h, m) = clock.split_once(':').unwrap_or((clock, "0"));
    let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
    if !(1..=31).contains(&day) || !(1..=12).contains(&h) || !(0..60).contains(&m) {
        return None;
    }
    let of_day = ((h % 12 + if pm { 12 } else { 0 }) * 60 + m) * 60_000;
    let year = 1970 + now / 31_556_952_000;
    (year - 1..=year + 1).map(|y| days_from_civil(y, month, day) * 86_400_000 + of_day).min_by_key(|t| (t - now).abs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{testing::TempDir, util::parse_iso};

    #[test]
    fn finds_claude_where_the_installers_leave_it() {
        let d = TempDir::new();
        let put = |p: &str| {
            let p = d.path(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, "").unwrap();
            p
        };
        let brew = d.path("brew");
        let look = || find(&d.path("home"), &[brew.to_str().unwrap()]);
        assert_eq!(look(), None);
        for p in ["home/.nvm/versions/node/v22.1.0/bin/claude", "home/.bun/bin/claude", "brew/claude", "home/.local/bin/claude"] {
            assert_eq!(Some(put(p)), look(), "each one wins over the previous");
        }
    }

    #[test]
    fn reads_the_answer() {
        let now = parse_iso("2026-12-29T13:30:00.000Z").unwrap();
        let text = "You are currently using your subscription\n\nCurrent session: 30% used · 2h 41m of 5h · resets Dec 29 at 3:50pm (UTC)\n\
                    Current week (all models): 16.5% used · day 3 of 7 · resets Jan 2 at 12am (UTC)\nCurrent week (Fable): 0% used · resets Jan 2 at 2pm (UTC)\n";
        let r = parse(text, now);
        let at = |k: &str| r[k]["resets_at"].as_i64().unwrap() * 1000;
        assert_eq!((r["five_hour"]["used_percentage"].as_f64(), r["seven_day"]["used_percentage"].as_f64()), (Some(30.0), Some(16.5)));
        assert_eq!(at("five_hour"), parse_iso("2026-12-29T15:50:00.000Z").unwrap());
        assert_eq!(at("seven_day"), parse_iso("2027-01-02T00:00:00.000Z").unwrap(), "the year turns");
    }

    #[test]
    fn anything_unexpected_is_no_reading() {
        assert!(parse("Estimated cost: $0.0000\nUsage: 0 input", 0).is_empty(), "signed out");
        for s in ["Current session: 0% used", "Current session: x% used · resets Dec 22 at 3pm (UTC)", "Current session: 3% used · resets Dec 22 at 3pm (Europe/Madrid)", "Current session: 3% used · resets Dec 99 at 3pm (UTC)"] {
            assert!(parse(s, 0).is_empty(), "{s}");
        }
    }
}
