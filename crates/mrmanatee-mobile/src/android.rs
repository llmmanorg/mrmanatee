//! JNI entry points for `org.llmman.mrmanatee.Native`. The Kotlin shell
//! passes its `Context` and a `Host` object whose methods open YouTube Music
//! and ask for the microphone.

use std::path::PathBuf;
use std::sync::{Arc, Once};

use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
use jni::sys::jstring;
use jni::{JNIEnv, JavaVM};
use mrmanatee_core::{Action, Error, Platform, Result};

use crate::{start_global, stop_global, Host};

struct JavaHost {
    vm: JavaVM,
    host: GlobalRef,
}

impl JavaHost {
    fn with_env<T>(&self, f: impl FnOnce(&mut JNIEnv) -> jni::errors::Result<T>) -> Option<T> {
        let mut env = self.vm.attach_current_thread().ok()?;
        let out = f(&mut env);
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_clear();
            return None;
        }
        out.ok()
    }
}

impl Host for JavaHost {
    fn launch(&self, action: &Action) -> Result<()> {
        let json = serde_json::to_string(action).map_err(|e| Error::Handoff(e.to_string()))?;
        let answer = self.with_env(|env| {
            let arg = env.new_string(&json)?;
            let res = env.call_method(
                &self.host,
                "launch",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&arg)],
            )?;
            let obj = res.l()?;
            let s: String = env.get_string(&JString::from(obj))?.into();
            Ok(s)
        });
        match answer {
            Some(s) if s.is_empty() => Ok(()),
            Some(s) => Err(Error::Handoff(s)),
            None => Err(Error::Handoff("the app could not be reached".into())),
        }
    }

    fn request_microphone(&self) -> Result<()> {
        let granted = self
            .with_env(|env| {
                env.call_method(&self.host, "requestMicrophone", "()Z", &[])?
                    .z()
            })
            .unwrap_or(false);
        if granted {
            Ok(())
        } else {
            Err(Error::Audio(
                "microphone permission was refused; allow it in the system settings".into(),
            ))
        }
    }
}

static CONTEXT: Once = Once::new();

fn run(
    env: &mut JNIEnv,
    files_dir: JString,
    context: JObject,
    host: JObject,
) -> Result<(u16, String)> {
    let dir: String = env
        .get_string(&files_dir)
        .map_err(|e| Error::Other(e.to_string()))?
        .into();
    let vm = env.get_java_vm().map_err(|e| Error::Other(e.to_string()))?;
    let host = env
        .new_global_ref(host)
        .map_err(|e| Error::Other(e.to_string()))?;
    // The audio backend looks the audio service up through this context.
    CONTEXT.call_once(|| {
        if let (Ok(vm2), Ok(ctx)) = (env.get_java_vm(), env.new_global_ref(&context)) {
            // SAFETY: the pointers stay valid because the global reference is
            // leaked on purpose and the VM outlives the process.
            unsafe {
                ndk_context::initialize_android_context(
                    vm2.get_java_vm_pointer().cast(),
                    ctx.as_obj().as_raw().cast(),
                );
            }
            std::mem::forget(ctx);
        }
    });
    start_global(
        &PathBuf::from(dir),
        Platform::Android,
        Arc::new(JavaHost { vm, host }),
    )
}

/// `Native.start(filesDir, context, host)`: returns `OK <port> <key>` or `ERR <reason>`.
#[no_mangle]
pub extern "system" fn Java_org_llmman_mrmanatee_Native_start(
    mut env: JNIEnv,
    _class: JClass,
    files_dir: JString,
    context: JObject,
    host: JObject,
) -> jstring {
    let text = match run(&mut env, files_dir, context, host) {
        Ok((port, key)) => format!("OK {port} {key}"),
        Err(e) => format!("ERR {}", e.user_message()),
    };
    env.new_string(text)
        .map(|s| s.into_raw())
        .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "system" fn Java_org_llmman_mrmanatee_Native_stop(_env: JNIEnv, _class: JClass) {
    stop_global();
}
