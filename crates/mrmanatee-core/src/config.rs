use serde::{Deserialize, Serialize};
use std::path::Path;

use crate::error::{Error, Result};

pub const DEFAULT_WAKE_PHRASE: &str = "Mr. Manatee";

/// Phrases offered in the settings screen. The words only select what the
/// user wants to say; they imply no connection with any other product.
pub const WAKE_PRESETS: &[&str] = &[
    "Mr. Manatee",
    "Alexa",
    "Hey Google",
    "OK Google",
    "Hey Siri",
    "Computer",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub wake: WakeConfig,
    pub llmman: LlmmanConfig,
    pub music: MusicConfig,
    pub audio: AudioConfig,
    pub server: ServerConfig,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    /// Start listening for the wake phrase as soon as the program starts. The
    /// web UI always shows whether the microphone is live and can switch it off.
    pub listen_on_start: bool,
}

impl Default for AudioConfig {
    fn default() -> Self {
        AudioConfig {
            listen_on_start: true,
        }
    }
}

pub const DEFAULT_BIND: &str = "127.0.0.1";
pub const DEFAULT_PORT: u16 = 17480;

/// The web UI and JSON API served by `mrmanatee serve`. Changes apply the
/// next time the program starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub bind: String,
    pub port: u16,
    /// Required on every API request when set, and required to start on an
    /// address that is not loopback.
    pub access_key: Option<String>,
    /// Extra Host header names accepted besides loopback names and IP
    /// addresses. A `*` matches any substring.
    pub allowed_hosts: Vec<String>,
    /// Extra Origins accepted besides the page's own. A `*` matches any
    /// substring.
    pub allowed_origins: Vec<String>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        ServerConfig {
            bind: DEFAULT_BIND.to_string(),
            port: DEFAULT_PORT,
            access_key: None,
            allowed_hosts: Vec::new(),
            allowed_origins: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WakeConfig {
    /// Any phrase. One of [`WAKE_PRESETS`] or text typed by the user.
    pub phrase: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LlmmanConfig {
    pub base_url: String,
    pub api_key: Option<String>,
    pub speech_model: String,
    pub chat_model: String,
    /// Optional spoken replies through llmman's /v1/audio/speech.
    pub tts_model: Option<String>,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct MusicConfig {
    /// Optional YouTube Data API v3 key supplied by the user.
    pub youtube_api_key: Option<String>,
}

impl Default for WakeConfig {
    fn default() -> Self {
        WakeConfig {
            phrase: DEFAULT_WAKE_PHRASE.to_string(),
        }
    }
}

impl Default for LlmmanConfig {
    fn default() -> Self {
        LlmmanConfig {
            base_url: "http://127.0.0.1:17434".to_string(),
            api_key: None,
            speech_model: "hf.co/handy-computer/canary-1b-v2-gguf:Q4_K_M".to_string(),
            chat_model: "hf.co/unsloth/Qwen3-1.7B-GGUF:Q4_K_M".to_string(),
            tts_model: None,
            timeout_secs: 120,
        }
    }
}

impl Config {
    pub fn from_toml(text: &str) -> Result<Config> {
        let mut cfg: Config = toml::from_str(text).map_err(|e| Error::Config(e.to_string()))?;
        cfg.normalise();
        Ok(cfg)
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string_pretty(self).map_err(|e| Error::Config(e.to_string()))
    }

    /// Reads the file; a missing file yields the defaults.
    pub fn load(path: &Path) -> Result<Config> {
        match std::fs::read_to_string(path) {
            Ok(text) => Config::from_toml(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(Error::Config(format!("{}: {e}", path.display()))),
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| Error::Config(e.to_string()))?;
        }
        let text = self.to_toml()?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text).map_err(|e| Error::Config(e.to_string()))?;
        // The file can hold API keys: readable by its owner only.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| Error::Config(e.to_string()))?;
        }
        std::fs::rename(&tmp, path).map_err(|e| Error::Config(e.to_string()))
    }

    fn normalise(&mut self) {
        self.llmman.base_url = self
            .llmman
            .base_url
            .trim()
            .trim_end_matches('/')
            .to_string();
        self.server.bind = self.server.bind.trim().to_string();
        if self.server.bind.is_empty() {
            self.server.bind = DEFAULT_BIND.to_string();
        }
        self.server.allowed_hosts.retain(|h| !h.trim().is_empty());
        self.server.allowed_origins.retain(|h| !h.trim().is_empty());
        self.wake.phrase = self.wake.phrase.trim().to_string();
        if self.wake.phrase.is_empty() {
            self.wake.phrase = DEFAULT_WAKE_PHRASE.to_string();
        }
        for key in [
            &mut self.llmman.api_key,
            &mut self.llmman.tts_model,
            &mut self.music.youtube_api_key,
            &mut self.server.access_key,
        ] {
            if key.as_deref().map(str::trim) == Some("") {
                *key = None;
            }
        }
    }

    /// Same as `normalise` but public for settings forms.
    pub fn cleaned(mut self) -> Config {
        self.normalise();
        self
    }
}

/// The default location of the configuration file, given the platform's
/// configuration directory.
pub fn config_path(config_dir: &Path) -> std::path::PathBuf {
    config_dir.join("config.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_phrase_is_mr_manatee_when_nothing_is_configured() {
        assert_eq!(Config::default().wake.phrase, "Mr. Manatee");
        assert_eq!(Config::from_toml("").unwrap().wake.phrase, "Mr. Manatee");
        let missing = Config::load(Path::new("/nonexistent/dir/config.toml")).unwrap();
        assert_eq!(missing.wake.phrase, DEFAULT_WAKE_PHRASE);
    }

    #[test]
    fn presets_include_the_required_phrases() {
        for p in [
            "Mr. Manatee",
            "Alexa",
            "Hey Google",
            "OK Google",
            "Hey Siri",
            "Computer",
        ] {
            assert!(WAKE_PRESETS.contains(&p));
        }
        assert_eq!(WAKE_PRESETS[0], DEFAULT_WAKE_PHRASE);
    }

    #[test]
    fn phrase_persists_across_save_and_load() {
        let dir = std::env::temp_dir().join(format!("mrmanatee-cfg-{}", std::process::id()));
        let path = config_path(&dir);
        let c = Config {
            wake: WakeConfig {
                phrase: "Alexa".into(),
            },
            llmman: LlmmanConfig {
                base_url: "https://box.lan:17434/".into(),
                ..LlmmanConfig::default()
            },
            ..Config::default()
        };
        c.save(&path).unwrap();
        let back = Config::load(&path).unwrap().cleaned();
        assert_eq!(back.wake.phrase, "Alexa");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn blanks_are_cleaned() {
        let c = Config::from_toml(
            "[wake]\nphrase = \"  \"\n[llmman]\nbase_url = \" http://h:1/ \"\napi_key = \"\"\n",
        )
        .unwrap();
        assert_eq!(c.wake.phrase, DEFAULT_WAKE_PHRASE);
        assert_eq!(c.llmman.base_url, "http://h:1");
        assert_eq!(c.llmman.api_key, None);
    }
}
