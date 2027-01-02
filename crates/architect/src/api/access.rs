//! `api.json`: where the API is, and the key for it.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// How to connect, as saved in `api.json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Access {
    pub url: String,
    pub key: String,
}
impl Access {
    /// `ARCHITECT_API_FILE` names another file, for tests.
    pub fn file() -> Option<PathBuf> {
        std::env::var_os("ARCHITECT_API_FILE")
            .map(PathBuf::from)
            .or_else(|| {
                Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"Architect\api.json"))
            })
    }
    pub fn load() -> Option<Self> {
        serde_json::from_slice(&std::fs::read(Self::file()?).ok()?).ok()
    }
    /// Whether an Architect window answers there now.
    pub(super) fn is_served(&self) -> bool {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(1)))
            .proxy(None)
            .build();
        let about = ureq::Agent::new_with_config(config)
            .get(format!("{}/v1", self.url))
            .header("Authorization", format!("Bearer {}", self.key))
            .call()
            .ok()
            .and_then(|mut r| r.body_mut().read_json::<Value>().ok());
        about.is_some_and(|a| a["name"] == "The Architect")
    }
    /// Keeps the key of the last time, so programs can go on using it.
    pub(super) fn renew(port: u16) -> Result<Self, String> {
        let old = Self::load().map(|a| a.key).filter(|k| k.len() == 64);
        let key = match old {
            Some(key) => key,
            None => {
                let mut bytes = [0; 32];
                getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
                bytes.iter().map(|b| format!("{b:02x}")).collect()
            }
        };
        let access = Self {
            url: format!("http://127.0.0.1:{port}"),
            key,
        };
        let file = Self::file().ok_or("There is no local app data folder")?;
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_vec_pretty(&access).map_err(|e| e.to_string())?;
        // In one step, so that nobody reads half of it.
        let own = file.with_extension(std::process::id().to_string());
        let saved = std::fs::write(&own, text).and_then(|()| std::fs::rename(&own, &file));
        if let Err(e) = saved {
            let _ = std::fs::remove_file(&own);
            return Err(e.to_string());
        }
        Ok(access)
    }
}
