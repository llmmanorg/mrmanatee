use std::sync::Mutex;

use mrmanatee_core::{Action, Error, Result};

/// Performs an action on the device. The desktop implementation opens the
/// default browser; the mobile implementations live in the app.
pub trait Launcher: Send + Sync {
    fn launch(&self, action: &Action) -> Result<()>;
}

#[cfg(feature = "desktop")]
pub struct DesktopLauncher;

#[cfg(feature = "desktop")]
impl Launcher for DesktopLauncher {
    fn launch(&self, action: &Action) -> Result<()> {
        match action {
            Action::OpenUrl { url } => open::that_detached(url)
                .map_err(|e| Error::Handoff(format!("could not open the default browser: {e}"))),
            Action::AndroidPlayFromSearch { fallback_url, .. } => open::that_detached(fallback_url)
                .map_err(|e| Error::Handoff(format!("could not open the default browser: {e}"))),
            Action::Reply { .. } | Action::PlayQueue { .. } | Action::Transport { .. } => Ok(()),
        }
    }
}

/// Remembers what it was asked to launch. For tests and dry runs.
#[derive(Default)]
pub struct RecordingLauncher {
    pub launched: Mutex<Vec<Action>>,
    pub fail_with: Option<String>,
}

impl Launcher for RecordingLauncher {
    fn launch(&self, action: &Action) -> Result<()> {
        if let Some(reason) = &self.fail_with {
            return Err(Error::Handoff(reason.clone()));
        }
        self.launched.lock().unwrap().push(action.clone());
        Ok(())
    }
}
