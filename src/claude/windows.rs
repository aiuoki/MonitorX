//! The real 5-hour and weekly windows with what happened inside, the plan-limit replay, and the
//! usage bars.
//!
//! A 5-hour window opens with the first message after the previous one ended. Its start is
//! rounded down to 10 minutes, so it resets on a 10-minute mark (checked against the `resetsAt`
//! of every rejection in the transcripts). Use elsewhere (claude.ai, another device) is invisible.
use regex::Regex;
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::borrow::Cow;
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::LazyLock;

const MIN: i64 = 60_000;
const HOUR: i64 = 60 * MIN;
const WINDOW: i64 = 5 * HOUR;
const WEEK: i64 = 7 * 24 * HOUR;
const STALE: i64 = 30 * MIN;

/// What the tool calls of one message did. Files are kept as hashes, connectors as indexes.
#[derive(Default)]
struct Activity {
    tool_calls: u32,
    agents: u32,
    sessions: u32,
    commits: u32,
    pushes: u32,
    prs: u32,
    outputs: u32,
    web: u32,
    files: Vec<u64>,
    connectors: Vec<u32>,
}

#[derive(Default)]
pub struct Msg {
    pub t: i64,
    pub cost: f64,
    /// input, output, cache write, cache read
    tokens: [i64; 4],
    sub: bool,
    session: u64,
    activity: Option<Box<Activity>>,
}

#[derive(Default)]
pub struct Messages {
    pub list: Vec<Msg>,
    connectors: Vec<String>,
}

fn hash(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

impl Messages {
    pub fn load(c: &Connection, since: i64) -> rusqlite::Result<Self> {
        let mut out = Self::default();
        let mut st = c.prepare(
            "SELECT ts, cost, input, output, cache_creation, cache_read, is_subagent, session_id, calls FROM messages WHERE ts >= ? ORDER BY ts",
        )?;
        let mut rows = st.query([crate::util::iso(since)])?;
        while let Some(r) = rows.next()? {
            let Some(t) = r.get_ref(0)?.as_str().ok().and_then(crate::util::parse_iso) else { continue };
            let calls = r.get_ref(8)?.as_str().unwrap_or("[]");
            let activity = if calls == "[]" { None } else { Some(Box::new(out.activity(calls))) };
            out.list.push(Msg {
                t,
                cost: r.get(1)?,
                tokens: [r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?],
                sub: r.get(6)?,
                session: hash(r.get_ref(7)?.as_str().unwrap_or("")),
                activity,
            });
        }
        Ok(out)
    }

    fn activity(&mut self, calls: &str) -> Activity {
        #[derive(Deserialize)]
        struct Call<'a> {
            #[serde(borrow, default)]
            name: Cow<'a, str>,
            #[serde(borrow, default)]
            text: Cow<'a, str>,
        }
        static GIT: LazyLock<[Regex; 3]> = LazyLock::new(|| {
            [
                r"(?-u:\b)git\s+(?:-C\s+\S+\s+)?commit(?-u:\b)",
                r"(?-u:\b)git\s+(?:-C\s+\S+\s+)?push(?-u:\b)",
                r"(?-u:\b)gh\s+pr\s+create(?-u:\b)",
            ]
            .map(|r| Regex::new(r).unwrap())
        });
        let mut a = Activity::default();
        for c in serde_json::from_str::<Vec<Call>>(calls).unwrap_or_default() {
            a.tool_calls += 1;
            match &*c.name {
                "Agent" | "Task" => a.agents += 1,
                "mcp__ccd_session__start_session" | "mcp__ccd_session__hand_off_to_session" => a.sessions += 1,
                "Write" | "Edit" | "MultiEdit" | "NotebookEdit" if !c.text.is_empty() => a.files.push(hash(&c.text)),
                "WebFetch" | "WebSearch" => a.web += 1,
                "SendUserFile"
                | "Artifact"
                | "mcp__claude-artifacts__publish_version"
                | "mcp__claude-artifacts__publish_files"
                | "mcp__claude-artifacts__edit_version" => a.outputs += 1,
                "Bash" => {
                    let [commit, push, pr] = &*GIT;
                    // The plain search first: it is far cheaper and rules out nearly every command.
                    let is = |word: &str, re: &Regex| u32::from(c.text.contains(word) && re.is_match(&c.text));
                    a.commits += is("commit", commit);
                    a.pushes += is("push", push);
                    a.prs += is("create", pr);
                }
                _ => {}
            }
            if let Some(server) = connector(&c.name) {
                let i = self.connectors.iter().position(|x| x == server).unwrap_or_else(|| {
                    self.connectors.push(server.to_string());
                    self.connectors.len() - 1
                });
                a.connectors.push(i as u32);
            }
        }
        a
    }

    fn activity_json(&self, ms: &[Msg]) -> Value {
        let mut t = Activity::default();
        let mut files: HashSet<u64> = HashSet::new();
        let mut counts: Vec<(u32, u32)> = Vec::new();
        for a in ms.iter().filter_map(|m| m.activity.as_deref()) {
            t.tool_calls += a.tool_calls;
            t.agents += a.agents;
            t.sessions += a.sessions;
            t.commits += a.commits;
            t.pushes += a.pushes;
            t.prs += a.prs;
            t.outputs += a.outputs;
            t.web += a.web;
            files.extend(&a.files);
            for c in &a.connectors {
                match counts.iter_mut().find(|(k, _)| k == c) {
                    Some(e) => e.1 += 1,
                    None => counts.push((*c, 1)),
                }
            }
        }
        let connectors: Map<String, Value> = counts.iter().map(|(k, n)| (self.connectors[*k as usize].clone(), json!(n))).collect();
        json!({
            "toolCalls": t.tool_calls, "agents": t.agents, "sessionsStarted": t.sessions, "commits": t.commits, "pushes": t.pushes, "prs": t.prs,
            "connectorCalls": counts.iter().map(|c| c.1).sum::<u32>(), "connectors": connectors, "files": files.len(), "outputs": t.outputs, "webCalls": t.web,
        })
    }
}

/// `server` of an `mcp__server__tool` name.
fn connector(name: &str) -> Option<&str> {
    let rest = name.strip_prefix("mcp__")?;
    let server = &rest[..rest.find("__")?];
    (!server.is_empty() && !server.starts_with('_')).then_some(server)
}

#[derive(Clone, Copy)]
struct Window {
    start: i64,
    end: i64,
    from: usize,
    to: usize,
}

fn split_windows(ms: &[Msg]) -> Vec<Window> {
    let mut out: Vec<Window> = Vec::new();
    for (i, m) in ms.iter().enumerate() {
        match out.last_mut() {
            Some(w) if m.t < w.end => w.to = i,
            _ => {
                let start = m.t.div_euclid(10 * MIN) * 10 * MIN;
                out.push(Window { start, end: start + WINDOW, from: i, to: i });
            }
        }
    }
    out
}

fn split_weeks(ms: &[Msg], anchor: i64) -> Vec<Window> {
    let mut out: Vec<Window> = Vec::new();
    for (i, m) in ms.iter().enumerate() {
        let end = anchor + ((m.t - anchor).div_euclid(WEEK) + 1) * WEEK;
        match out.last_mut() {
            Some(w) if w.end == end => w.to = i,
            _ => out.push(Window { start: end - WEEK, end, from: i, to: i }),
        }
    }
    out
}

fn cap_of(plan: &Value) -> Option<f64> {
    plan.get("weeklyUsd").or_else(|| plan.get("fiveHourUsd")).and_then(Value::as_f64)
}

/// Cap per plan in API-equivalent USD (`None` = no limit, 0 = no access). A live reading beats
/// the configured estimate, and the other plans scale with it.
fn plan_caps(plans: &Map<String, Value>, current: &str, measured: Option<f64>) -> Vec<(String, Option<f64>)> {
    let base = plans.get(current).and_then(cap_of).filter(|b| *b != 0.0);
    let scale = measured.zip(base).map_or(1.0, |(m, b)| m / b);
    plans.iter().map(|(k, p)| (k.clone(), cap_of(p).map(|c| c * scale))).collect()
}

/// One part of a status-line reading: the share used and when its window resets (ms).
fn part(reading: Option<&Value>, key: &str) -> Option<(f64, i64)> {
    let p = reading?.get(key)?;
    Some((p["used_percentage"].as_f64()?, (p["resets_at"].as_f64()? * 1000.0) as i64))
}

fn read_at(reading: Option<&Value>) -> Option<i64> {
    crate::util::parse_iso(reading?["ts"].as_str()?)
}

/// Cap implied by a live reading, or `None` when it is too small to trust.
fn cap_from_reading(reading: Option<&Value>, w: &Window, ms: &[Msg], pct: f64) -> Option<f64> {
    let at = read_at(reading)?;
    let used: f64 = ms[w.from..=w.to].iter().take_while(|m| m.t <= at).map(|m| m.cost).sum();
    (pct >= 5.0 && used > 0.0).then(|| used / (pct / 100.0))
}

/// The current and recent windows of one kind, newest first, with their caps.
pub struct Windows {
    list: Vec<Value>,
    active: bool,
    caps: Vec<(String, Option<f64>)>,
    json: Value,
}

struct Kind<'a> {
    name: &'a str,
    reading_key: &'a str,
    plans: &'a Map<String, Value>,
    bucket_min: i64,
    recent: usize,
}

fn build(msgs: &Messages, ms: &[Msg], windows: &[Window], k: &Kind, current: &str, now: i64, reading: Option<&Value>) -> Windows {
    let live = part(reading, k.reading_key);
    // The reading's own window calibrates the caps.
    let near = |w: &&Window| live.is_some_and(|(_, reset)| (reset - w.end).abs() <= 15 * MIN);
    let measured = windows.iter().rev().find(near).and_then(|w| cap_from_reading(reading, w, ms, live?.0));
    let caps = plan_caps(k.plans, current, measured);
    let last = windows.last();
    let active = last.is_some_and(|w| now >= w.start && now < w.end);
    let list: Vec<Value> = windows.iter().rev().take(k.recent).map(|w| summarize(msgs, w, ms, &caps, k, now)).collect();
    let part_json = |pct: f64, reset: i64| json!({"percent": pct, "resetsAt": reset});
    let mut json = json!({
        "kind": k.name, "now": now, "current": if active { list.first() } else { None }, "recent": list,
        "caps": caps.iter().map(|(k, v)| (k.clone(), json!(v))).collect::<Map<_, _>>(),
        "currentPlan": current, "capSource": if measured.is_some() { "live" } else { "config" },
        "reading": measured.and(live).map(|(pct, reset)| json!({"at": read_at(reading), "percent": pct, "resetsAt": reset})),
    });
    if k.name == "five_hour" {
        json["weekly"] = json!(part(reading, "seven_day").filter(|(_, r)| *r > now).map(|(p, r)| part_json(p, r)));
        json["liveNow"] = json!(live.filter(|_| active && last.as_ref().is_some_and(near)).map(|(p, _)| json!({"percent": p, "at": read_at(reading)})));
    }
    Windows { list, active, caps, json }
}

fn summarize(msgs: &Messages, w: &Window, all: &[Msg], caps: &[(String, Option<f64>)], k: &Kind, now: i64) -> Value {
    let ms = &all[w.from..=w.to];
    let cost: f64 = ms.iter().map(|m| m.cost).sum();
    let tok = |i: usize| ms.iter().map(|m| m.tokens[i]).sum::<i64>();
    let plans: Vec<Value> = caps
        .iter()
        .map(|(key, cap)| {
            let p = &k.plans[key];
            let hit = cap.and_then(|cap| {
                let mut acc = 0.0;
                ms.iter().find(|m| { acc += m.cost; acc >= cap }).map(|m| m.t)
            });
            json!({
                "key": key, "label": p["label"], "note": p["note"], "cap": cap, "share": cap.filter(|c| *c != 0.0).map(|c| cost / c), "hitAt": hit,
                "waitMs": hit.map_or(0, |h| (w.end.min(now) - h).max(0)),
            })
        })
        .collect();
    // Cumulative use per bucket of the window, for the chart.
    let mut series: Vec<(i64, f64)> = Vec::new();
    let mut run = 0.0;
    for m in ms {
        run += m.cost;
        let minute = (m.t - w.start) / MIN / k.bucket_min * k.bucket_min;
        match series.last_mut() {
            Some(s) if s.0 == minute => s.1 = run,
            _ => series.push((minute, run)),
        }
    }
    json!({
        "start": w.start, "end": w.end, "active": now < w.end, "firstAt": ms[0].t, "lastAt": ms[ms.len() - 1].t, "cost": cost,
        "tokens": {"input": tok(0), "output": tok(1), "cacheWrite": tok(2), "cacheRead": tok(3), "total": (0..4).map(tok).sum::<i64>()},
        "messages": ms.len(), "subagentMessages": ms.iter().filter(|m| m.sub).count(),
        "sessions": ms.iter().map(|m| m.session).collect::<HashSet<_>>().len(),
        "activity": msgs.activity_json(ms), "plans": plans, "series": series,
    })
}

/// `{windows, weeklyWindows, usage}` of the summary.
pub fn limit_windows(c: &Connection, pricing: &Value, current: &str, now: i64, reading: Option<&Value>) -> rusqlite::Result<[Value; 3]> {
    const RECENT: usize = 12;
    const WEEKS: usize = 6;
    let limits = &pricing["limits"];
    let week_conf = &limits["weekly"];
    // Enough history for the recent list; a gap longer than a window restarts the chain anyway.
    let five_since = now - (RECENT as i64 + 2) * WINDOW * 3 / 2;
    let week_since = now - (WEEKS as i64 + 1) * WEEK;
    let msgs = match (limits["plans"].is_object(), week_conf["plans"].is_object()) {
        (_, true) => Messages::load(c, week_since)?,
        (true, false) => Messages::load(c, five_since)?,
        _ => Messages::default(),
    };
    let five = limits["plans"].as_object().map(|plans| {
        let ms = &msgs.list[msgs.list.partition_point(|m| m.t < five_since)..];
        let kind = Kind { name: "five_hour", reading_key: "five_hour", plans, bucket_min: 1, recent: RECENT };
        build(&msgs, ms, &split_windows(ms), &kind, current, now, reading)
    });
    let weekly = week_conf["plans"].as_object().map(|plans| {
        let anchor = part(reading, "seven_day").map(|p| p.1).or_else(|| crate::util::parse_iso(week_conf["anchor"].as_str()?)).unwrap_or(0);
        let kind = Kind { name: "weekly", reading_key: "seven_day", plans, bucket_min: 60, recent: WEEKS };
        build(&msgs, &msgs.list, &split_weeks(&msgs.list, anchor), &kind, current, now, reading)
    });
    let bars = usage_bars(c, reading, five.as_ref(), weekly.as_ref(), current, now)?;
    Ok([five.map_or(Value::Null, |w| w.json), weekly.map_or(Value::Null, |w| w.json), bars])
}

/// The share of both limits used now: a live reading while its window is open, else an estimate.
fn usage_bars(c: &Connection, reading: Option<&Value>, five: Option<&Windows>, weekly: Option<&Windows>, current: &str, now: i64) -> rusqlite::Result<Value> {
    let mut rows = Vec::new();
    for (key, w, span) in [("five_hour", five, WINDOW), ("seven_day", weekly, WEEK)] {
        let live = part(reading, key).filter(|(_, reset)| *reset > now);
        let (mut row, start, pct) = if let Some((pct, reset)) = live {
            (json!({"key": key, "source": "live", "percent": pct, "resetsAt": reset}), Some(reset - span), pct)
        } else {
            let Some(w) = w else { continue };
            if w.active {
                let Some(cap) = w.caps.iter().find(|(k, _)| k == current).and_then(|c| c.1).filter(|c| *c != 0.0) else { continue };
                let cur = &w.list[0];
                let pct = (cur["cost"].as_f64().unwrap_or(0.0) / cap * 100.0).min(100.0);
                (json!({"key": key, "source": "estimate", "percent": pct, "resetsAt": cur["end"]}), cur["start"].as_i64(), pct)
            } else {
                (json!({"key": key, "source": "estimate", "percent": 0, "resetsAt": null, "startsOnNextMessage": true}), None, 0.0)
            }
        };
        row["tokens"] = match start {
            None => Value::Null,
            Some(start) => {
                let t: [i64; 4] = c.query_row(
                    "SELECT COALESCE(SUM(input),0), COALESCE(SUM(output),0), COALESCE(SUM(cache_creation),0), COALESCE(SUM(cache_read),0)
                     FROM messages WHERE ts >= ? AND ts <= ?",
                    [crate::util::iso(start), crate::util::iso(now)],
                    |r| Ok([r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?]),
                )?;
                let used: i64 = t.iter().sum();
                let p = pct / 100.0;
                // Only a real share says anything about what is left: the limit weighs cost, not tokens.
                let left = (live.is_some() && p > 0.0 && p < 1.0).then(|| used as f64 / p * (1.0 - p));
                json!({"input": t[0], "output": t[1], "cacheWrite": t[2], "cacheRead": t[3], "used": used, "left": left})
            }
        };
        rows.push(row);
    }
    let at = read_at(reading);
    Ok(json!({
        "plan": (five.is_some() || weekly.is_some()).then_some(current),
        "readAt": at, "stale": at.is_none_or(|t| now - t > STALE), "rows": rows,
    }))
}

struct Stop {
    at: i64,
    until: i64,
}

/// Replays messages (time, cost) against a 5-hour cap: which would have run, and each stop.
fn simulate(ms: &[(i64, f64)], cap: Option<f64>) -> (Vec<bool>, Vec<Stop>) {
    let (mut end, mut used, mut stopped) = (i64::MIN, 0.0, false);
    let mut stops = Vec::new();
    let allowed = ms
        .iter()
        .map(|&(t, cost)| {
            if t >= end {
                (end, used, stopped) = (t + WINDOW, 0.0, false);
            }
            if cap.is_none_or(|c| used < c) {
                used += cost;
                return true;
            }
            if !stopped {
                stops.push(Stop { at: t, until: end });
                stopped = true;
            }
            false
        })
        .collect();
    (allowed, stops)
}

/// This month's work under each plan's 5-hour limit, as hourly cumulative series.
pub fn five_hour_comparison(ms: &[(i64, f64)], limits: &Value, start: i64, end: i64, now: i64) -> Value {
    let hours = ((now.min(end) - start) as f64 / HOUR as f64).ceil().max(1.0) as usize;
    let bucket = |t: i64| (t >= start && t < end).then(|| ((t - start) / HOUR) as usize).filter(|b| *b < hours);
    let cumulative = |keep: &dyn Fn(usize) -> bool| {
        let mut h = vec![0.0; hours];
        for (i, (t, cost)) in ms.iter().enumerate() {
            if let Some(b) = bucket(*t).filter(|_| keep(i)) {
                h[b] += cost;
            }
        }
        let mut acc = 0.0;
        for x in &mut h {
            acc += *x;
            *x = acc;
        }
        h
    };
    let actual = cumulative(&|_| true);
    let total = actual[hours - 1];
    let empty = Map::new();
    let plans: Vec<Value> = limits["plans"]
        .as_object()
        .unwrap_or(&empty)
        .iter()
        .map(|(key, p)| {
            let (allowed, stops) = simulate(ms, p["fiveHourUsd"].as_f64());
            let done = cumulative(&|i| allowed[i]);
            let done_total = done[hours - 1];
            let stops: Vec<_> = stops.iter().filter(|s| s.at >= start && s.at < end).collect();
            let blocked: i64 = stops.iter().map(|s| s.until.min(now) - s.at).sum();
            json!({
                "key": key, "label": p["label"], "fiveHourUsd": p["fiveHourUsd"], "note": p["note"], "cumulative": done, "done": done_total,
                "notDone": total - done_total, "share": if total == 0.0 { 1.0 } else { done_total / total },
                "stops": stops.iter().map(|s| json!({"at": s.at, "until": s.until, "windowStart": s.until - WINDOW})).collect::<Vec<_>>(),
                "hoursBlocked": blocked as f64 / HOUR as f64, "firstStop": stops.first().map(|s| s.at),
            })
        })
        .collect();
    json!({"monthStart": start, "hours": hours, "actual": actual, "total": total, "plans": plans, "calibration": limits["calibration"]})
}

/// Last reading saved by the Claude Code status line, or `None`.
pub fn last_reading(path: &std::path::Path) -> Option<Value> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let size = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(size.saturating_sub(4096))).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let is_reading = |r: &Value| r["ts"].is_string() && (!r["five_hour"].is_null() || !r["seven_day"].is_null());
    String::from_utf8_lossy(&buf).lines().rev().find_map(|l| serde_json::from_str(l).ok().filter(is_reading))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(t: i64, cost: f64) -> Msg {
        Msg { t, cost, ..Default::default() }
    }

    fn plans() -> Map<String, Value> {
        json!({"free": {"label": "F", "fiveHourUsd": 0}, "pro": {"label": "P", "fiveHourUsd": 10}, "max": {"label": "M", "fiveHourUsd": 50}, "ultra": {"label": "U", "fiveHourUsd": null}})
            .as_object()
            .cloned()
            .unwrap()
    }

    fn run(list: Vec<Msg>, now: i64, reading: Option<&Value>) -> Value {
        let m = Messages { list, connectors: vec![] };
        let p = plans();
        let k = Kind { name: "five_hour", reading_key: "five_hour", plans: &p, bucket_min: 1, recent: 12 };
        build(&m, &m.list, &split_windows(&m.list), &k, "max", now, reading).json
    }

    #[test]
    fn windows_open_on_ten_minute_marks() {
        let w = split_windows(&[msg(13 * MIN, 1.0), msg(5 * HOUR, 1.0), msg(5 * HOUR + 10 * MIN, 1.0)]);
        assert_eq!(w.len(), 2);
        assert_eq!((w[0].start, w[0].end, w[0].to), (10 * MIN, 5 * HOUR + 10 * MIN, 1));
        assert_eq!(w[1].start, 5 * HOUR + 10 * MIN, "the reset moment belongs to the next window");
    }

    #[test]
    fn reports_when_each_plan_was_reached() {
        let r = run(vec![msg(0, 6.0), msg(HOUR, 6.0)], 2 * HOUR, None);
        let p = |i: usize| &r["current"]["plans"][i];
        assert_eq!((p(0)["hitAt"].as_i64(), p(0)["share"].is_null()), (Some(0), true));
        assert_eq!((p(1)["hitAt"].as_i64(), p(1)["waitMs"].as_i64()), (Some(HOUR), Some(HOUR)));
        assert!(p(2)["hitAt"].is_null() && p(3)["cap"].is_null());
        assert_eq!(r["current"]["series"], json!([[0, 6.0], [60, 12.0]]));
        assert_eq!(r["capSource"], "config");
        assert!(run(vec![msg(0, 1.0)], 6 * HOUR, None)["current"].is_null());
    }

    #[test]
    fn a_live_reading_calibrates_every_cap() {
        let reading = json!({"ts": "1970-01-01T01:00:00.000Z", "five_hour": {"used_percentage": 10, "resets_at": 5 * 3600}});
        let r = run(vec![msg(0, 10.0), msg(2 * HOUR, 10.0)], 3 * HOUR, Some(&reading));
        assert_eq!(r["caps"], json!({"free": 0.0, "pro": 20.0, "max": 100.0, "ultra": null}));
        assert_eq!((r["capSource"].as_str(), r["liveNow"]["percent"].as_f64()), (Some("live"), Some(10.0)));
    }

    #[test]
    fn weeks_align_to_the_reset() {
        let w = split_weeks(&[msg(-1, 1.0), msg(0, 1.0), msg(WEEK - 1, 1.0)], 0);
        assert_eq!(w.iter().map(|w| w.end).collect::<Vec<_>>(), [0, WEEK]);
    }

    #[test]
    fn replays_a_month_against_the_caps() {
        let ms = [(0, 8.0), (HOUR, 8.0), (2 * HOUR, 8.0), (6 * HOUR, 8.0)];
        let r = five_hour_comparison(&ms, &json!({"plans": plans()}), 0, 100 * HOUR, 7 * HOUR);
        let pro = &r["plans"][1];
        assert_eq!((pro["done"].as_f64(), pro["hoursBlocked"].as_f64()), (Some(24.0), Some(3.0)));
        assert_eq!((pro["stops"][0]["at"].as_i64(), r["total"].as_f64()), (Some(2 * HOUR), Some(32.0)));
        assert_eq!((r["plans"][0]["done"].as_f64(), r["plans"][3]["share"].as_f64()), (Some(0.0), Some(1.0)));
    }

    #[test]
    fn names_connectors_and_counts_git() {
        assert_eq!(connector("mcp__ccd_session__start"), Some("ccd_session"));
        assert_eq!(connector("Bash"), None);
        let mut m = Messages::default();
        let a = m.activity(r#"[{"id":"1","name":"Bash","text":"git -C /x commit -m a && git push"},{"id":"2","name":"mcp__a__b","text":""},{"id":"3","name":"Edit","text":"/f"}]"#);
        assert_eq!((a.tool_calls, a.commits, a.pushes, a.prs, a.files.len()), (3, 1, 1, 0, 1));
        assert_eq!(m.connectors, ["a"]);
    }
}
