//! Mr. Manatee core: everything that does not touch a network, a device or a
//! UI toolkit. Configuration, wake phrase matching, the intent model, resolved
//! actions and the assistant state machine live here.

pub mod action;
pub mod config;
pub mod error;
pub mod intent;
pub mod state;
pub mod wake;

pub use action::{Action, HandoffSource, Platform, Resolution};
pub use config::{
    AudioConfig, Config, LlmmanConfig, MusicConfig, ServerConfig, WakeConfig, DEFAULT_BIND,
    DEFAULT_PORT, DEFAULT_WAKE_PHRASE, WAKE_PRESETS,
};
pub use error::{Error, Result};
pub use intent::{Intent, IntentCatalog, MediaKind, MusicPlaySkill, PlayRequest, Skill};
pub use state::{Event, State, StateMachine};
pub use wake::{WakeMatch, WakeMatcher};
