//! Android JNI bridge between `dev.rune.app_open_audible.AutoMediaBridge` and
//! [`super::android_auto`].
//!
//! Safety invariants:
//! - Every exported `extern "system"` function uses [`jni::EnvUnowned::with_env`] with
//!   [`jni::errors::LogErrorAndDefault`], which establishes a panic-catching boundary so no Rust
//!   panic can unwind across the JNI FFI ABI.
//! - Global references cached in `BRIDGE_CLASS` stay valid for the ART process lifetime and are
//!   invoked only after attaching the calling thread via [`jni::JavaVM::attach_current_thread_for_scope`].

#![allow(unsafe_code)]

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use jni::errors::LogErrorAndDefault;
use jni::objects::{Global, JByteArray, JClass, JString};
use jni::sys::{jboolean, jdouble, jint};
use jni::{Env, EnvUnowned, JValue, JavaVM, jni_sig, jni_str};

use super::android_auto::{
    AutoCommand, browse_children, cover_bytes, dispatch_command, ensure_cold_hydrated,
    search_items, session_snapshot, set_change_listener,
};

static BRIDGE_CLASS: OnceLock<Global<JClass<'static>>> = OnceLock::new();

fn opt_jstring(env: &Env<'_>, s: &JString<'_>) -> Option<String> {
    if s.is_null() {
        return None;
    }
    s.try_to_string(env).ok()
}

fn ensure_listener(env: &Env<'_>, class: &JClass<'_>) {
    if BRIDGE_CLASS.get().is_some() {
        return;
    }
    if let Ok(global) = env.new_global_ref(class) {
        let _ = BRIDGE_CLASS.set(global);
        set_change_listener(Arc::new(|catalog_changed, playback_changed| {
            notify_kotlin(catalog_changed, playback_changed);
        }));
    }
}

fn notify_kotlin(catalog_changed: bool, playback_changed: bool) {
    let Some(cls) = BRIDGE_CLASS.get() else {
        return;
    };
    let Ok(vm) = JavaVM::singleton() else {
        return;
    };
    let _ = vm.attach_current_thread_for_scope(|env| -> jni::errors::Result<()> {
        let _ = env.call_static_method(
            cls,
            jni_str!("onSessionChanged"),
            jni_sig!("(ZZ)V"),
            &[
                JValue::Bool(catalog_changed as jboolean),
                JValue::Bool(playback_changed as jboolean),
            ],
        )?;
        Ok(())
    });
}

// SAFETY: Called by ART from `dev.rune.app_open_audible.AutoMediaBridge.nativeInitContext`;
// `unowned_env` wraps `catch_unwind` and binds local references to this JNI frame.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_rune_app_1open_1audible_AutoMediaBridge_nativeInitContext<
    'local,
>(
    mut unowned_env: EnvUnowned<'local>,
    class: JClass<'local>,
    files_dir: JString<'local>,
    cache_dir: JString<'local>,
    no_backup_files_dir: JString<'local>,
    downloads_dir: JString<'local>,
    _language_tags: JString<'local>,
) {
    unowned_env
        .with_env(|env| -> jni::errors::Result<()> {
            ensure_listener(env, &class);
            if let (Some(files), Some(cache)) =
                (opt_jstring(env, &files_dir), opt_jstring(env, &cache_dir))
            {
                hobel::dirs::set_android_paths(
                    PathBuf::from(files),
                    PathBuf::from(cache),
                    opt_jstring(env, &no_backup_files_dir).map(PathBuf::from),
                    opt_jstring(env, &downloads_dir).map(PathBuf::from),
                );
            }
            ensure_cold_hydrated();
            Ok(())
        })
        .resolve::<LogErrorAndDefault>();
}

// SAFETY: Called by ART from `AutoMediaBridge.nativeSessionJson`; panics are caught inside `with_env`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_rune_app_1open_1audible_AutoMediaBridge_nativeSessionJson<
    'local,
>(
    mut unowned_env: EnvUnowned<'local>,
    class: JClass<'local>,
) -> JString<'local> {
    unowned_env
        .with_env(|env| -> jni::errors::Result<JString<'local>> {
            ensure_listener(env, &class);
            let json = serde_json::to_string(&session_snapshot()).unwrap_or_else(|_| "{}".into());
            JString::from_str(env, json)
        })
        .resolve::<LogErrorAndDefault>()
}

// SAFETY: Called by ART from `AutoMediaBridge.nativeBrowseChildrenJson`; panics are caught inside `with_env`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_rune_app_1open_1audible_AutoMediaBridge_nativeBrowseChildrenJson<
    'local,
>(
    mut unowned_env: EnvUnowned<'local>,
    class: JClass<'local>,
    parent_id: JString<'local>,
) -> JString<'local> {
    unowned_env
        .with_env(|env| -> jni::errors::Result<JString<'local>> {
            ensure_listener(env, &class);
            let parent = opt_jstring(env, &parent_id).unwrap_or_default();
            let items = browse_children(&parent);
            let json = serde_json::to_string(&items).unwrap_or_else(|_| "[]".into());
            JString::from_str(env, json)
        })
        .resolve::<LogErrorAndDefault>()
}

// SAFETY: Called by ART from `AutoMediaBridge.nativeSearchJson`; panics are caught inside `with_env`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_rune_app_1open_1audible_AutoMediaBridge_nativeSearchJson<'local>(
    mut unowned_env: EnvUnowned<'local>,
    class: JClass<'local>,
    query: JString<'local>,
) -> JString<'local> {
    unowned_env
        .with_env(|env| -> jni::errors::Result<JString<'local>> {
            ensure_listener(env, &class);
            let q = opt_jstring(env, &query).unwrap_or_default();
            let items = search_items(&q);
            let json = serde_json::to_string(&items).unwrap_or_else(|_| "[]".into());
            JString::from_str(env, json)
        })
        .resolve::<LogErrorAndDefault>()
}

// SAFETY: Called by ART from `AutoMediaBridge.nativeCoverBytes`; panics are caught inside `with_env`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_rune_app_1open_1audible_AutoMediaBridge_nativeCoverBytes<'local>(
    mut unowned_env: EnvUnowned<'local>,
    class: JClass<'local>,
    book_id: JString<'local>,
) -> JByteArray<'local> {
    unowned_env
        .with_env(|env| -> jni::errors::Result<JByteArray<'local>> {
            ensure_listener(env, &class);
            let Some(id) = opt_jstring(env, &book_id) else {
                return Ok(JByteArray::null());
            };
            match cover_bytes(&id) {
                Some(bytes) if !bytes.is_empty() => env.byte_array_from_slice(&bytes),
                _ => Ok(JByteArray::null()),
            }
        })
        .resolve::<LogErrorAndDefault>()
}

// SAFETY: Called by ART from `AutoMediaBridge.nativeCommand`; panics are caught inside `with_env`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_rune_app_1open_1audible_AutoMediaBridge_nativeCommand<'local>(
    mut unowned_env: EnvUnowned<'local>,
    class: JClass<'local>,
    kind: jint,
    arg: JString<'local>,
    value: jdouble,
) {
    unowned_env
        .with_env(|env| -> jni::errors::Result<()> {
            ensure_listener(env, &class);
            let arg = opt_jstring(env, &arg);
            if let Some(cmd) = AutoCommand::from_bridge_call(kind, arg, value) {
                dispatch_command(cmd);
            }
            Ok(())
        })
        .resolve::<LogErrorAndDefault>();
}
