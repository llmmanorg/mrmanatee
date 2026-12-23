//! Mr. Manatee core: everything that does not touch a network, a device or a
//! UI toolkit. Configuration, wake phrase matching, the intent model, resolved
//! actions and the assistant state machine live here.

pub mod action;
pub mod config;
pub mod error;
pub mod intent;
pub mod state;
pub mod wake;

pub use action::{Action, HandoffSource, Platform, Resolution, Say, Tone, Track};
pub use config::{
    AudioConfig, Config, LlmmanConfig, MusicConfig, PlaybackMode, ServerConfig, UiConfig, UiLaunch,
    WakeConfig, DEFAULT_BIND, DEFAULT_PORT, DEFAULT_WAKE_PHRASE, WAKE_PRESETS,
};
pub use error::{Error, Result};
pub use intent::{
    looks_like_command, Intent, IntentCatalog, MediaKind, MusicPlaySkill, PlayRequest,
    PlaybackSkill, Skill, Transport,
};
pub use state::{Event, State, StateMachine};
pub use wake::{first_sentence, WakeHit, WakeMatch, WakeMatcher};
