//! Names the app a process belongs to (see config/groups.json for the rules).
use crate::util::{home_str, redact_args};
use regex::Regex;
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

#[derive(Deserialize, Default)]
struct Rule {
    r#match: String,
    group: String,
}

#[derive(Deserialize, Default)]
struct Config {
    #[serde(rename = "projectsRoot")]
    projects_root: Option<String>,
    #[serde(default)]
    interpreters: Vec<String>,
    #[serde(default)]
    rules: Vec<Rule>,
}

pub struct Groups {
    rules: Vec<(Regex, String)>,
    interpreters: HashSet<String>,
    root: Option<String>,
    projects: HashMap<String, Option<String>>,
    home: String,
}

pub fn basename(p: &str) -> &str {
    p.trim_end_matches('/').rsplit('/').next().unwrap_or(p)
}

impl Groups {
    /// The shipped config with the user's own on top: their rules first, their settings win.
    pub fn load(shipped: &str, user: Option<&str>) -> Result<Self, String> {
        let base: Config = serde_json::from_str(shipped).map_err(|e| e.to_string())?;
        let user: Config = user.map_or(Ok(Config::default()), serde_json::from_str).map_err(|e| e.to_string())?;
        let home = home_str();
        let rules = user.rules.iter().chain(&base.rules);
        Ok(Self {
            rules: rules
                .map(|r| Regex::new(&r.r#match).map(|re| (re, r.group.clone())).map_err(|e| format!("rule for {}: {e}", r.group)))
                .collect::<Result<_, _>>()?,
            interpreters: base.interpreters.into_iter().chain(user.interpreters).collect(),
            root: user.projects_root.or(base.projects_root).map(|r| {
                let r = r.strip_prefix('~').map_or(r.clone(), |rest| format!("{home}{rest}"));
                r.trim_end_matches('/').to_string()
            }),
            projects: HashMap::new(),
            home,
        })
    }

    pub fn is_interpreter(&self, path: &str) -> bool {
        self.interpreters.contains(basename(path))
    }

    pub fn group_of(&mut self, path: &str, args: &str) -> String {
        static APP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:.*?/)?([^/]+)\.app/").unwrap());
        let subject = format!("{path} {args}");
        if let Some((_, g)) = self.rules.iter().find(|(re, _)| re.is_match(&subject)) {
            return g.clone();
        }
        if let Some(c) = APP.captures(path) {
            return c[1].to_string();
        }
        let exe = basename(path);
        if self.interpreters.contains(exe) {
            match script_of(args) {
                Some(Script::Inline) => return format!("{exe} · inline script"),
                Some(Script::Module(m)) => return format!("{exe} · {m}"),
                Some(Script::Path(p)) => return format!("{exe} · {}", self.short_script(p)),
                None => {}
            }
        }
        exe.to_string()
    }

    fn short_script(&mut self, arg: &str) -> String {
        static PKG: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"node_modules/(?:\.bin/([^/]+)|(@[^/]+/[^/]+|[^/.][^/]*))").unwrap());
        if let Some(c) = PKG.captures(arg) {
            return c.get(1).or(c.get(2)).unwrap().as_str().to_string();
        }
        if let Some(rest) = self.root.as_ref().and_then(|r| arg.strip_prefix(r.as_str())?.strip_prefix('/')) {
            return rest.split('/').next().unwrap_or(rest).to_string();
        }
        if arg.starts_with('/') {
            if let Some(p) = self.find_project(arg) {
                return p;
            }
        }
        let parts: Vec<&str> = arg.split('/').filter(|p| !p.is_empty()).collect();
        if arg.starts_with(&format!("{}/", self.home)) && parts.len() > 2 {
            return parts[parts.len() - 2..].join("/");
        }
        basename(arg).to_string()
    }

    /// The nearest folder above the script holding .git, else a package manifest.
    fn find_project(&mut self, script: &str) -> Option<String> {
        const MANIFESTS: &[&str] = &["package.json", "pyproject.toml", "Gemfile", "go.mod", "Cargo.toml", "composer.json"];
        let start = Path::new(script).parent()?;
        let key = start.to_string_lossy().into_owned();
        if let Some(hit) = self.projects.get(&key) {
            return hit.clone();
        }
        let home = Path::new(&self.home);
        let walk = |names: &[&str]| {
            let dirs = start.ancestors().take_while(|d| *d != home && *d != Path::new("/"));
            dirs.into_iter().find(|d| names.iter().any(|n| d.join(n).exists())).and_then(|d| Some(d.file_name()?.to_string_lossy().into_owned()))
        };
        let name = walk(&[".git"]).or_else(|| walk(MANIFESTS));
        if self.projects.len() > 500 {
            self.projects.clear();
        }
        self.projects.insert(key, name.clone());
        name
    }
}

enum Script<'a> {
    Inline,
    Module(&'a str),
    Path(&'a str),
}

pub fn looks_like_script(a: &str) -> bool {
    a.contains('/') || [".js", ".cjs", ".mjs", ".ts", ".cts", ".mts", ".py", ".rb", ".php", ".jar"].iter().any(|e| a.ends_with(e))
}

/// What an interpreter is running: its script, its -m module, or inline code.
fn script_of(args: &str) -> Option<Script<'_>> {
    let mut argv = args.split_whitespace().skip(1);
    while let Some(a) = argv.next() {
        match a {
            "-e" | "--eval" | "-p" | "--print" | "-c" => return Some(Script::Inline),
            "-m" => {
                if let Some(m) = argv.next() {
                    return Some(Script::Module(m));
                }
            }
            _ if a.starts_with('-') => {}
            _ => return looks_like_script(a).then_some(Script::Path(a)), // a subcommand is not a script
        }
    }
    None
}

/// Makes relative scripts absolute, so 'node src/server.js' is named after its project.
pub fn absolute_args(args: &str, cwd: &str) -> String {
    let words = args.split_whitespace().enumerate().map(|(i, x)| {
        if i == 0 || x.starts_with(['-', '/']) || !x.contains(['/', '.']) {
            return x.to_string();
        }
        let mut parts: Vec<&str> = cwd.split('/').filter(|p| !p.is_empty()).collect();
        for p in x.split('/') {
            match p {
                "" | "." => {}
                ".." => drop(parts.pop()),
                p => parts.push(p),
            }
        }
        format!("/{}", parts.join("/"))
    });
    words.collect::<Vec<_>>().join(" ")
}

pub fn has_relative_script(args: &str) -> bool {
    args.split_whitespace().skip(1).any(|x| !x.starts_with(['-', '/']) && x.contains(['/', '.']))
}

/// The row shown for one process: its name and arguments, with credentials masked.
pub fn label(path: &str, args: &str) -> String {
    let exe = basename(path);
    let rest = args
        .strip_prefix(path)
        .or_else(|| args.strip_prefix(exe))
        .unwrap_or_else(|| args.split_once(char::is_whitespace).map_or("", |(_, r)| r))
        .trim();
    if rest.is_empty() { exe.to_string() } else { crate::util::js_slice(&redact_args(&format!("{exe} {rest}")), 140) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups(user: Option<&str>) -> Groups {
        Groups::load(include_str!("../../config/groups.json"), user).unwrap()
    }

    #[test]
    fn names_apps_and_tools() {
        let mut g = groups(None);
        let helper = "/Applications/Google Chrome.app/Contents/Frameworks/X.framework/Helpers/Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper";
        assert_eq!(g.group_of(helper, helper), "Google Chrome");
        assert_eq!(g.group_of("/opt/homebrew/bin/ffmpeg", "ffmpeg -i a.mp4"), "ffmpeg");
        assert_eq!(g.group_of("node", "node -e 1"), "node · inline script");
        assert_eq!(g.group_of("python3", "python3 -m http.server"), "python3 · http.server");
        assert_eq!(g.group_of("node", "node /x/node_modules/.bin/vite dev"), "node · vite");
        assert_eq!(g.group_of("/usr/sbin/cfprefsd", "/usr/sbin/cfprefsd agent"), "cfprefsd");
    }

    #[test]
    fn user_rules_come_first() {
        let mut g = groups(Some(r#"{"projectsRoot":"/w","rules":[{"match":"ffmpeg","group":"Mine"}]}"#));
        assert_eq!(g.group_of("ffmpeg", "ffmpeg"), "Mine");
        assert_eq!(g.group_of("node", "node /w/api/src/server.js"), "node · api");
        assert!(Groups::load("{}", Some("{ bad")).is_err());
    }

    #[test]
    fn relative_scripts_use_the_working_folder() {
        assert_eq!(absolute_args("node ../b/s.js --x=./y plain", "/w/a"), "node /w/b/s.js --x=./y plain");
        assert!(has_relative_script("node src/x.js") && !has_relative_script("node /src/x.js run"));
    }

    #[test]
    fn labels_drop_the_path_and_mask_secrets() {
        assert_eq!(label("/a b/tool", "/a b/tool --password hunter2"), "tool --password [redacted]");
        assert_eq!(label("/usr/libexec/x", "/usr/libexec/x"), "x");
    }
}
