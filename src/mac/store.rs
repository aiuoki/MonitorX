//! Long-term history: one system row per minute and one row per app per 5 minutes, only for apps
//! that used something. About 1.5 MB a day.
//! What is older than `keep_days` moves to a summary that stays forever: one row per hour, with its
//! peaks and the apps behind them, and one per app and local day. About 11 MB a year.
//! Every hour is either in the detail or in the summary, never in both, so a total is their sum.
use crate::db::{self, Res, f, rows};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub const SYSTEM_STEP: i64 = 60_000;
pub const APPS_STEP: i64 = 5 * 60_000;
/// 2026-12-23 00:00 UTC, see `traffic`.
const FIXED: i64 = 1_797_984_000_000;
/// Apps named for each peak.
const TOP: usize = 3;
const HOUR: i64 = 60 * 60_000;
const DAY: i64 = 24 * HOUR;
/// Apps move to the summary in these: a local day is a whole number of them in every time zone.
const BLOCK: i64 = 15 * 60_000;
const MIN_MEMORY: f64 = 50.0 * 1024.0 * 1024.0;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS system (
  t INTEGER PRIMARY KEY, cpu REAL, mem_used REAL, app REAL, wired REAL, compressed REAL,
  swap REAL, gpu REAL, rx REAL, tx REAL, io REAL
);
CREATE TABLE IF NOT EXISTS apps (
  t INTEGER NOT NULL, name TEXT NOT NULL, cpu_s REAL, gpu_s REAL, mem_avg REAL, mem_peak REAL,
  PRIMARY KEY (t, name)
);
CREATE INDEX IF NOT EXISTS apps_name ON apps(name, t);
CREATE TABLE IF NOT EXISTS hours (
  t INTEGER PRIMARY KEY, minutes INTEGER, cpu REAL, mem_used REAL, app REAL, wired REAL, compressed REAL,
  swap REAL, gpu REAL, rx REAL, tx REAL, io REAL, cpu_peak REAL, cpu_at INTEGER, cpu_apps TEXT,
  mem_peak REAL, mem_at INTEGER, mem_apps TEXT, gpu_peak REAL, gpu_at INTEGER, gpu_apps TEXT, swap_peak REAL
);
CREATE TABLE IF NOT EXISTS day_apps (
  day TEXT NOT NULL, name TEXT NOT NULL, slots INTEGER, cpu_s REAL, gpu_s REAL, mem_sum REAL, mem_peak REAL,
  last INTEGER, PRIMARY KEY (day, name)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS app_blocks (t INTEGER PRIMARY KEY, day TEXT NOT NULL, slots INTEGER);
CREATE TABLE IF NOT EXISTS hour_peaks (
  hour INTEGER NOT NULL, kind TEXT NOT NULL, peak REAL, at INTEGER, apps TEXT, PRIMARY KEY (hour, kind)
) WITHOUT ROWID;
-- Made by a first version of the summary, which repeated what the detail still had.
DROP TABLE IF EXISTS app_days;
DELETE FROM hours WHERE EXISTS (SELECT 1 FROM system s WHERE s.t >= hours.t AND s.t < hours.t + 3600000);";

const HOUR_COLUMNS: &str = "t, minutes, cpu, mem_used, app, wired, compressed, swap, gpu, rx, tx, io, cpu_peak, cpu_at, cpu_apps,
  mem_peak, mem_at, mem_apps, gpu_peak, gpu_at, gpu_apps, swap_peak";
const DAY_COLUMNS: &str = "day, name, slots, cpu_s, gpu_s, mem_sum, mem_peak, last";
/// A day can be completed in parts: `day_apps` is always added to.
const ADD_TO_DAY: &str = "ON CONFLICT DO UPDATE SET slots = slots + excluded.slots, cpu_s = cpu_s + excluded.cpu_s, gpu_s = gpu_s + excluded.gpu_s,
  mem_sum = mem_sum + excluded.mem_sum, mem_peak = MAX(mem_peak, excluded.mem_peak), last = MAX(last, excluded.last)";
/// When a local `day` starts, in ms.
const DAY_START: &str = "CAST(strftime('%s', day, 'utc') AS INTEGER) * 1000";

/// Totals of one app over a stretch of time.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppTotals {
    pub name: String,
    pub cpu_seconds: f64,
    pub gpu_seconds: f64,
    pub memory_avg: f64,
    pub memory_peak: f64,
}

/// cpu, mem_used, app, wired, compressed, swap, gpu, rx, tx, io
pub type SystemRow = [Option<f64>; 10];

pub struct Store {
    db: Connection,
    path: PathBuf,
    pub keep_days: i64,
}

impl Store {
    pub fn open(path: &Path, keep_days: i64) -> Res<Self> {
        Ok(Self { db: db::open(path, SCHEMA).map_err(|e| e.to_string())?, path: path.into(), keep_days })
    }

    pub fn save_system(&self, t: i64, r: &SystemRow) -> rusqlite::Result<()> {
        let sql = "INSERT OR REPLACE INTO system(t, cpu, mem_used, app, wired, compressed, swap, gpu, rx, tx, io) VALUES(?,?,?,?,?,?,?,?,?,?,?)";
        let mut st = self.db.prepare_cached(sql)?;
        st.execute(params![t, r[0], r[1], r[2], r[3], r[4], r[5], r[6], r[7], r[8], r[9]]).map(|_| ())
    }

    /// Keeps the apps of a minute when it is the busiest of its hour so far: the 5-minute totals of
    /// the apps would hide who caused a short peak. `seconds` is the time `apps` covers.
    pub fn save_peaks(&self, t: i64, r: &SystemRow, seconds: f64, apps: &[AppTotals]) -> rusqlite::Result<()> {
        let share = |s: f64| s * 100.0 / seconds;
        let kinds: [(&str, Option<f64>, &dyn Fn(&AppTotals) -> f64); 3] =
            [("cpu", r[0], &|a| share(a.cpu_seconds)), ("mem", r[1], &|a| a.memory_avg), ("gpu", r[6], &|a| share(a.gpu_seconds))];
        for (kind, peak, used) in kinds {
            let mut top: Vec<_> = apps.iter().map(|a| (&a.name, used(a))).filter(|(_, v)| *v > 0.0).collect();
            top.sort_by(|a, b| b.1.total_cmp(&a.1));
            top.truncate(TOP);
            let sql = "INSERT INTO hour_peaks(hour, kind, peak, at, apps) VALUES(?, ?, ?, ?, ?)
                       ON CONFLICT DO UPDATE SET peak = excluded.peak, at = excluded.at, apps = excluded.apps WHERE excluded.peak > peak";
            if peak.is_some() {
                let text = json!({"seconds": SYSTEM_STEP / 1000, "apps": top}).to_string();
                self.db.prepare_cached(sql)?.execute(params![t.div_euclid(HOUR) * HOUR, kind, peak, t, text])?;
            }
        }
        Ok(())
    }

    pub fn save_apps(&mut self, t: i64, apps: &[AppTotals]) -> rusqlite::Result<()> {
        let tx = self.db.transaction()?;
        {
            let mut st = tx.prepare_cached("INSERT OR REPLACE INTO apps(t, name, cpu_s, gpu_s, mem_avg, mem_peak) VALUES(?,?,?,?,?,?)")?;
            for a in apps.iter().filter(|a| a.memory_avg >= MIN_MEMORY || a.cpu_seconds >= 1.0 || a.gpu_seconds > 0.0) {
                st.execute(params![t, a.name, a.cpu_seconds, a.gpu_seconds, a.memory_avg, a.memory_peak])?;
            }
        }
        tx.commit()
    }

    /// One hour from the saved minutes: averages, the busiest minute of each kind, and the apps that
    /// used the most in it (in the 5 minutes around it, for history from before `save_peaks`). `None` when nothing was saved.
    fn hour(&self, t: i64) -> rusqlite::Result<Option<Map<String, Value>>> {
        let end = t + HOUR;
        let mut h = rows(
            &self.db,
            "SELECT COUNT(*) AS minutes, AVG(cpu) AS cpu, AVG(mem_used) AS mem_used, AVG(app) AS app, AVG(wired) AS wired,
              AVG(compressed) AS compressed, AVG(swap) AS swap, AVG(gpu) AS gpu, AVG(rx) AS rx, AVG(tx) AS tx, AVG(io) AS io,
              MAX(swap) AS swap_peak FROM system WHERE t >= ? AND t < ?",
            [t, end],
        )?
        .swap_remove(0);
        if h["minutes"] == 0 {
            return Ok(None);
        }
        h.insert("t".into(), json!(t));
        let of_slot = format!("* 100.0 / {}", APPS_STEP / 1000);
        for (kind, column, used) in [("cpu", "cpu", format!("cpu_s {of_slot}")), ("mem", "mem_used", "mem_avg".into()), ("gpu", "gpu", format!("gpu_s {of_slot}"))] {
            let sql = format!("SELECT {column} AS v, t FROM system WHERE t >= ? AND t < ? AND {column} IS NOT NULL ORDER BY v DESC, t LIMIT 1");
            let peak = rows(&self.db, &sql, [t, end])?.pop().unwrap_or_default();
            let at = peak.get("t").and_then(Value::as_i64);
            let sql = format!("SELECT name, {used} AS v FROM apps WHERE t = ? AND v > 0 ORDER BY v DESC LIMIT {TOP}");
            let slot: Vec<_> = rows(&self.db, &sql, [at.unwrap_or(-1).div_euclid(APPS_STEP) * APPS_STEP])?.iter().map(|a| json!([a["name"], a["v"]])).collect();
            let exact: Option<String> =
                self.db.query_row("SELECT apps FROM hour_peaks WHERE hour = ? AND kind = ? AND at = ?", params![t, kind, at], |r| r.get(0)).optional()?;
            h.insert(format!("{kind}_peak"), peak.get("v").cloned().unwrap_or(Value::Null));
            h.insert(format!("{kind}_at"), json!(at));
            h.insert(format!("{kind}_apps"), json!(exact.unwrap_or_else(|| json!({"seconds": APPS_STEP / 1000, "apps": slot}).to_string())));
        }
        Ok(Some(h))
    }

    /// Each hour in [from, to) with its peaks, from the summary or, when recent, from the minutes.
    pub fn peaks(&self, from: i64, to: i64) -> rusqlite::Result<Value> {
        let saved = rows(&self.db, &format!("SELECT {HOUR_COLUMNS} FROM hours WHERE t >= ? AND t < ?"), [from.div_euclid(HOUR) * HOUR, to])?;
        let mut hours = Vec::new();
        let mut t = from.div_euclid(HOUR) * HOUR;
        while t < to {
            let h = match saved.iter().find(|h| h["t"] == t) {
                Some(h) => Some(h.clone()),
                None => self.hour(t)?,
            };
            if let Some(h) = h {
                let kind = |k: &str| {
                    let used: Value = h[&format!("{k}_apps")].as_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
                    json!({"avg": h[if k == "mem" { "mem_used" } else { k }], "peak": h[&format!("{k}_peak")], "at": h[&format!("{k}_at")], "seconds": used["seconds"], "apps": used["apps"]})
                };
                hours.push(json!({"t": t, "minutes": h["minutes"], "cpu": kind("cpu"), "memory": kind("mem"), "gpu": kind("gpu")}));
            }
            t += HOUR;
        }
        Ok(json!({"from": from, "to": to, "first": self.first()?, "hours": hours}))
    }

    fn first(&self) -> rusqlite::Result<Option<i64>> {
        self.db.query_row("SELECT MIN(t) FROM (SELECT MIN(t) AS t FROM system UNION ALL SELECT MIN(t) FROM hours)", [], |r| r.get(0))
    }

    /// Moves the hours older than `keep_days` from the detail to the summary, all or nothing.
    /// At least a day is kept: a failed save is retried from memory for half an hour.
    pub fn prune(&mut self, now: i64) -> rusqlite::Result<()> {
        let cutoff = (now - self.keep_days.max(1) * DAY).div_euclid(HOUR) * HOUR;
        let old = rows(&self.db, "SELECT DISTINCT t / ?1 * ?1 AS h FROM system WHERE t < ?2", [HOUR, cutoff])?;
        let hours = old.iter().filter_map(|r| self.hour(r["h"].as_i64()?).transpose()).collect::<rusqlite::Result<Vec<_>>>()?;
        let tx = self.db.transaction()?;
        {
            let columns: Vec<_> = HOUR_COLUMNS.split(',').map(str::trim).collect();
            let mut st = tx.prepare_cached(&format!("INSERT OR IGNORE INTO hours({HOUR_COLUMNS}) VALUES({})", vec!["?"; columns.len()].join(",")))?;
            for h in &hours {
                let value = |c: &&str| match &h[*c] {
                    Value::Number(n) if n.is_i64() => n.as_i64().into(),
                    Value::Number(n) => n.as_f64().into(),
                    Value::String(s) => s.clone().into(),
                    _ => rusqlite::types::Value::Null,
                };
                st.execute(rusqlite::params_from_iter(columns.iter().map(value)))?;
            }
        }
        // The day is that of the block, in the time zone of this moment.
        let old = format!(
            "(SELECT date(t / {BLOCK} * {BLOCK} / 1000, 'unixepoch', 'localtime') AS day, t / {BLOCK} * {BLOCK} AS block, * FROM apps
              WHERE t < ?1 AND t / {BLOCK} * {BLOCK} NOT IN (SELECT t FROM app_blocks))"
        );
        tx.execute(
            &format!(
                "INSERT INTO day_apps({DAY_COLUMNS})
                 SELECT day, name, COUNT(*), SUM(cpu_s), SUM(gpu_s), SUM(mem_avg), MAX(mem_peak), MAX(t) + {APPS_STEP}
                 FROM {old} WHERE true GROUP BY day, name {ADD_TO_DAY}"
            ),
            [cutoff],
        )?;
        tx.execute(&format!("INSERT INTO app_blocks(t, day, slots) SELECT block, day, COUNT(DISTINCT t) FROM {old} GROUP BY block"), [cutoff])?;
        for sql in ["DELETE FROM system WHERE t < ?", "DELETE FROM apps WHERE t < ?", "DELETE FROM hour_peaks WHERE hour < ?"] {
            tx.execute(sql, [cutoff])?;
        }
        tx.commit()
    }

    /// History in [from, to) ms. `q` filters apps by name; `app` adds that app's series.
    /// Bytes received and sent today and this month, in local time, while the agent was measuring.
    /// Until 22 December 2026 a failed reading made the next minute count everything since the Mac
    /// started. No connection moves 500 MB each second for a whole minute there, so those are skipped.
    pub fn traffic(&self) -> rusqlite::Result<Value> {
        let since = |start: &str| -> rusqlite::Result<Value> {
            let start = format!("CAST(strftime('%s', 'now', 'localtime', '{start}', 'utc') AS INTEGER) * 1000");
            let sql = format!(
                "SELECT COALESCE(SUM(rx * s), 0), COALESCE(SUM(tx * s), 0) FROM (
                   SELECT rx, tx, {} AS s FROM system WHERE t >= {start} AND (t >= {FIXED} OR rx < 5e8)
                   UNION ALL SELECT rx, tx, minutes * 60 FROM hours WHERE t >= {start})",
                SYSTEM_STEP / 1000
            );
            self.db.query_row(&sql, [], |r| Ok(json!({"rx": r.get::<_, f64>(0)?, "tx": r.get::<_, f64>(1)?})))
        };
        Ok(json!({"today": since("start of day")?, "month": since("start of month")?, "first": self.first()?}))
    }

    pub fn query(&self, from: i64, to: i64, q: &str, app: Option<&str>) -> rusqlite::Result<Value> {
        const POINTS: i64 = 400;
        let span = (to - from).max(1);
        let bucket = |step: i64| (span as u64).div_ceil((POINTS * step) as u64) as i64 * step;
        let summarized: bool = self.db.query_row("SELECT EXISTS(SELECT 1 FROM hours WHERE t >= ? AND t < ?)", [from, to], |r| r.get(0))?;
        let b = bucket(SYSTEM_STEP).max(if summarized { HOUR } else { 0 });
        let system = rows(
            &self.db,
            "SELECT (t / ?1) * ?1 AS t, AVG(cpu) AS cpu, AVG(mem_used) AS memUsed, AVG(app) AS app, AVG(wired) AS wired,
              AVG(compressed) AS compressed, AVG(swap) AS swapUsed, MAX(swap_peak) AS swapPeak, MAX(mem_peak) AS memPeak,
              AVG(gpu) AS gpu, AVG(rx) AS rx, AVG(tx) AS tx, AVG(io) AS io
             FROM (SELECT *, swap AS swap_peak, mem_used AS mem_peak FROM system WHERE t >= ?2 AND t < ?3
                   UNION ALL
                   SELECT t, cpu, mem_used, app, wired, compressed, swap, gpu, rx, tx, io, swap_peak, mem_peak
                   FROM hours WHERE t >= ?2 AND t < ?3)
             GROUP BY 1 ORDER BY 1",
            params![b, from, to],
        )?;
        // An app missing from a recorded slot used (next to) nothing there. Days of the summary count whole.
        let days = format!("(SELECT {DAY_START} AS start, * FROM day_apps)");
        let slots: i64 = self.db.query_row(
            &format!(
                "SELECT (SELECT COUNT(DISTINCT t) FROM apps WHERE t >= ?1 AND t < ?2)
                  + (SELECT COALESCE(SUM(slots), 0) FROM (SELECT {DAY_START} AS start, slots FROM app_blocks) WHERE start >= ?1 AND start < ?2)"
            ),
            [from, to],
            |r| r.get(0),
        )?;
        let mut apps = rows(
            &self.db,
            &format!(
                "SELECT name, SUM(mem) AS memSum, MAX(peak) AS memoryPeak, SUM(cpu_s) AS cpuSeconds,
                  SUM(gpu_s) AS gpuSeconds, SUM(n) AS slots, MAX(last) AS lastSeen
                 FROM (SELECT name, mem_avg AS mem, mem_peak AS peak, cpu_s, gpu_s, 1 AS n, t + {APPS_STEP} AS last
                       FROM apps WHERE t >= ?1 AND t < ?2
                       UNION ALL
                       SELECT name, mem_sum, mem_peak, cpu_s, gpu_s, slots, last FROM {days} WHERE start >= ?1 AND start < ?2)
                 WHERE name LIKE ?3 ESCAPE '\\' GROUP BY name ORDER BY memSum DESC LIMIT 200"
            ),
            params![from, to, db::like(q)],
        )?;
        for a in &mut apps {
            let sum = f(a, "memSum");
            a.shift_remove("memSum");
            a.insert("memoryAvg".into(), json!(if slots > 0 { sum / slots as f64 } else { 0.0 }));
        }
        let series = match app {
            Some(name) => json!(rows(
                &self.db,
                &format!(
                    "SELECT (t / ?1) * ?1 AS t, SUM(mem) / SUM(n) AS memory, MAX(peak) AS memoryPeak,
                      SUM(cpu_s) * 100.0 / (SUM(n) * ?2) AS cpu, SUM(gpu_s) * 100.0 / (SUM(n) * ?2) AS gpu
                     FROM (SELECT t, mem_avg AS mem, mem_peak AS peak, cpu_s, gpu_s, 1 AS n FROM apps WHERE name = ?3 AND t >= ?4 AND t < ?5
                           UNION ALL
                           SELECT start, mem_sum, mem_peak, cpu_s, gpu_s, slots FROM {days} WHERE name = ?3 AND start >= ?4 AND start < ?5)
                     GROUP BY 1 ORDER BY 1"
                ),
                params![bucket(APPS_STEP), APPS_STEP / 1000, name, from, to],
            )?),
            None => Value::Null,
        };
        let last: Option<i64> = self.db.query_row("SELECT MAX(t) FROM system", [], |r| r.get(0))?;
        let bounds = json!({"first": self.first()?, "last": last});
        let size = |suffix: &str| std::fs::metadata(format!("{}{suffix}", self.path.display())).map_or(0, |m| m.len());
        Ok(json!({
            "from": from, "to": to, "bucketMs": b, "slotMs": APPS_STEP, "slots": slots, "system": system, "apps": apps,
            "app": app, "series": series, "bounds": bounds, "diskBytes": size("") + size("-wal"), "keepDays": self.keep_days,
            "dir": crate::util::tilde(self.path.parent().unwrap_or(Path::new("/"))),
        }))
    }

    pub fn export(&self, to: &Path) -> Res<()> {
        db::export(&self.db, to)
    }

    /// What this Mac already has wins; a day of the file's summary that shares some time
    /// with it is left out, because the day cannot be split.
    pub fn import(&mut self, from: &Path) -> Res<Value> {
        let within = |table: &str, step: i64| format!("EXISTS (SELECT 1 FROM {table} x WHERE x.t >= h.t AND x.t < h.t + {step})");
        let summary = |tx: &rusqlite::Transaction, has: &dyn Fn(&str) -> bool| {
            let mut added = Map::new();
            if has("hours") {
                let (ours, theirs) = (within("main.system", HOUR), within("imp.system", HOUR));
                let sql = format!("INSERT OR IGNORE INTO main.hours({HOUR_COLUMNS}) SELECT {HOUR_COLUMNS} FROM imp.hours h WHERE NOT {ours} AND NOT {theirs}");
                added.insert("hours".into(), json!(tx.execute(&sql, [])?));
            }
            if has("hour_peaks") {
                tx.execute("INSERT OR IGNORE INTO main.hour_peaks(hour, kind, peak, at, apps) SELECT hour, kind, peak, at, apps FROM imp.hour_peaks", [])?;
            }
            if has("day_apps") && has("app_blocks") {
                let ours = within("main.apps", BLOCK);
                tx.execute_batch(&format!(
                    "CREATE TEMP TABLE new_days AS SELECT day FROM imp.app_blocks
                     EXCEPT SELECT day FROM imp.app_blocks h WHERE h.t IN (SELECT t FROM main.app_blocks) OR {ours}"
                ))?;
                let days = "day IN (SELECT day FROM temp.new_days)";
                let sql = format!("INSERT INTO main.day_apps({DAY_COLUMNS}) SELECT {DAY_COLUMNS} FROM imp.day_apps WHERE {days} {ADD_TO_DAY}");
                added.insert("day_apps".into(), json!(tx.execute(&sql, [])?));
                tx.execute(&format!("INSERT INTO main.app_blocks(t, day, slots) SELECT t, day, slots FROM imp.app_blocks WHERE {days}"), [])?;
                tx.execute_batch("DROP TABLE temp.new_days")?;
            }
            Ok(added)
        };
        let not_in = |table: &str, step: i64| format!("t / {step} * {step} NOT IN (SELECT t FROM main.{table})");
        let tables = [
            ("system", "t, cpu, mem_used, app, wired, compressed, swap, gpu, rx, tx, io", &*not_in("hours", HOUR)),
            ("apps", "t, name, cpu_s, gpu_s, mem_avg, mem_peak", &*not_in("app_blocks", BLOCK)),
        ];
        db::import(&mut self.db, from, &tables, summary).map(Value::Object)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    fn app(name: &str, mem_mb: f64, cpu: f64) -> AppTotals {
        let m = mem_mb * 1048576.0;
        AppTotals { name: name.into(), cpu_seconds: cpu, gpu_seconds: 0.0, memory_avg: m, memory_peak: m * 2.0 }
    }

    #[test]
    fn saves_queries_and_prunes() {
        let d = TempDir::new();
        let mut s = Store::open(&d.path("h.db"), 90).unwrap();
        let mut row: SystemRow = [Some(10.0); 10];
        s.save_system(0, &row).unwrap();
        row[0] = Some(30.0);
        s.save_system(60_000, &row).unwrap();
        s.save_apps(0, &[app("Big", 100.0, 3.0), app("Tiny_1", 1.0, 0.1), app("Busy", 1.0, 5.0)]).unwrap();
        let r = s.query(0, 300_000, "", Some("Big")).unwrap();
        assert_eq!(r["system"].as_array().unwrap().len(), 2);
        let names: Vec<_> = r["apps"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["Big", "Busy"], "apps that used next to nothing are not stored");
        assert_eq!(r["series"][0]["cpu"], 1.0);
        assert_eq!(s.query(0, 300_000, "b%", None).unwrap()["apps"], json!([]), "the search is literal");
        s.prune(91 * 86_400_000).unwrap();
        assert_eq!(s.db.query_row("SELECT (SELECT COUNT(*) FROM system) + (SELECT COUNT(*) FROM apps)", [], |r| r.get::<_, i64>(0)), Ok(0));
    }

    /// Two days of data: the second one still has its minutes, the first only the summary.
    #[test]
    fn the_summary_outlives_the_detail_with_the_same_totals() {
        let d = TempDir::new();
        let mut s = Store::open(&d.path("h.db"), 1).unwrap();
        let day = 86_400_000;
        let start: i64 = s.db.query_row("SELECT CAST(strftime('%s', '2026-12-01', 'utc') AS INTEGER) * 1000", [], |r| r.get(0)).unwrap();
        for (i, cpu) in [(0, 10.0), (7, 90.0), (59, 20.0), (60, 5.0), (24 * 60 + 3, 40.0)] {
            let mut row: SystemRow = [Some(cpu); 10];
            row[6] = None; // no GPU reading
            s.save_system(start + i * SYSTEM_STEP, &row).unwrap();
        }
        s.save_apps(start, &[app("Calm", 300.0, 30.0)]).unwrap();
        s.save_apps(start + APPS_STEP, &[app("Calm", 100.0, 3.0), app("Busy", 200.0, 600.0)]).unwrap();
        s.save_apps(start + day, &[app("Calm", 100.0, 9.0)]).unwrap();

        let look = |s: &Store| (s.query(start, start + 2 * day, "", Some("Calm")).unwrap()["apps"].clone(), hours(s, start, start + 2 * day));
        let before = look(&s);
        s.prune(start + 2 * day).unwrap();
        let left: i64 = s.db.query_row("SELECT COUNT(*) FROM apps WHERE t < ?", [start + day], |r| r.get(0)).unwrap();
        assert_eq!(left, 0, "the first day's detail is gone");
        assert_eq!(look(&s), before);

        if start % HOUR != 0 {
            return; // the figures below are for time zones of whole hours
        }
        let first = &before.1[0];
        assert_eq!((&first["t"], &first["minutes"], &first["cpu"]["avg"]), (&json!(start), &json!(3), &json!(40.0)));
        assert_eq!((&first["cpu"]["peak"], &first["cpu"]["at"]), (&json!(90.0), &json!(start + 7 * SYSTEM_STEP)));
        assert_eq!(first["cpu"]["apps"], json!([["Busy", 200.0], ["Calm", 1.0]]), "who used it at the peak, not over the hour");
        assert_eq!((&first["gpu"]["peak"], &first["gpu"]["apps"]), (&Value::Null, &json!([])));
        assert_eq!(before.1.as_array().unwrap().len(), 3);

        // Asking for the summarized day alone, and for one app, also works.
        let r = s.query(start, start + day, "busy", Some("Busy")).unwrap();
        assert_eq!((&r["slots"], &r["apps"][0]["cpuSeconds"], &r["series"][0]["cpu"]), (&json!(2), &json!(600.0), &json!(200.0)));
        assert_eq!(r["system"].as_array().unwrap().len(), 2);
        assert_eq!(r["bounds"]["first"], json!(start));

        // It travels in the exported file.
        s.export(&d.path("out.db")).unwrap();
        let mut b = Store::open(&d.path("b.db"), 1).unwrap();
        b.import(&d.path("out.db")).unwrap();
        assert_eq!(look(&b), before);
    }

    #[test]
    fn a_short_peak_names_who_caused_it() {
        let d = TempDir::new();
        let mut s = Store::open(&d.path("h.db"), 90).unwrap();
        for (i, cpu, busy) in [(0, 10.0, "Before"), (1, 80.0, "Spike"), (2, 80.0, "Later"), (3, 20.0, "After")] {
            let row = [Some(cpu); 10];
            s.save_system(i * SYSTEM_STEP, &row).unwrap();
            s.save_peaks(i * SYSTEM_STEP, &row, 60.0, &[app("Calm", 100.0, 6.0), app(busy, 50.0, 240.0)]).unwrap();
        }
        s.save_apps(0, &[app("Calm", 100.0, 290.0)]).unwrap();
        let look = |s: &Store| s.peaks(0, HOUR).unwrap()["hours"][0]["cpu"].clone();
        let live = look(&s);
        assert_eq!((&live["at"], &live["seconds"]), (&json!(SYSTEM_STEP), &json!(60)));
        assert_eq!(live["apps"], json!([["Spike", 400.0], ["Calm", 10.0]]));
        s.prune(100 * 86_400_000).unwrap();
        assert_eq!(look(&s), live, "and it stays in the summary");
    }

    fn at(s: &Store, day: &str) -> i64 {
        s.db.query_row("SELECT CAST(strftime('%s', ?, 'utc') AS INTEGER) * 1000", [day], |r| r.get(0)).unwrap()
    }

    #[test]
    fn traffic_adds_minutes_and_summarized_hours() {
        let s = Store::open(Path::new(":memory:"), 90).unwrap();
        let start = |of: &str| -> i64 {
            s.db.query_row(&format!("SELECT CAST(strftime('%s', 'now', 'localtime', '{of}', 'utc') AS INTEGER) * 1000"), [], |r| r.get(0)).unwrap()
        };
        let (day, month) = (start("start of day"), start("start of month"));
        let mut row: SystemRow = [None; 10];
        (row[7], row[8]) = (Some(100.0), Some(10.0));
        s.save_system(day, &row).unwrap();
        s.save_system(day + SYSTEM_STEP, &row).unwrap();
        s.save_system(day + 2 * SYSTEM_STEP, &[None; 10]).unwrap();
        s.save_system(month - SYSTEM_STEP, &row).unwrap();
        assert_eq!(s.traffic().unwrap()["today"], json!({"rx": 12_000.0, "tx": 1_200.0}));
        let before = s.traffic().unwrap()["month"]["rx"].as_f64().unwrap();
        s.db.execute("INSERT INTO hours(t, minutes, rx, tx) VALUES(?1, 60, 100, 10), (?2, 60, 100, 10)", [month + HOUR, month - HOUR]).unwrap();
        assert_eq!(s.traffic().unwrap()["month"]["rx"].as_f64().unwrap() - before, 360_000.0);
    }

    /// Every slot of [from, to), with two apps, and the minutes of the system.
    fn fill(s: &mut Store, from: i64, to: i64) {
        s.db.execute_batch("BEGIN").unwrap();
        for t in (from..to).step_by(SYSTEM_STEP as usize) {
            s.save_system(t, &[Some((t / SYSTEM_STEP % 97) as f64); 10]).unwrap();
            if t % APPS_STEP == 0 {
                s.db.execute("INSERT OR REPLACE INTO apps VALUES(?1, 'A', 1, 0, 1e8, 2e8), (?1, 'B', 2, 0, 1e8, 2e8)", [t]).unwrap();
            }
        }
        s.db.execute_batch("COMMIT").unwrap();
    }

    /// Slots, and the CPU seconds of A and B: with `fill`, n, n and 2n.
    fn totals(s: &Store, from: i64, to: i64) -> [i64; 3] {
        let r = s.query(from, to, "", None).unwrap();
        let cpu = |n: &str| r["apps"].as_array().unwrap().iter().find(|a| a["name"] == n).map_or(0.0, |a| a["cpuSeconds"].as_f64().unwrap()) as i64;
        [r["slots"].as_i64().unwrap(), cpu("A"), cpu("B")]
    }
    fn full(slots: i64) -> [i64; 3] {
        [slots, slots, 2 * slots]
    }

    /// Without the start of the history, which the summary knows to the hour.
    fn hours(s: &Store, from: i64, to: i64) -> Value {
        s.peaks(from, to).unwrap()["hours"].clone()
    }

    #[test]
    fn totals_and_peaks_never_change_while_the_detail_goes() {
        // Days with a clock change in much of the world, on purpose.
        for day in ["2026-03-26", "2026-10-22"] {
            let d = TempDir::new();
            let mut s = Store::open(&d.path("h.db"), 3).unwrap();
            let a = at(&s, day);
            let end = a + 7 * DAY;
            fill(&mut s, a + 10 * HOUR, end);
            let (all, peaks) = (full((end - a - 10 * HOUR) / APPS_STEP), hours(&s, a, end));
            for h in (0..12 * 24).step_by(5) {
                let now = a + h * HOUR + 17 * SYSTEM_STEP;
                s.prune(now).unwrap();
                assert_eq!(totals(&s, a, end), all, "{day} +{h} h");
                if now <= end && now - 3 * DAY >= a + 10 * HOUR {
                    let since = (now - 3 * DAY).div_euclid(APPS_STEP) * APPS_STEP;
                    assert_eq!(totals(&s, since, end), full((end - since) / APPS_STEP), "the last 3 days, {day} +{h} h");
                }
            }
            assert_eq!(hours(&s, a, end), peaks);
        }
    }

    #[test]
    fn a_long_pause_does_not_hide_today() {
        let d = TempDir::new();
        let mut s = Store::open(&d.path("h.db"), 90).unwrap();
        let (a, b) = (at(&s, "2026-03-01"), at(&s, "2026-06-20") + 9 * HOUR);
        fill(&mut s, a, a + 2 * DAY);
        s.prune(b).unwrap();
        fill(&mut s, b, b + 5 * HOUR);
        s.prune(b + 5 * HOUR).unwrap();
        assert_eq!(totals(&s, b - 19 * HOUR, b + 5 * HOUR), full(60));
        assert_eq!(totals(&s, a, b + 5 * HOUR), full(2 * 288 + 60));
    }

    #[test]
    fn at_least_a_day_of_detail_is_kept() {
        let d = TempDir::new();
        let mut s = Store::open(&d.path("h.db"), 0).unwrap();
        let a = at(&s, "2026-06-01");
        fill(&mut s, a, a + DAY);
        s.prune(a + DAY).unwrap();
        fill(&mut s, a, a + DAY); // a late save
        s.prune(a + 9 * DAY).unwrap();
        assert_eq!(totals(&s, a, a + DAY), full(288));
    }

    /// Two halves of the same days, one in the file and one here, in every state of both.
    #[test]
    fn importing_loses_and_repeats_nothing() {
        for (file_gone, here_gone) in [(false, false), (false, true), (true, false), (true, true)] {
            let d = TempDir::new();
            let mut file = Store::open(&d.path("file.db"), 90).unwrap();
            let a = at(&file, "2026-06-01");
            let noon = a + 12 * HOUR;
            fill(&mut file, a, noon);
            if file_gone {
                file.prune(a + 100 * DAY).unwrap();
            }
            file.export(&d.path("out.db")).unwrap();
            let mut s = Store::open(&d.path("h.db"), 90).unwrap();
            fill(&mut s, noon, a + 2 * DAY);
            if here_gone {
                s.prune(a + 100 * DAY).unwrap();
            }
            for _ in 0..2 {
                s.import(&d.path("out.db")).unwrap();
                assert_eq!(totals(&s, a, a + 2 * DAY), full(2 * 288), "{file_gone} {here_gone}");
            }
            s.prune(a + 100 * DAY).unwrap();
            let again = s.import(&d.path("out.db")).unwrap();
            assert!(again.as_object().unwrap().values().all(|n| *n == 0), "{again}");
            assert_eq!(totals(&s, a, a + 2 * DAY), full(2 * 288), "{file_gone} {here_gone}");
            let clock_hours = (a + 2 * DAY - 1).div_euclid(HOUR) - a.div_euclid(HOUR) + 1;
            assert_eq!(hours(&s, a, a + 2 * DAY).as_array().unwrap().len() as i64, clock_hours);
        }
    }

    #[test]
    fn a_backup_of_this_mac_changes_nothing() {
        let d = TempDir::new();
        let mut s = Store::open(&d.path("h.db"), 3).unwrap();
        let a = at(&s, "2026-06-01");
        fill(&mut s, a, a + 6 * DAY);
        s.export(&d.path("before.db")).unwrap();
        s.prune(a + 6 * DAY + 7 * HOUR).unwrap();
        s.export(&d.path("after.db")).unwrap();
        for file in ["before.db", "after.db"] {
            s.import(&d.path(file)).unwrap();
            assert_eq!(totals(&s, a, a + 6 * DAY), full(6 * 288), "{file}");
        }
    }

    #[test]
    fn the_first_version_of_the_summary_is_replaced() {
        let d = TempDir::new();
        let mut s = Store::open(&d.path("h.db"), 90).unwrap();
        let a = at(&s, "2026-06-01");
        fill(&mut s, a, a + DAY);
        s.db.execute("INSERT INTO hours(t, minutes, cpu) VALUES(?, 60, 1)", [a]).unwrap();
        s.db.execute_batch("CREATE TABLE app_days(day TEXT); INSERT INTO app_days VALUES('2026-06-01')").unwrap();
        drop(s);
        let mut s = Store::open(&d.path("h.db"), 90).unwrap();
        let peaks = hours(&s, a, a + DAY);
        s.prune(a + 100 * DAY).unwrap();
        assert_eq!((totals(&s, a, a + DAY), hours(&s, a, a + DAY)), (full(288), peaks));
    }

    #[test]
    fn a_file_from_before_the_summary_can_be_imported() {
        let d = TempDir::new();
        let old = Connection::open(d.path("old.db")).unwrap();
        old.execute_batch(SCHEMA.split("CREATE TABLE IF NOT EXISTS hours").next().unwrap()).unwrap();
        old.execute_batch("INSERT INTO system(t, cpu) VALUES(0, 5)").unwrap();
        drop(old);
        let mut s = Store::open(&d.path("h.db"), 90).unwrap();
        assert_eq!(s.import(&d.path("old.db")).unwrap(), json!({"system": 1, "apps": 0}));
    }

    #[test]
    fn export_import_adds_each_row_once() {
        let d = TempDir::new();
        let mut a = Store::open(&d.path("a.db"), 90).unwrap();
        a.save_system(0, &[Some(1.0); 10]).unwrap();
        a.save_apps(0, &[app("X", 100.0, 1.0)]).unwrap();
        a.export(&d.path("out.db")).unwrap();
        let mut b = Store::open(&d.path("b.db"), 90).unwrap();
        let added = |system: i32, apps: i32| json!({"system": system, "apps": apps, "hours": 0, "day_apps": 0});
        assert_eq!(b.import(&d.path("out.db")).unwrap(), added(1, 1));
        assert_eq!(b.import(&d.path("out.db")).unwrap(), added(0, 0));
        std::fs::write(d.path("junk"), "not sqlite").unwrap();
        assert_eq!(b.import(&d.path("junk")).unwrap_err(), "not a history file from this app");
        assert_eq!(b.import(&d.path("out.db")).unwrap()["system"], 0, "usable after a bad file");
    }
}
