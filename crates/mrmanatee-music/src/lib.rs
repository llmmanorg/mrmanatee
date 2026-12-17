//! Music hand-off. Mr. Manatee never plays, downloads or proxies audio. It
//! asks the official YouTube Music client (the app, or music.youtube.com in
//! the user's browser) to play, using documented mechanisms only.

pub mod launch;
pub mod resolve;
pub mod youtube;

#[cfg(feature = "desktop")]
pub use launch::DesktopLauncher;
pub use launch::{Launcher, RecordingLauncher};
pub use resolve::Resolver;
pub use youtube::{YoutubeApi, YoutubeHit};

pub const YTM_ORIGIN: &str = "https://music.youtube.com";
pub const YTM_ANDROID_PACKAGE: &str = "com.google.android.apps.youtube.music";
