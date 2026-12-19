//! Opens the web UI in a browser window on the machine that runs the
//! program, with sound allowed to start for this page where the browser
//! documents a way to say so.
//!
//! It only starts the user's own installed browser and gives it the page
//! address. It never touches the page's content or the player inside it.
//!
//! * Chromium family (Chrome, Chromium, Edge, Brave, Vivaldi): the documented
//!   command line switch `--autoplay-policy=no-user-gesture-required`
//!   (https://developer.chrome.com/blog/autoplay), in a window of its own
//!   (`--app=URL`) with a profile of its own, so that the switch is not
//!   ignored by an already running browser.
//! * Firefox: no command line switch exists. A profile of its own gets the
//!   documented preference `media.autoplay.default` set to 0 (allow), which
//!   is listed under "Preferences Affected" of the Autoplay permission in
//!   Mozilla's policy documentation. The profile also sets
//!   `browser.shell.checkDefaultBrowser` to false, the preference behind the
//!   documented policy DontCheckDefaultBrowser, so that the window does not
//!   ask whether Firefox is the default browser. No other preference is set.
//! * Safari and anything else: the system's default browser, which needs the
//!   per-website setting described in the README.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use mrmanatee_core::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Chromium,
    Firefox,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub family: Family,
    pub program: PathBuf,
}

const CHROMIUM_NAMES: &[&str] = &[
    "google-chrome",
    "google-chrome-stable",
    "chromium",
    "chromium-browser",
    "microsoft-edge",
    "microsoft-edge-stable",
    "brave-browser",
    "vivaldi",
];
const FIREFOX_NAMES: &[&str] = &["firefox", "firefox-esr"];

#[cfg(target_os = "macos")]
const KNOWN_PATHS: &[(&str, Family)] = &[
    (
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        Family::Chromium,
    ),
    (
        "/Applications/Chromium.app/Contents/MacOS/Chromium",
        Family::Chromium,
    ),
    (
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        Family::Chromium,
    ),
    (
        "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        Family::Chromium,
    ),
    (
        "/Applications/Firefox.app/Contents/MacOS/firefox",
        Family::Firefox,
    ),
];
#[cfg(target_os = "windows")]
const KNOWN_PATHS: &[(&str, Family)] = &[
    (
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        Family::Chromium,
    ),
    (
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        Family::Chromium,
    ),
    (
        r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        Family::Chromium,
    ),
    (
        r"C:\Program Files\Mozilla Firefox\firefox.exe",
        Family::Firefox,
    ),
];
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
const KNOWN_PATHS: &[(&str, Family)] = &[];

fn on_path(name: &str, path_var: &str) -> Option<PathBuf> {
    for dir in std::env::split_paths(path_var) {
        for ext in ["", ".exe"] {
            let p = dir.join(format!("{name}{ext}"));
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

/// The first installed browser that has a documented way to allow sound for
/// the page: Chromium family first, then Firefox.
pub fn find_browser(path_var: &str) -> Option<Found> {
    for n in CHROMIUM_NAMES {
        if let Some(p) = on_path(n, path_var) {
            return Some(Found {
                family: Family::Chromium,
                program: p,
            });
        }
    }
    for n in FIREFOX_NAMES {
        if let Some(p) = on_path(n, path_var) {
            return Some(Found {
                family: Family::Firefox,
                program: p,
            });
        }
    }
    KNOWN_PATHS
        .iter()
        .find(|(p, _)| Path::new(p).is_file())
        .map(|(p, f)| Found {
            family: *f,
            program: PathBuf::from(p),
        })
}

/// The command line for a browser, without running it.
pub fn command_line(found: &Found, url: &str, profile: &Path) -> Vec<String> {
    match found.family {
        Family::Chromium => vec![
            format!("--user-data-dir={}", profile.display()),
            "--autoplay-policy=no-user-gesture-required".to_string(),
            "--no-first-run".to_string(),
            "--no-default-browser-check".to_string(),
            format!("--app={url}"),
        ],
        Family::Firefox => vec![
            "-no-remote".to_string(),
            "-profile".to_string(),
            profile.display().to_string(),
            "-new-window".to_string(),
            url.to_string(),
        ],
    }
}

/// The preference file Firefox reads from its profile directory.
pub fn firefox_user_js() -> &'static str {
    "// Written by mrmanatee: allow sound to start without a click.\n\
     user_pref(\"media.autoplay.default\", 0);\n\
     user_pref(\"browser.shell.checkDefaultBrowser\", false);\n"
}

/// Opens `url` as the user asked. `Default` is the system's default browser;
/// `App` is a browser window with sound allowed when one is installed (and
/// the default browser when none is).
pub fn open(url: &str, app: bool, config_dir: &Path) -> Result<String, Error> {
    if app {
        let path_var = std::env::var("PATH").unwrap_or_default();
        if let Some(found) = find_browser(&path_var) {
            let profile = config_dir.join(match found.family {
                Family::Chromium => "browser-profile-chromium",
                Family::Firefox => "browser-profile-firefox",
            });
            std::fs::create_dir_all(&profile).map_err(|e| Error::Other(e.to_string()))?;
            if found.family == Family::Firefox {
                std::fs::write(profile.join("user.js"), firefox_user_js())
                    .map_err(|e| Error::Other(e.to_string()))?;
            }
            // Extra arguments for the browser, for example a sandbox switch in a
            // container: MRMANATEE_BROWSER_ARGS="--no-sandbox".
            let extra: Vec<String> = std::env::var("MRMANATEE_BROWSER_ARGS")
                .unwrap_or_default()
                .split_whitespace()
                .map(str::to_string)
                .collect();
            Command::new(&found.program)
                .args(extra)
                .args(command_line(&found, url, &profile))
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| {
                    Error::Other(format!("could not start {}: {e}", found.program.display()))
                })?;
            return Ok(format!(
                "{} window with sound allowed for this page",
                found.program.file_name().map_or_else(
                    || "browser".to_string(),
                    |n| n.to_string_lossy().into_owned()
                )
            ));
        }
    }
    open::that_detached(url)
        .map_err(|e| Error::Other(format!("could not open the default browser: {e}")))?;
    Ok("default browser (sound may need allowing once for this address)".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_bin(dir: &Path, name: &str) {
        let p = dir.join(name);
        std::fs::write(&p, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mrmanatee-br-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn chromium_gets_the_documented_autoplay_switch_and_its_own_window_and_profile() {
        let f = Found {
            family: Family::Chromium,
            program: "/x/chromium".into(),
        };
        let args = command_line(&f, "http://127.0.0.1:17480/", Path::new("/p"));
        assert!(args.contains(&"--autoplay-policy=no-user-gesture-required".to_string()));
        assert!(args.contains(&"--app=http://127.0.0.1:17480/".to_string()));
        assert!(args.contains(&"--user-data-dir=/p".to_string()));
    }

    #[test]
    fn firefox_gets_its_own_profile_with_the_autoplay_preference() {
        let f = Found {
            family: Family::Firefox,
            program: "/x/firefox".into(),
        };
        let args = command_line(&f, "http://127.0.0.1:17480/", Path::new("/p"));
        assert_eq!(args[..3], ["-no-remote", "-profile", "/p"]);
        assert!(firefox_user_js().contains("user_pref(\"media.autoplay.default\", 0);"));
    }

    #[test]
    fn chromium_family_is_preferred_and_firefox_is_the_second_choice() {
        let d = temp("find");
        fake_bin(&d, "firefox");
        let only_ff = find_browser(d.to_str().unwrap()).unwrap();
        assert_eq!(only_ff.family, Family::Firefox);
        fake_bin(&d, "chromium");
        let both = find_browser(d.to_str().unwrap()).unwrap();
        assert_eq!(both.family, Family::Chromium);
        assert_eq!(
            find_browser("/nonexistent-dir-for-test"),
            None.or(find_known())
        );
        let _ = std::fs::remove_dir_all(d);
    }

    fn find_known() -> Option<Found> {
        // On macOS and Windows the well known install paths can match.
        find_browser("")
    }
}
