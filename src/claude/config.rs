//! Shipped config with the user's own file of the same name merged over it, and the rules
//! that give a message its category and project.
use crate::util::home_str;
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::Path;

pub const FILES: [&str; 2] = ["pricing.json", "categories.json"];
const PRICING: &str = include_str!("../../config/pricing.json");
const CATEGORIES: &str = include_str!("../../config/categories.json");

pub struct Layered {
    pub data: Value,
    /// Stored next to the messages: a different hash means costs or categories are recomputed.
    pub hash: String,
}

/// Objects merge key by key; anything else (arrays included) is replaced.
fn deep_merge(base: &mut Value, over: Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                match b.get_mut(&k) {
                    Some(slot) => deep_merge(slot, v),
                    None => drop(b.insert(k, v)),
                }
            }
        }
        (b, o) => *b = o,
    }
}

fn layered(raw: &str, user: &Path) -> Result<Layered, String> {
    let user_raw = std::fs::read_to_string(user).ok();
    let mut data = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    if let Some(u) = &user_raw {
        deep_merge(&mut data, serde_json::from_str(u).map_err(|e| format!("{}: {e}", user.display()))?);
    }
    let hash = sha1_smol::Sha1::from(format!("{raw}\0{}", user_raw.unwrap_or_default())).digest().to_string();
    Ok(Layered { data, hash })
}

pub struct Config {
    pub pricing: Layered,
    pub categories: Layered,
    pub cats: Categories,
}

impl Config {
    pub fn load(user_dir: &Path) -> Result<Self, String> {
        let pricing = layered(PRICING, &user_dir.join(FILES[0]))?;
        let categories = layered(CATEGORIES, &user_dir.join(FILES[1]))?;
        let cats = Categories::compile(&categories.data)?;
        Ok(Self { pricing, categories, cats })
    }
}

#[derive(Clone, Default, Debug)]
pub struct Usage {
    pub model: String,
    pub speed: String,
    pub input: i64,
    pub output: i64,
    pub cache_creation: i64,
    pub cw5m: i64,
    pub cw1h: i64,
    pub cache_read: i64,
}

/// API list-price cost of one message, or `None` when the model is not in pricing.json.
pub fn message_cost(u: &Usage, pricing: &Value) -> Option<f64> {
    let model = pricing["models"].get(&u.model)?;
    // Older records may lack the 5m/1h split: the rest counts as 5m.
    let cw5m = u.cw5m + (u.cache_creation - u.cw5m - u.cw1h).max(0);
    let prompt = u.input + u.cache_read + cw5m + u.cw1h;
    let rates = match model.get("longContext") {
        Some(lc) if prompt as f64 > lc["thresholdTokens"].as_f64().unwrap_or(f64::INFINITY) => lc,
        _ => model,
    };
    let mult = if u.speed == "fast" { model["fastMultiplier"].as_f64().filter(|m| *m != 0.0).unwrap_or(1.0) } else { 1.0 };
    let part = |n: i64, k: &str| n as f64 * rates[k].as_f64().unwrap_or(0.0);
    let sum = part(u.input, "input") + part(u.output, "output") + part(cw5m, "cacheWrite5m") + part(u.cw1h, "cacheWrite1h") + part(u.cache_read, "cacheRead");
    Some(sum / 1_000_000.0 * mult)
}

pub struct Call {
    pub id: Value,
    pub name: String,
    pub text: String,
}

struct Rule {
    category: String,
    tool: Regex,
    input: Option<Regex>,
}

pub struct Categories {
    rules: Vec<Rule>,
    fallback: String,
    pub no_tools: String,
    pub roots: Vec<String>,
    aliases: Map<String, Value>,
    pub unknown: String,
}

/// JavaScript's `\b` and `\w` are ASCII-only.
fn js_regex(src: &str, ignore_case: bool) -> Result<Regex, String> {
    let build = |unicode| RegexBuilder::new(src).case_insensitive(ignore_case).unicode(unicode).build();
    build(false).or_else(|_| build(true)).map_err(|e| e.to_string())
}

impl Categories {
    fn compile(cfg: &Value) -> Result<Self, String> {
        let text = |v: &Value, d: &str| v.as_str().filter(|s| !s.is_empty()).unwrap_or(d).to_string();
        let mut rules = Vec::new();
        for r in cfg["rules"].as_array().ok_or("categories.json has no rules")? {
            rules.push(Rule {
                category: text(&r["category"], "shell"),
                tool: js_regex(r["tool"].as_str().unwrap_or(""), false)?,
                input: r["input"].as_str().filter(|s| !s.is_empty()).map(|s| js_regex(s, true)).transpose()?,
            });
        }
        let p = &cfg["projects"];
        let mut roots = Vec::new();
        if let Some(root) = p["root"].as_str().map(|r| r.trim_end_matches('/')).filter(|r| !r.is_empty()) {
            if let Some(rest) = root.strip_prefix('~') {
                roots.push(format!("{}{rest}", home_str()));
            }
            roots.push(root.to_string());
        }
        Ok(Self {
            rules,
            fallback: text(&cfg["fallback"], "shell"),
            no_tools: text(&cfg["noTools"], "chat"),
            roots,
            aliases: p["aliases"].as_object().cloned().unwrap_or_default(),
            unknown: text(&p["unknown"], "home"),
        })
    }

    fn of_call(&self, c: &Call) -> &str {
        let hit = self.rules.iter().find(|r| r.tool.is_match(&c.name) && r.input.as_ref().is_none_or(|i| i.is_match(&c.text)));
        hit.map_or(&self.fallback, |r| &r.category)
    }

    /// The category most calls got (ties go to the rule listed first), or `None` without calls.
    pub fn of_calls(&self, calls: &[Call]) -> Option<String> {
        let mut counts: Vec<(&str, usize)> = Vec::new();
        for c in calls {
            let cat = self.of_call(c);
            match counts.iter_mut().find(|(k, _)| *k == cat) {
                Some(e) => e.1 += 1,
                None => counts.push((cat, 1)),
            }
        }
        let rank = |cat: &str| self.rules.iter().position(|r| r.category == cat).unwrap_or(usize::MAX);
        let mut best: Option<(&str, usize)> = None;
        for (cat, n) in counts {
            if best.is_none_or(|(b, bn)| n > bn || (n == bn && rank(cat) < rank(b))) {
                best = Some((cat, n));
            }
        }
        best.map(|(c, _)| c.to_string())
    }

    pub fn alias(&self, name: &str) -> String {
        self.aliases.get(name).and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(name).to_string()
    }

    /// First project folder under the configured root mentioned in `text`.
    pub fn project_from(&self, text: &str) -> Option<String> {
        self.roots.iter().find_map(|root| {
            let at = text.find(&format!("{root}/"))? + root.len() + 1;
            let rest = &text[at..];
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || "._-".contains(c))).unwrap_or(rest.len());
            let name = &rest[..end];
            // A file sitting directly in the root is not a project.
            (end > 0 && (rest[end..].starts_with('/') || !name.contains('.'))).then(|| self.alias(name))
        })
    }
}

/// Names a working folder when no root is configured: the nearest folder at or above it that
/// holds .git, else its own name. The home folder is not a project.
#[derive(Default)]
pub struct ProjectFinder(HashMap<String, String>);

impl ProjectFinder {
    pub fn find(&mut self, cwd: &str) -> Option<String> {
        let start = cwd.trim_end_matches('/');
        let home = home_str();
        if start.is_empty() || start == home {
            return None;
        }
        if let Some(hit) = self.0.get(start) {
            return Some(hit.clone());
        }
        let base = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
        let dirs = Path::new(start).ancestors().take_while(|d| *d != Path::new(&home) && *d != Path::new("/"));
        let name = dirs.into_iter().find(|d| d.join(".git").exists()).and_then(base).or_else(|| base(Path::new(start)))?;
        self.0.insert(start.to_string(), name.clone());
        Some(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(name: &str, text: &str) -> Call {
        Call { id: Value::Null, name: name.into(), text: text.into() }
    }

    fn shipped() -> Categories {
        Categories::compile(&serde_json::from_str(CATEGORIES).unwrap()).unwrap()
    }

    #[test]
    fn categorises_by_first_matching_rule_and_majority() {
        let c = shipped();
        assert_eq!(c.of_calls(&[]), None);
        assert_eq!(c.of_calls(&[call("Bash", "cd x && GIT status")]).unwrap(), "github");
        assert_eq!(c.of_calls(&[call("Bash", "cargo test")]).unwrap(), "testing");
        assert_eq!(c.of_calls(&[call("Bash", "true")]).unwrap(), "shell");
        assert_eq!(c.of_calls(&[call("Read", "/a.rs"), call("Bash", "npm test")]).unwrap(), "testing", "tie: earlier rule");
        assert_eq!(c.of_calls(&[call("Read", "/a.rs"), call("Read", "/b.rs"), call("Bash", "npm test")]).unwrap(), "research");
    }

    #[test]
    fn finds_projects_under_the_root() {
        let c = Categories::compile(&json!({"rules": [], "projects": {"root": "/w/", "aliases": {"x-worktrees": "x"}}})).unwrap();
        assert_eq!(c.project_from("cat /w/api/src").as_deref(), Some("api"));
        assert_eq!(c.project_from("/w/x-worktrees/a").as_deref(), Some("x"));
        assert_eq!(c.project_from("/w/guide.html"), None);
        assert_eq!(c.project_from("/elsewhere"), None);
    }

    #[test]
    fn prices_messages() {
        let p = json!({"models": {"m": {"input": 1, "output": 10, "cacheWrite5m": 2, "cacheWrite1h": 4, "cacheRead": 0.5, "fastMultiplier": 2,
            "longContext": {"thresholdTokens": 1_000_000, "input": 3, "output": 0, "cacheWrite5m": 0, "cacheWrite1h": 0, "cacheRead": 0}}}});
        let mut u = Usage { model: "m".into(), input: 1_000_000, ..Default::default() };
        assert_eq!(message_cost(&u, &p), Some(1.0), "the threshold itself is not long context");
        u.speed = "fast".into();
        assert_eq!(message_cost(&u, &p), Some(2.0));
        u.input += 1;
        assert!(message_cost(&u, &p).unwrap() > 6.0);
        let split = Usage { model: "m".into(), cache_creation: 500_000, cw1h: 250_000, ..Default::default() };
        assert_eq!(message_cost(&split, &p), Some(1.5), "cache writes without a split count as 5m");
        assert_eq!(message_cost(&Usage { model: "?".into(), ..Default::default() }, &p), None);
    }

    #[test]
    fn merges_user_settings_over_shipped() {
        let mut a = json!({"a": {"x": 1, "y": 2}, "l": [1, 2]});
        deep_merge(&mut a, json!({"a": {"y": 3}, "l": [9]}));
        assert_eq!(a, json!({"a": {"x": 1, "y": 3}, "l": [9]}));
    }
}
