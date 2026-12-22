//! Which halves of the panel are on. Turning one off stops its work; its history stays.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Parts {
    pub mac: bool,
    pub claude: bool,
}

impl Default for Parts {
    fn default() -> Self {
        Self { mac: true, claude: true }
    }
}

pub struct Settings {
    file: PathBuf,
    parts: Mutex<Parts>,
}

impl Settings {
    /// A missing or unusable file means everything is on.
    pub fn load(dir: &Path) -> Self {
        let file = dir.join("settings.json");
        let saved = std::fs::read(&file).ok().and_then(|b| serde_json::from_slice::<Parts>(&b).ok());
        Self { file, parts: Mutex::new(saved.filter(|p| p.mac || p.claude).unwrap_or_default()) }
    }

    pub fn parts(&self) -> Parts {
        *self.parts.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Saves the change and runs `apply` with the result. One of the two must stay on.
    pub fn change(&self, mac: Option<bool>, claude: Option<bool>, apply: impl FnOnce(Parts)) -> Result<Parts, String> {
        let mut parts = self.parts.lock().unwrap_or_else(|e| e.into_inner());
        let next = Parts { mac: mac.unwrap_or(parts.mac), claude: claude.unwrap_or(parts.claude) };
        if !next.mac && !next.claude {
            return Err("at least one of mac and claude must stay on".into());
        }
        let tmp = self.file.with_extension("tmp");
        let text = serde_json::to_vec(&next).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(self.file.parent().unwrap_or(Path::new("/")))
            .and_then(|()| std::fs::write(&tmp, text))
            .and_then(|()| std::fs::rename(&tmp, &self.file))
            .map_err(|e| format!("settings not saved: {e}"))?;
        *parts = next;
        apply(next);
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;

    #[test]
    fn one_part_always_stays_on_and_the_choice_is_kept() {
        let d = TempDir::new();
        let dir = d.path("new");
        let s = Settings::load(&dir);
        assert_eq!(s.parts(), Parts { mac: true, claude: true });
        assert_eq!(s.change(None, Some(false), |_| {}), Ok(Parts { mac: true, claude: false }));
        assert!(s.change(Some(false), None, |_| panic!("applied")).is_err());
        assert_eq!(Settings::load(&dir).parts(), Parts { mac: true, claude: false });
        assert_eq!(s.change(Some(false), Some(true), |_| {}), Ok(Parts { mac: false, claude: true }));

        std::fs::write(dir.join("settings.json"), r#"{"mac":false,"claude":false}"#).unwrap();
        assert_eq!(Settings::load(&dir).parts(), Parts::default());
    }
}
