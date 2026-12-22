//! The JSON the Claude page reads: summary, history search, conversation detail.
use super::config::Config;
use super::ingest::parse_calls;
use super::windows::{five_hour_comparison, last_reading, limit_windows};
use crate::db::{f, like, rows, to_map};
use crate::util::{add_days, iso, js_slice, local_day, local_midnight, now_ms, parse_iso, split_day, tilde};
use rusqlite::{Connection, OptionalExtension, named_params, params};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;

const SUMS: &str = "COUNT(*) AS messages, COALESCE(SUM(cost), 0) AS cost, COALESCE(SUM(input), 0) AS input,
  COALESCE(SUM(output), 0) AS output, COALESCE(SUM(cache_creation), 0) AS cache_write, COALESCE(SUM(cache_read), 0) AS cache_read";
const SUB_COST: &str = "COALESCE(SUM(CASE WHEN is_subagent = 1 THEN cost END), 0) AS subagent_cost";

type Row = Map<String, Value>;
type Sql<T> = rusqlite::Result<T>;

fn tokens(r: &Row) -> i64 {
    ["input", "output", "cache_write", "cache_read"].iter().map(|k| r[*k].as_i64().unwrap_or(0)).sum()
}

fn text<'a>(r: &'a Row, k: &str) -> Option<&'a str> {
    r.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn title_counts(c: &Connection) -> Sql<HashMap<String, i64>> {
    let mut st = c.prepare_cached("SELECT title, COUNT(*) FROM sessions WHERE title IS NOT NULL GROUP BY title")?;
    let out = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect();
    out
}

/// Display name: app title, else its own title if unique, else title and first prompt (forks
/// and resumed copies inherit the original's title).
fn conversation_name(r: &Row, id: Option<&str>, counts: &HashMap<String, i64>) -> String {
    if let Some(t) = text(r, "app_title") {
        return t.into();
    }
    let prompt = text(r, "first_prompt").map(|p| format!("“{p}”"));
    match (text(r, "title"), prompt) {
        (Some(t), _) if counts.get(t) == Some(&1) => t.into(),
        (Some(t), Some(p)) => format!("{t} · {p}"),
        (Some(t), None) => t.into(),
        (None, Some(p)) => p,
        (None, None) => format!("Conversation {}", js_slice(id.unwrap_or("null"), 8)),
    }
}

pub fn summary(c: &Connection, cfg: &Config, from: Option<&str>, to: Option<&str>, last_ingest: Option<i64>, readings: &Path) -> Sql<Value> {
    let now = now_ms();
    let today = local_day(now);
    let first: Option<String> = c.query_row("SELECT MIN(day) FROM messages", [], |r| r.get(0))?;
    let first = first.unwrap_or_else(|| today.clone());
    let from = from.unwrap_or(&first);
    let to = to.unwrap_or(&today);
    let range = [from, to];

    let mut totals = rows(
        c,
        &format!(
            "SELECT {SUMS}, COUNT(DISTINCT session_id) AS sessions, {SUB_COST}, COALESCE(SUM(priced = 0), 0) AS unpriced
             FROM messages WHERE day BETWEEN ? AND ?"
        ),
        range,
    )?
    .swap_remove(0);
    totals.insert("tokens".into(), json!(tokens(&totals)));

    // Daily series for the range, with empty days.
    let mut daily: Vec<(String, f64, i64, Row)> = Vec::new();
    let mut d = from.to_string();
    while d.as_str() <= to && daily.len() < 4000 {
        let next = add_days(&d, 1);
        daily.push((d, 0.0, 0, Row::new()));
        d = next;
    }
    for r in rows(c, &format!("SELECT day, model, {SUMS} FROM messages WHERE day BETWEEN ? AND ? GROUP BY day, model"), range)? {
        let Ok(i) = daily.binary_search_by(|e| e.0.as_str().cmp(r["day"].as_str().unwrap_or(""))) else { continue };
        let e = &mut daily[i];
        e.1 += f(&r, "cost");
        e.2 += tokens(&r);
        let model = r["model"].as_str().unwrap_or("null").to_string();
        let sum = f(&e.3, &model) + f(&r, "cost");
        e.3.insert(model, json!(sum));
    }
    let daily: Vec<Value> = daily.into_iter().map(|(day, cost, tokens, by)| json!({"day": day, "cost": cost, "tokens": tokens, "byModel": by})).collect();

    let group = |col: &str| -> Sql<Vec<Row>> {
        let sql = format!("SELECT {col} AS key, {SUMS} FROM messages WHERE day BETWEEN ? AND ? GROUP BY {col} ORDER BY cost DESC");
        let mut all = rows(c, &sql, range)?;
        for r in &mut all {
            r.insert("tokens".into(), json!(tokens(r)));
        }
        Ok(all)
    };

    let pricing = &cfg.pricing.data;
    let current = current_plan(pricing);
    let reading = last_reading(readings);
    let [windows, weekly, usage] = limit_windows(c, pricing, &current, now, reading.as_ref())?;
    let models: Row = pricing["models"].as_object().map(|m| m.iter().map(|(k, v)| (k.clone(), v["label"].clone())).collect()).unwrap_or_default();
    Ok(json!({
        "generatedAt": iso(now),
        "range": {"from": from, "to": to, "firstDataDay": first, "today": today},
        "totals": totals,
        "daily": daily,
        "byProject": group("project")?,
        "byCategory": group("category")?,
        "byModel": group("model")?,
        "conversations": conversations(c, range)?,
        "plans": plan_comparison(c, pricing, &current, &today, now)?,
        "windows": windows,
        "weeklyWindows": weekly,
        "usage": usage,
        "meta": {
            "pricingCheckedOn": pricing["checkedOn"], "pricingSources": pricing["sources"], "pricingNotes": pricing["notes"],
            "models": models, "categories": cfg.categories.data["categories"], "lastIngestAt": last_ingest.map(iso),
        },
    }))
}

/// The 60 costliest conversations; subagent work counts in its parent.
fn conversations(c: &Connection, range: [&str; 2]) -> Sql<Vec<Value>> {
    let counts = title_counts(c)?;
    let list = rows(
        c,
        &format!(
            "SELECT m.session_id, s.title, s.app_title, s.first_prompt, {SUMS}, {SUB_COST}, MIN(ts) AS first_ts, MAX(ts) AS last_ts
             FROM messages m LEFT JOIN sessions s ON s.session_id = m.session_id
             WHERE m.day BETWEEN ? AND ? GROUP BY m.session_id ORDER BY cost DESC LIMIT 60"
        ),
        range,
    )?;
    let mix_sql = "SELECT category, project, SUM(cost) AS cost FROM messages WHERE session_id = ? AND day BETWEEN ? AND ? GROUP BY category, project";
    list.iter()
        .map(|r| {
            let id = r["session_id"].as_str();
            let mix = rows(c, mix_sql, params![id, range[0], range[1]])?;
            let top = |k: &str| {
                let mut v: Vec<(&Value, f64)> = Vec::new();
                for x in &mix {
                    match v.iter_mut().find(|(key, _)| **key == x[k]) {
                        Some(e) => e.1 += f(x, "cost"),
                        None => v.push((&x[k], f(x, "cost"))),
                    }
                }
                v.sort_by(|a, b| b.1.total_cmp(&a.1));
                v
            };
            Ok(json!({
                "id": id, "name": conversation_name(r, id, &counts), "project": top("project").first().map(|p| p.0),
                "categories": top("category").iter().take(3).map(|(k, cost)| json!({"key": k, "cost": cost})).collect::<Vec<_>>(),
                "cost": r["cost"], "subagentCost": r["subagent_cost"], "tokens": tokens(r), "messages": r["messages"],
                "firstTs": r["first_ts"], "lastTs": r["last_ts"],
            }))
        })
        .collect()
}

pub fn current_plan(pricing: &Value) -> String {
    let plans = pricing["plans"].as_object();
    plans.and_then(|p| p.iter().find(|(_, v)| v["current"] == true)).map_or("max", |(k, _)| k).to_string()
}

/// Cost and tokens of each of the last `n` days, oldest first; days without use included.
pub fn last_days(c: &Connection, now: i64, n: i64) -> rusqlite::Result<Value> {
    let today = local_day(now);
    let mut st = c.prepare_cached("SELECT COALESCE(SUM(cost),0), COALESCE(SUM(input+output+cache_creation+cache_read),0) FROM messages WHERE day = ?")?;
    let days = (0..n).rev().map(|back| {
        let day = add_days(&today, -back);
        let (cost, tokens): (f64, i64) = st.query_row([&day], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(json!({"day": day, "cost": cost, "tokens": tokens}))
    });
    days.collect::<rusqlite::Result<Vec<_>>>().map(Value::from)
}

pub fn month_so_far(c: &Connection, now: i64) -> rusqlite::Result<Value> {
    let first = format!("{}-01", &local_day(now)[..7]);
    c.query_row(
        "SELECT COALESCE(SUM(cost),0), COALESCE(SUM(input+output+cache_creation+cache_read),0) FROM messages WHERE day >= ?",
        [first],
        |r| Ok(json!({"cost": r.get::<_, f64>(0)?, "tokens": r.get::<_, i64>(1)?})),
    )
}

fn days_in_month(month: &str) -> i64 {
    let (y, m, _) = split_day(month);
    let next = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    crate::util::days_from_civil(next.0, next.1, 1) - crate::util::days_from_civil(y, m, 1)
}

/// Month-by-month API-equivalent cost against each plan, plus this month's burn-up.
fn plan_comparison(c: &Connection, pricing: &Value, current: &str, today: &str, now: i64) -> Sql<Value> {
    let empty = Map::new();
    let plans = pricing["plans"].as_object().unwrap_or(&empty);
    let by_day: Vec<(String, f64)> = {
        let mut st = c.prepare_cached("SELECT day, SUM(cost) FROM messages GROUP BY day ORDER BY day")?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?
    };
    let this_month = &today[..7];
    let num = |s: &str| s.parse::<i64>().unwrap_or(1);
    let mut costs: Vec<(&str, f64)> = Vec::new();
    for (day, cost) in &by_day {
        match costs.last_mut() {
            Some(m) if m.0 == &day[..7] => m.1 += cost,
            _ => costs.push((&day[..7], *cost)),
        }
    }
    let months: Vec<Value> = costs
        .iter()
        .map(|(month, cost)| {
            let dim = days_in_month(month);
            // Tracked days: from the first transcript to today or the end of the month.
            let start = by_day.first().filter(|d| d.0.starts_with(month)).map_or(1, |d| num(&d.0[8..]));
            let end = if *month == this_month { num(&today[8..]) } else { dim };
            let tracked = (end - start + 1).max(1);
            let payoff: Row = plans.iter().map(|(k, p)| (k.clone(), json!(cost / f(p.as_object().unwrap_or(&empty), "monthlyUsd")))).collect();
            json!({
                "month": month, "cost": cost, "trackedDays": tracked, "daysInMonth": dim, "partial": tracked < dim,
                "projected": cost / tracked as f64 * dim as f64, "payoff": payoff,
            })
        })
        .collect();

    let month = costs.iter().find(|m| m.0 == this_month).or(costs.last()).map(|m| m.0);
    let (mut burnup, mut runs_out, mut limits) = (Vec::new(), Row::new(), Value::Null);
    if let Some(month) = month {
        let last = if month == this_month { today.to_string() } else { format!("{month}-{:02}", days_in_month(month)) };
        let mut acc = 0.0;
        let mut d = format!("{month}-01");
        let mut line = Vec::new();
        while d <= last {
            let cost = by_day.binary_search_by(|x| x.0.cmp(&d)).map_or(0.0, |i| by_day[i].1);
            acc += cost;
            burnup.push(json!({"day": d, "cost": cost, "cumulative": acc}));
            let next = add_days(&d, 1);
            line.push((d, acc));
            d = next;
        }
        // The day each plan's price, spent as API credits, would have run out.
        for (k, p) in plans {
            let hit = line.iter().find(|(_, sum)| *sum >= p["monthlyUsd"].as_f64().unwrap_or(f64::INFINITY));
            runs_out.insert(k.clone(), json!(hit.map(|h| &h.0)));
        }
        if pricing["limits"].is_object() {
            let (y, m, _) = split_day(month);
            let mut st = c.prepare("SELECT ts, cost FROM messages ORDER BY ts")?;
            let all: Vec<(i64, f64)> = st
                .query_map([], |r| Ok((r.get_ref(0)?.as_str().ok().and_then(parse_iso).unwrap_or(0), r.get(1)?)))?
                .collect::<Result<_, _>>()?;
            limits = five_hour_comparison(&all, &pricing["limits"], local_midnight(y, m, 1), local_midnight(y, m + 1, 1), now);
        }
    }
    Ok(json!({"plans": plans, "current": current, "months": months, "month": month, "burnup": burnup, "runsOut": runs_out, "limits": limits}))
}

/// Conversations active in the range whose titles, first prompt, project, model or tool-call
/// text contain `q`, newest first.
pub fn search(c: &Connection, db_path: &Path, from: Option<&str>, to: Option<&str>, q: &str, limit: i64, offset: i64) -> Sql<Value> {
    let q = js_slice(q.trim(), 200);
    let (lo, hi) = (from.unwrap_or("0000-01-01"), to.unwrap_or("9999-12-31"));
    let hit = |cols: &[&str]| cols.iter().map(|c| format!("{c} LIKE :p ESCAPE '\\'")).collect::<Vec<_>>().join(" OR ");
    let matches = format!(
        "WITH conv AS (
           SELECT m.session_id AS id, {SUMS}, {SUB_COST}, MIN(ts) AS first_ts, MAX(ts) AS last_ts, MAX({}) AS hit
           FROM messages m WHERE m.day BETWEEN :from AND :to GROUP BY m.session_id
         )
         SELECT conv.*, s.title, s.app_title, s.first_prompt FROM conv LEFT JOIN sessions s ON s.session_id = conv.id
         WHERE :q = '' OR conv.hit OR {}",
        if q.is_empty() { "0".into() } else { hit(&["m.project", "m.model", "m.calls"]) },
        hit(&["s.title", "s.app_title", "s.first_prompt"]),
    );
    let p = like(&q);
    let total = c.query_row(
        &format!("SELECT COUNT(*) AS conversations, COALESCE(SUM(messages), 0) AS messages, COALESCE(SUM(cost), 0) AS cost FROM ({matches})"),
        named_params! {":p": p, ":from": lo, ":to": hi, ":q": q},
        |r| to_map(r),
    )?;
    let limit = if limit == 0 { 50 } else { limit.clamp(1, 200) };
    let found = rows(
        c,
        &format!("{matches} ORDER BY last_ts DESC, id LIMIT :limit OFFSET :offset"),
        named_params! {":p": p, ":from": lo, ":to": hi, ":q": q, ":limit": limit, ":offset": offset.max(0)},
    )?;
    let counts = title_counts(c)?;
    let mut top = c.prepare_cached(
        "SELECT project FROM messages WHERE session_id = ? AND day BETWEEN ? AND ? GROUP BY project ORDER BY SUM(cost) DESC LIMIT 1",
    )?;
    let list = found
        .iter()
        .map(|r| {
            let id = r["id"].as_str();
            let project: Option<Option<String>> = top.query_row(params![id, lo, hi], |r| r.get(0)).optional()?;
            Ok(json!({
                "id": id, "name": conversation_name(r, id, &counts), "project": project.flatten(), "firstTs": r["first_ts"], "lastTs": r["last_ts"],
                "cost": r["cost"], "subagentCost": r["subagent_cost"], "tokens": tokens(r), "messages": r["messages"],
            }))
        })
        .collect::<Sql<Vec<_>>>()?;
    let first: Option<String> = c.query_row("SELECT MIN(day) FROM messages", [], |r| r.get(0))?;
    let size = |suffix: &str| std::fs::metadata(format!("{}{suffix}", db_path.display())).map_or(0, |m| m.len());
    Ok(json!({
        "from": from, "to": to, "q": q, "total": total, "conversations": list, "firstDay": first,
        "diskBytes": size("") + size("-wal"), "dir": tilde(db_path.parent().unwrap_or(Path::new("/"))),
    }))
}

/// One conversation in the range: cost per day, top kinds of work, most used tools.
pub fn conversation(c: &Connection, id: &str, from: Option<&str>, to: Option<&str>) -> Sql<Option<Value>> {
    let args = [id, from.unwrap_or("0000-01-01"), to.unwrap_or("9999-12-31")];
    let range = "WHERE session_id = ? AND day BETWEEN ? AND ?";
    let daily = rows(c, &format!("SELECT day, SUM(cost) AS cost FROM messages {range} GROUP BY day ORDER BY day"), args)?;
    if daily.is_empty() {
        return Ok(None);
    }
    let session = rows(c, "SELECT * FROM sessions WHERE session_id = ?", [id])?.pop().unwrap_or_default();
    let sql = format!("SELECT category AS key, SUM(cost) AS cost FROM messages {range} GROUP BY category ORDER BY cost DESC, key LIMIT 6");
    let categories = rows(c, &sql, args)?;
    let mut tools: HashMap<String, i64> = HashMap::new();
    let mut st = c.prepare_cached(&format!("SELECT calls FROM messages {range}"))?;
    let mut all = st.query(args)?;
    while let Some(r) = all.next()? {
        for call in parse_calls(r.get_ref(0)?.as_str().unwrap_or("[]")) {
            *tools.entry(call.name).or_insert(0) += 1;
        }
    }
    let mut tools: Vec<_> = tools.into_iter().collect();
    tools.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())));
    let tools: Vec<_> = tools.iter().take(8).map(|(name, count)| json!({"name": name, "count": count})).collect();
    let name = conversation_name(&session, Some(id), &title_counts(c)?);
    Ok(Some(json!({"id": id, "name": name, "daily": daily, "categories": categories, "tools": tools})))
}
