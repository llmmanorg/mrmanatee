//! Messages between the program and a page. The program sends
//! [`PageCommand`]s (as events addressed to one page); the page answers with
//! [`Report`]s. Both are plain JSON.

use mrmanatee_core::Track;
use serde::{Deserialize, Serialize};

/// What the embedded player says it is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerState {
    /// Nothing loaded.
    #[default]
    Idle,
    Buffering,
    Playing,
    Paused,
    /// The queue played to its end.
    Ended,
    /// Stopped by the user; the item stays loaded.
    Stopped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum PageCommand {
    /// Load the queue and start at `index`. `autoplay` false only cues it.
    Load {
        provider: String,
        tracks: Vec<Track>,
        index: usize,
        autoplay: bool,
        volume: u8,
        muted: bool,
    },
    Pause,
    Resume,
    Stop,
    SetVolume {
        level: u8,
    },
    Mute,
    Unmute,
    /// Lower the volume to `percent` (or restore it) while the assistant
    /// listens or speaks.
    Duck {
        on: bool,
        percent: u8,
    },
    /// Another page took over: stop here.
    Deactivate,
}

/// What the active page reports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Report {
    State {
        state: PlayerState,
        #[serde(default)]
        index: usize,
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        volume: Option<u8>,
        #[serde(default)]
        muted: Option<bool>,
    },
    /// The player refused item `index` (not embeddable, removed, private).
    ItemError { index: usize, code: i64 },
    /// The browser blocked starting sound or playback.
    Blocked {
        #[serde(default)]
        reason: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn commands_are_tagged_by_cmd() {
        let v = serde_json::to_value(PageCommand::SetVolume { level: 30 }).unwrap();
        assert_eq!(v, json!({"cmd":"set_volume","level":30}));
        let c: PageCommand = serde_json::from_value(json!({"cmd":"pause"})).unwrap();
        assert_eq!(c, PageCommand::Pause);
    }

    #[test]
    fn reports_parse_with_missing_optional_fields() {
        let r: Report = serde_json::from_value(json!({"kind":"state","state":"playing"})).unwrap();
        assert_eq!(
            r,
            Report::State {
                state: PlayerState::Playing,
                index: 0,
                title: None,
                volume: None,
                muted: None
            }
        );
        let r: Report =
            serde_json::from_value(json!({"kind":"item_error","index":2,"code":101})).unwrap();
        assert_eq!(
            r,
            Report::ItemError {
                index: 2,
                code: 101
            }
        );
        assert!(serde_json::from_value::<Report>(json!({"kind":"nonsense"})).is_err());
    }
}
