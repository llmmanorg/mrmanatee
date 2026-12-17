//! Mr. Manatee runtime: the assistant (`app`), the HTTP server with its web UI
//! and JSON API (`http`, `ui`), and the request checks (`security`). No UI
//! toolkit and no native window: the user interface is a web page served on a
//! port, here and inside the Android and iOS apps alike.

pub mod app;
pub mod http;
pub mod security;
pub mod ui;

pub use app::{App, AppOptions, MicPermission, MicSource, Snapshot};
pub use http::{start, RunningServer};
