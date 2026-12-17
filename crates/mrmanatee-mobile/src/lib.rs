//! Mr. Manatee inside the Android and iOS apps. The app is a thin native
//! shell: it calls `start` once, then shows `http://127.0.0.1:<port>/#key=<key>`
//! in a web view. The server, the listener and all logic are the same Rust
//! code the desktop program runs.
//!
//! The shell supplies two things only the operating system can do, through
//! [`Host`]: opening YouTube Music and asking for the microphone permission.

use std::path::Path;
use std::sync::{Arc, Mutex};

use mrmanatee_core::config::config_path;
use mrmanatee_core::{Action, Config, Error, Platform, Result, ServerConfig};
use mrmanatee_music::Launcher;
use mrmanatee_server::{App, AppOptions, RunningServer};

#[cfg(target_os = "android")]
mod android;
mod ffi;

/// What the native shell does for the program.
pub trait Host: Send + Sync {
    /// Hands an action to the official YouTube Music client.
    fn launch(&self, action: &Action) -> Result<()>;
    /// Makes sure the microphone may be used, asking the user if needed.
    fn request_microphone(&self) -> Result<()>;
}

struct HostLauncher(Arc<dyn Host>);

impl Launcher for HostLauncher {
    fn launch(&self, action: &Action) -> Result<()> {
        self.0.launch(action)
    }
}

pub struct Running {
    runtime: tokio::runtime::Runtime,
    app: Arc<App>,
    server: Option<RunningServer>,
    pub port: u16,
    pub key: String,
}

impl Running {
    pub fn stop(mut self) {
        self.app.shutdown();
        if let Some(s) = self.server.take() {
            self.runtime.block_on(s.stop());
        }
    }
}

/// Starts the program inside an app. `files_dir` is the app's private
/// storage; the configuration lives there. The server listens on a free
/// loopback port and requires a key made for this launch: on a phone,
/// loopback is shared by every app, so the key is what keeps them out.
pub fn start(files_dir: &Path, platform: Platform, host: Arc<dyn Host>) -> Result<Running> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| Error::Other(e.to_string()))?;
    let key = mrmanatee_server::security::generate_key().map_err(Error::Other)?;
    let path = config_path(files_dir);
    let mut cfg = Config::load(&path).unwrap_or_default();
    cfg.server = ServerConfig {
        port: 0,
        access_key: Some(key.clone()),
        ..ServerConfig::default()
    };
    let server_cfg = cfg.server.clone();
    let mut opts = AppOptions::new(path, platform, Arc::new(HostLauncher(host.clone())));
    opts.mic_permission = Some(Arc::new(move || host.request_microphone()));
    let (app, server) = runtime.block_on(async {
        let app = App::new(opts, cfg)?;
        let server = mrmanatee_server::start(app.clone(), server_cfg).await?;
        Ok::<_, Error>((app, server))
    })?;
    let port = server.addr.port();
    app.start_if_configured(None);
    Ok(Running {
        runtime,
        app,
        server: Some(server),
        port,
        key,
    })
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);

/// Starts once; returns the address fragment to open, `port` and `key`.
pub fn start_global(
    files_dir: &Path,
    platform: Platform,
    host: Arc<dyn Host>,
) -> Result<(u16, String)> {
    let mut slot = RUNNING.lock().unwrap();
    if let Some(r) = slot.as_ref() {
        return Ok((r.port, r.key.clone()));
    }
    let r = start(files_dir, platform, host)?;
    let out = (r.port, r.key.clone());
    *slot = Some(r);
    Ok(out)
}

pub fn stop_global() {
    let r = RUNNING.lock().unwrap().take();
    if let Some(r) = r {
        r.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    struct NoHost;
    impl Host for NoHost {
        fn launch(&self, _: &Action) -> Result<()> {
            Ok(())
        }
        fn request_microphone(&self) -> Result<()> {
            Ok(())
        }
    }

    fn get(port: u16, path: &str, key: Option<&str>) -> String {
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let auth = key
            .map(|k| format!("Authorization: Bearer {k}\r\n"))
            .unwrap_or_default();
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth}Connection: close\r\n\r\n"
        )
        .unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn the_in_app_server_needs_its_launch_key() {
        let dir = std::env::temp_dir().join(format!("mrmanatee-mobile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let r = start(&dir, Platform::Android, Arc::new(NoHost)).unwrap();
        assert!(get(r.port, "/", None).starts_with("HTTP/1.1 200"));
        assert!(get(r.port, "/api/snapshot", None).starts_with("HTTP/1.1 401"));
        let ok = get(r.port, "/api/snapshot", Some(&r.key));
        assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
        assert!(ok.contains("\"platform\":\"android\""), "{ok}");
        r.stop();
        let _ = std::fs::remove_dir_all(dir);
    }
}
