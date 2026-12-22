//! Optional Claude Code status line. Claude Code pipes a JSON status to it; when it carries
//! `rate_limits`, the real share of the limits used is saved for the Claude page.
use crate::util::{iso, now_ms};
use serde_json::{Map, Value, json};
use std::io::{Read, Write};
use std::path::Path;

fn reading(status: &Value) -> Map<String, Value> {
    let pick = |k: &str| {
        let w = &status["rate_limits"][k];
        (w["used_percentage"].is_number() && w["resets_at"].is_number())
            .then(|| (k.to_string(), json!({"used_percentage": w["used_percentage"], "resets_at": w["resets_at"]})))
    };
    ["five_hour", "seven_day"].into_iter().filter_map(pick).collect()
}

fn line(status: &Value, reading: &Map<String, Value>) -> String {
    let mut parts = vec![status["model"]["display_name"].as_str().unwrap_or("Claude").to_string()];
    let pct = |w: &Value| w["used_percentage"].as_f64().unwrap_or(0.0).round();
    if let Some(w) = reading.get("five_hour") {
        let t = w["resets_at"].as_f64().unwrap_or(0.0) as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        unsafe { libc::localtime_r(&t, &mut tm) };
        parts.push(format!("5h {}% · resets {:02}:{:02}", pct(w), tm.tm_hour, tm.tm_min));
    }
    if let Some(w) = reading.get("seven_day") {
        parts.push(format!("week {}%", pct(w)));
    }
    parts.join("  ·  ")
}

/// Appends the reading when it differs from the last one saved.
fn save_changed(dir: &Path, reading: &Map<String, Value>) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let key = json!(reading).to_string();
    let last = dir.join("rate-limits.last");
    if std::fs::read_to_string(&last).is_ok_and(|l| l == key) {
        return Ok(());
    }
    save(dir, reading)?;
    std::fs::write(last, key)
}

/// Appends the reading with the current time.
pub fn save(dir: &Path, reading: &Map<String, Value>) -> std::io::Result<()> {
    let mut row = Map::from_iter([("ts".to_string(), json!(iso(now_ms())))]);
    row.extend(reading.clone());
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("rate-limits.jsonl"))?;
    writeln!(f, "{}", json!(row))
}

pub fn run(dir: &Path) {
    let mut raw = String::new();
    let _ = std::io::stdin().read_to_string(&mut raw);
    let status = serde_json::from_str(&raw).unwrap_or(Value::Null);
    let r = reading(&status);
    if !r.is_empty() {
        let _ = save_changed(dir, &r); // never break the status line
    }
    print!("{}", line(&status, &r));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn saves_each_new_reading_once() {
        let d = TempDir::new();
        let s = json!({"model": {"display_name": "Opus"}, "rate_limits": {"seven_day": {"used_percentage": 26.6, "resets_at": 1}, "five_hour": {"used_percentage": 3}}});
        let r = reading(&s);
        assert_eq!(line(&s, &r), "Opus  ·  week 27%");
        save_changed(&d.path("x"), &r).unwrap();
        save_changed(&d.path("x"), &r).unwrap();
        let saved = std::fs::read_to_string(d.path("x/rate-limits.jsonl")).unwrap();
        assert_eq!(saved.lines().count(), 1);
        assert_eq!(crate::claude::windows::last_reading(&d.path("x/rate-limits.jsonl")).unwrap()["seven_day"]["resets_at"], 1);
        assert_eq!(line(&Value::Null, &Map::new()), "Claude");
    }
}
