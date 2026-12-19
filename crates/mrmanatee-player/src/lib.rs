//! The player hub. Playback happens inside the web page, in the provider's
//! official embedded player; the program decides what to play and tells the
//! page. This crate holds the queue, the set of connected pages (exactly one
//! is the active player), the player state the page reports back, and the
//! messages that travel between them. It has no HTTP and no audio.

pub mod hub;
pub mod protocol;
pub mod queue;

pub use hub::{ControlReply, Hub, HubEvent, PlayResult, PlayerSnapshot, Registration};
pub use protocol::{PageCommand, PlayerState, Report};
pub use queue::Queue;
