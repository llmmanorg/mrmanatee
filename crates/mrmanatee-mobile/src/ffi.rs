//! A C interface for the iOS shell (and any other host that can call C).
//! Strings are UTF-8, NUL terminated. Strings returned by this library are
//! freed with `mrmanatee_free_string`.

use std::ffi::{c_char, CStr, CString};
use std::path::PathBuf;
use std::sync::Arc;

use mrmanatee_core::{Action, Error, Platform, Result};

use crate::{start_global, stop_global, Host};

/// Callbacks into the shell. Each returns 0 on success.
#[repr(C)]
pub struct HostCallbacks {
    /// Opens the YouTube Music client for the action, given as JSON.
    pub launch: extern "C" fn(action_json: *const c_char) -> i32,
    /// Asks for microphone access, waiting for the answer.
    pub request_microphone: extern "C" fn() -> i32,
}

struct CHost(HostCallbacks);

impl Host for CHost {
    fn launch(&self, action: &Action) -> Result<()> {
        let json = serde_json::to_string(action).map_err(|e| Error::Handoff(e.to_string()))?;
        let c = CString::new(json).map_err(|e| Error::Handoff(e.to_string()))?;
        match (self.0.launch)(c.as_ptr()) {
            0 => Ok(()),
            _ => Err(Error::Handoff(
                "the system could not open YouTube Music or its web page".into(),
            )),
        }
    }

    fn request_microphone(&self) -> Result<()> {
        match (self.0.request_microphone)() {
            0 => Ok(()),
            _ => Err(Error::Audio(
                "microphone permission was refused; allow it in the system settings".into(),
            )),
        }
    }
}

fn reply(r: Result<(u16, String)>) -> *mut c_char {
    let text = match r {
        Ok((port, key)) => format!("OK {port} {key}"),
        Err(e) => format!("ERR {}", e.user_message()),
    };
    CString::new(text.replace('\0', " "))
        .unwrap_or_default()
        .into_raw()
}

/// Starts the program. Returns `OK <port> <key>` or `ERR <reason>`.
///
/// # Safety
/// `files_dir` must be a valid NUL terminated string. The function pointers in
/// `callbacks` must stay valid for the life of the process.
#[no_mangle]
pub unsafe extern "C" fn mrmanatee_start(
    files_dir: *const c_char,
    callbacks: HostCallbacks,
) -> *mut c_char {
    if files_dir.is_null() {
        return reply(Err(Error::Other("no storage directory".into())));
    }
    let dir = PathBuf::from(CStr::from_ptr(files_dir).to_string_lossy().into_owned());
    reply(start_global(
        &dir,
        Platform::current(),
        Arc::new(CHost(callbacks)),
    ))
}

#[no_mangle]
pub extern "C" fn mrmanatee_stop() {
    stop_global();
}

/// # Safety
/// `s` must come from this library and not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn mrmanatee_free_string(s: *mut c_char) {
    if !s.is_null() {
        drop(CString::from_raw(s));
    }
}
