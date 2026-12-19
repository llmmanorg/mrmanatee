use serde::{Deserialize, Serialize};

use crate::intent::{Intent, Transport};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Desktop,
    Android,
    Ios,
}

impl Platform {
    pub fn current() -> Platform {
        if cfg!(target_os = "android") {
            Platform::Android
        } else if cfg!(target_os = "ios") {
            Platform::Ios
        } else {
            Platform::Desktop
        }
    }
}

/// How the item to play was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffSource {
    /// A YouTube Music search page; the user picks and presses play.
    SearchPage,
    /// The official YouTube Data API v3 returned an item id.
    YoutubeDataApi,
}

/// One item the embedded player can play.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    /// The provider's own id (a YouTube video id).
    pub id: String,
    pub title: String,
}

/// How loud a spoken reply or cue should sound to the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    /// A confirmation or an answer.
    Info,
    /// Something failed.
    Error,
    /// The user has to do something once (set a key, allow sound).
    Attention,
}

/// What the assistant says out loud, through llmman's speech endpoint when a
/// speech model is set, otherwise as a distinct earcon.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Say {
    pub text: String,
    pub tone: Tone,
}

impl Say {
    pub fn info(text: impl Into<String>) -> Say {
        Say {
            text: text.into(),
            tone: Tone::Info,
        }
    }
    pub fn error(text: impl Into<String>) -> Say {
        Say {
            text: text.into(),
            tone: Tone::Error,
        }
    }
    pub fn attention(text: impl Into<String>) -> Say {
        Say {
            text: text.into(),
            tone: Tone::Attention,
        }
    }
}

/// What Mr. Manatee does for a request. It plays only inside the provider's
/// official embedded player, or asks the official YouTube Music client to
/// play; it never fetches, proxies or caches media itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    /// Open this https URL. On desktop the default browser opens it; on
    /// mobile the system routes music.youtube.com links to the YouTube Music
    /// app when it is installed.
    OpenUrl { url: String },
    /// Android: the documented MEDIA_PLAY_FROM_SEARCH intent addressed to the
    /// YouTube Music app; `fallback_url` is opened when the app does not
    /// handle it.
    AndroidPlayFromSearch {
        package: String,
        /// One of artist, album, song, playlist, unstructured. The Kotlin side
        /// maps it to the `MediaStore` focus constants.
        media_focus: String,
        query: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        artist: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        album: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        playlist: Option<String>,
        fallback_url: String,
    },
    /// Play these items, in order, in the official embedded player of
    /// `provider` that the web page shows.
    PlayQueue {
        provider: String,
        query: String,
        items: Vec<Track>,
    },
    /// Control the embedded player that is already running.
    Transport { command: Transport },
    /// Nothing is launched; the assistant only answers.
    Reply { text: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resolution {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcript: Option<String>,
    pub intent: Intent,
    pub action: Action,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<HandoffSource>,
    pub platform: Platform,
    /// Set when the hand-off is less direct than it could be, for example
    /// when the YouTube Data API could not be used and a search page is opened.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// What to say out loud about this request, if anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub say: Option<Say>,
    /// True when nothing was launched because this was a dry run.
    pub dry_run: bool,
}

impl Action {
    /// A short line for the screen and the spoken reply.
    pub fn describe(&self) -> String {
        match self {
            Action::OpenUrl { url } => format!("Opening {url}"),
            Action::AndroidPlayFromSearch { query, .. } => {
                format!("Asking YouTube Music to play \"{query}\"")
            }
            Action::PlayQueue { query, items, .. } => {
                format!(
                    "Playing \"{query}\" in the embedded player ({} items)",
                    items.len()
                )
            }
            Action::Transport { command } => format!("Player command: {command:?}"),
            Action::Reply { text } => text.clone(),
        }
    }
}
