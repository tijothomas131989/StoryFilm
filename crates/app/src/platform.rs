//! What the app needs from the phone: device facts, heat, the clipboard,
//! keeping the screen on, and model downloads. On Android this goes through
//! one Kotlin method (`StoryFilmApp.bridge`); elsewhere a small stand-in.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use storyfilm_domain::models::ModelFile;

/// Facts about the phone. Every field is optional on the wire, so an older
/// or odd phone still gives a report.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceReport {
    pub manufacturer: String,
    pub brand: String,
    pub model: String,
    pub device: String,
    pub hardware: String,
    pub board: String,
    pub soc_manufacturer: Option<String>,
    pub soc_model: Option<String>,
    pub android_release: String,
    pub android_sdk: u32,
    pub abis: Vec<String>,
    pub ram_total_bytes: u64,
    pub ram_available_bytes: u64,
    pub storage_free_bytes: u64,
    pub storage_total_bytes: u64,
}

impl DeviceReport {
    /// "Samsung SM-A155F".
    pub fn phone_name(&self) -> String {
        let maker = capitalise(&self.manufacturer);
        if self
            .model
            .to_lowercase()
            .starts_with(&self.manufacturer.to_lowercase())
        {
            self.model.clone()
        } else {
            format!("{maker} {}", self.model).trim().to_string()
        }
    }

    /// "MediaTek MT6789", or the hardware name on Android 11 and older.
    pub fn chip_name(&self) -> String {
        match (&self.soc_manufacturer, &self.soc_model) {
            (Some(m), Some(c)) if !c.is_empty() && c != "unknown" => {
                format!("{} {c}", capitalise(m)).trim().to_string()
            }
            _ if !self.hardware.is_empty() => self.hardware.clone(),
            _ => self.board.clone(),
        }
    }
}

fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// How warm the phone is. Android's thermal status: 0 none, 1 light,
/// 2 moderate, 3 severe (the phone slows down), 4 critical, 5 emergency,
/// 6 shutdown.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Heat {
    pub thermal_status: Option<i32>,
    /// 1.0 means the phone will start slowing down.
    pub headroom: Option<f64>,
    pub battery_c: Option<f64>,
    pub battery_percent: Option<i32>,
    pub charging: Option<bool>,
}

impl Heat {
    pub fn status_words(&self) -> &'static str {
        match self.thermal_status {
            None => "unknown",
            Some(0) => "cool",
            Some(1) => "warm",
            Some(2) => "hot",
            Some(3) => "very hot (slowing down)",
            Some(_) => "too hot",
        }
    }

    pub fn summary(&self) -> String {
        let mut s = self.status_words().to_string();
        if let Some(c) = self.battery_c {
            s.push_str(&format!(", battery {c:.0} °C"));
        }
        s
    }
}

/// Why the app last ended, from Android (11 and newer).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExitInfo {
    /// Android's ApplicationExitInfo reason; -1 when not known.
    pub reason: i32,
    pub status: i32,
    pub timestamp_ms: u64,
    pub pss_kb: u64,
    pub rss_kb: u64,
    pub importance: i32,
    pub description: String,
}

impl Default for ExitInfo {
    fn default() -> Self {
        Self {
            reason: -1,
            status: 0,
            timestamp_ms: 0,
            pss_kb: 0,
            rss_kb: 0,
            importance: 0,
            description: String::new(),
        }
    }
}

/// What ended the app, in the speed test's terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitKind {
    /// Out of memory, or not known (treated as memory, so it never loops).
    Memory,
    Crash,
    /// The person closed it.
    Closed,
}

impl ExitInfo {
    pub fn kind(&self) -> ExitKind {
        // ApplicationExitInfo.REASON_*: 1 exit self, 2 signaled, 3 low
        // memory, 4 crash, 5 native crash, 6 not responding, 9 excessive
        // resource use, 10 user requested, 11 user stopped, 13 other.
        match self.reason {
            4..=6 => ExitKind::Crash,
            10 | 11 => ExitKind::Closed,
            13 if self.description.to_lowercase().contains("remove task") => ExitKind::Closed,
            _ => ExitKind::Memory,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadStatus {
    pub id: String,
    /// none, starting, checking, downloading, verifying, done, failed, cancelled
    pub state: String,
    pub done: u64,
    pub total: u64,
    pub error: Option<String>,
}

impl DownloadStatus {
    pub fn is_finished(&self) -> bool {
        matches!(
            self.state.as_str(),
            "done" | "failed" | "cancelled" | "none"
        )
    }
}

/// Where a model download goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadDest {
    /// A file in the app's own storage.
    App(std::path::PathBuf),
    /// A file called `name` in the folder the person picked.
    Folder { tree: String, name: String },
}

pub trait Platform: Send + Sync {
    fn device(&self) -> Result<DeviceReport, String>;
    fn heat(&self) -> Heat;
    fn copy(&self, text: &str) -> Result<(), String>;
    fn keep_screen_on(&self, on: bool);
    /// Why the app last ended (default: not known).
    fn last_exit(&self) -> ExitInfo {
        ExitInfo::default()
    }
    /// Starts (or joins) a download of `file` to `dest`. The file gets its
    /// name only after its SHA-256 matched.
    fn download_start(
        &self,
        file: &ModelFile,
        dest: &DownloadDest,
    ) -> Result<DownloadStatus, String>;
    fn download_status(&self, id: &str) -> Result<DownloadStatus, String>;
    fn download_cancel(&self, id: &str);
    /// Any other bridge command; returns its `ok` value.
    fn bridge(&self, command: &str, _args: Value) -> Result<Value, String> {
        Err(format!("{command} works on the phone only."))
    }
    /// Hands one RGB frame to video clip `handle` (see `FilmEncoder.kt`).
    fn encode_frame(&self, _handle: i32, _rgb: &[u8], _pts_us: i64) -> Result<(), String> {
        Err("The video encoder works on the phone only.".into())
    }
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn download_args(file: &ModelFile, dest: &DownloadDest) -> Value {
    let mut v = json!({
        "id": file.id,
        "url": file.url(),
        "bytes": file.bytes,
        "sha256": file.sha256,
    });
    match dest {
        DownloadDest::App(p) => v["dest"] = json!(p.to_string_lossy()),
        DownloadDest::Folder { tree, name } => {
            v["tree"] = json!(tree);
            v["name"] = json!(name);
        }
    }
    v
}

/// Reads `{"ok": …}` or `{"error": "…"}`.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn answer<T: serde::de::DeserializeOwned>(reply: &str) -> Result<T, String> {
    let v: Value = serde_json::from_str(reply).map_err(|e| format!("bad reply: {e}"))?;
    if let Some(e) = v.get("error").and_then(Value::as_str) {
        return Err(e.to_string());
    }
    serde_json::from_value(v.get("ok").cloned().unwrap_or(Value::Null))
        .map_err(|e| format!("bad reply: {e}"))
}

/// The platform this build runs on.
pub fn current() -> std::sync::Arc<dyn Platform> {
    #[cfg(target_os = "android")]
    {
        std::sync::Arc::new(android::AndroidPlatform)
    }
    #[cfg(not(target_os = "android"))]
    {
        std::sync::Arc::new(HostPlatform)
    }
}

// JNI needs two unsafe calls (the VM and app pointers from ndk-context).
#[cfg(target_os = "android")]
#[allow(unsafe_code)]
mod android {
    use super::*;
    use jni::objects::{JObject, JString};
    use jni::{JValue, JavaVM, jni_sig, jni_str};

    pub struct AndroidPlatform;

    /// Calls `StoryFilmApp.bridge(command, json)`.
    fn call(command: &str, args: &Value) -> Result<String, String> {
        let ctx = ndk_context::android_context();
        // SAFETY: android-activity stored the process's JavaVM and a global
        // reference to the Application (our StoryFilmApp) in ndk-context.
        // Both live as long as the process.
        let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) };
        let json = args.to_string();
        vm.attach_current_thread(|env| -> jni::errors::Result<String> {
            env.with_local_frame(16, |env| -> jni::errors::Result<String> {
                // SAFETY: a valid global reference (see above); JObject does
                // not delete it.
                let app = unsafe { JObject::from_raw(env, ctx.context().cast()) };
                let c = env.new_string(command)?;
                let j = env.new_string(&json)?;
                let reply = env.call_method(
                    &app,
                    jni_str!("bridge"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"),
                    &[JValue::Object(&c), JValue::Object(&j)],
                );
                if env.exception_check() {
                    env.exception_describe();
                    env.exception_clear();
                }
                let reply = env.cast_local::<JString>(reply?.l()?)?;
                reply.try_to_string(env)
            })
        })
        .map_err(|e| format!("Android call {command} failed: {e}"))
    }

    fn ask<T: serde::de::DeserializeOwned>(command: &str, args: Value) -> Result<T, String> {
        answer(&call(command, &args)?)
    }

    /// Calls `StoryFilmApp.encodeFrame(handle, rgb, ptsUs)`. The frame is
    /// lent to Java as a direct buffer: no copy.
    fn encode_frame(handle: i32, rgb: &[u8], pts_us: i64) -> Result<(), String> {
        let ctx = ndk_context::android_context();
        // SAFETY: as in `call`.
        let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) };
        let reply = vm.attach_current_thread(|env| -> jni::errors::Result<Option<String>> {
            env.with_local_frame(8, |env| -> jni::errors::Result<Option<String>> {
                // SAFETY: as in `call`.
                let app = unsafe { JObject::from_raw(env, ctx.context().cast()) };
                // SAFETY: `rgb` outlives this call, and Java only reads it
                // during the call (FilmEncoder uploads it to a texture and
                // keeps no reference).
                let buffer =
                    unsafe { env.new_direct_byte_buffer(rgb.as_ptr().cast_mut(), rgb.len())? };
                let reply = env.call_method(
                    &app,
                    jni_str!("encodeFrame"),
                    jni_sig!("(ILjava/nio/ByteBuffer;J)Ljava/lang/String;"),
                    &[
                        JValue::Int(handle),
                        JValue::Object(&buffer),
                        JValue::Long(pts_us),
                    ],
                );
                if env.exception_check() {
                    env.exception_describe();
                    env.exception_clear();
                }
                let reply = reply?.l()?;
                if reply.is_null() {
                    return Ok(None);
                }
                let reply = env.cast_local::<JString>(reply)?;
                reply.try_to_string(env).map(Some)
            })
        });
        match reply {
            Ok(None) => Ok(()),
            Ok(Some(error)) => Err(error),
            Err(e) => Err(format!("Android call encodeFrame failed: {e}")),
        }
    }

    impl Platform for AndroidPlatform {
        fn device(&self) -> Result<DeviceReport, String> {
            ask("device", json!({}))
        }
        fn heat(&self) -> Heat {
            ask("heat", json!({})).unwrap_or_else(|e| {
                log::warn!("heat: {e}");
                Heat::default()
            })
        }
        fn copy(&self, text: &str) -> Result<(), String> {
            ask::<bool>("copy", json!({ "text": text })).map(|_| ())
        }
        fn keep_screen_on(&self, on: bool) {
            if let Err(e) = ask::<bool>("keep_screen_on", json!({ "on": on })) {
                log::warn!("keep screen on: {e}");
            }
        }
        fn last_exit(&self) -> ExitInfo {
            ask("last_exit", json!({})).unwrap_or_else(|e| {
                log::warn!("last exit: {e}");
                ExitInfo::default()
            })
        }
        fn download_start(
            &self,
            file: &ModelFile,
            dest: &DownloadDest,
        ) -> Result<DownloadStatus, String> {
            ask("download_start", download_args(file, dest))
        }
        fn download_status(&self, id: &str) -> Result<DownloadStatus, String> {
            ask("download_status", json!({ "id": id }))
        }
        fn download_cancel(&self, id: &str) {
            let _ = ask::<DownloadStatus>("download_cancel", json!({ "id": id }));
        }
        fn bridge(&self, command: &str, args: Value) -> Result<Value, String> {
            ask(command, args)
        }
        fn encode_frame(&self, handle: i32, rgb: &[u8], pts_us: i64) -> Result<(), String> {
            encode_frame(handle, rgb, pts_us)
        }
    }
}

/// The build machine: reads what Linux tells, cannot download or copy.
pub struct HostPlatform;

/// A number from a /proc/meminfo line like "MemTotal: 16316412 kB".
fn meminfo_bytes(key: &str) -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|t| {
            t.lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        })
        .map_or(0, |kb| kb * 1024)
}

impl Platform for HostPlatform {
    fn device(&self) -> Result<DeviceReport, String> {
        Ok(DeviceReport {
            manufacturer: "build".into(),
            model: "machine".into(),
            hardware: std::env::consts::ARCH.into(),
            abis: vec![std::env::consts::ARCH.into()],
            ram_total_bytes: meminfo_bytes("MemTotal:"),
            ram_available_bytes: meminfo_bytes("MemAvailable:"),
            ..DeviceReport::default()
        })
    }
    fn heat(&self) -> Heat {
        Heat::default()
    }
    fn copy(&self, _text: &str) -> Result<(), String> {
        Err("Copy works on the phone only.".into())
    }
    fn keep_screen_on(&self, _on: bool) {}
    fn download_start(
        &self,
        file: &ModelFile,
        dest: &DownloadDest,
    ) -> Result<DownloadStatus, String> {
        // Tests put finished files in place themselves.
        let DownloadDest::App(dest) = dest else {
            return Err("Downloads work on the phone only.".into());
        };
        if dest.metadata().is_ok_and(|m| m.len() == file.bytes) {
            return Ok(DownloadStatus {
                id: file.id.into(),
                state: "done".into(),
                done: file.bytes,
                total: file.bytes,
                error: None,
            });
        }
        Err("Downloads work on the phone only.".into())
    }
    fn download_status(&self, id: &str) -> Result<DownloadStatus, String> {
        Ok(DownloadStatus {
            id: id.into(),
            state: "none".into(),
            ..DownloadStatus::default()
        })
    }
    fn download_cancel(&self, _id: &str) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_bridge_replies() {
        let d: DeviceReport = answer(
            r#"{"ok":{"manufacturer":"samsung","model":"SM-A155F","soc_manufacturer":"Mediatek","soc_model":"MT6789","ram_total_bytes":7700000000,"extra":1}}"#,
        )
        .unwrap();
        assert_eq!(d.phone_name(), "Samsung SM-A155F");
        assert_eq!(d.chip_name(), "Mediatek MT6789");
        assert_eq!(d.ram_total_bytes, 7_700_000_000);
        let e = answer::<DeviceReport>(r#"{"error":"No internet connection."}"#).unwrap_err();
        assert_eq!(e, "No internet connection.");
    }

    #[test]
    fn names_without_repeating_the_maker() {
        let d = DeviceReport {
            manufacturer: "Xiaomi".into(),
            model: "Xiaomi 14".into(),
            hardware: "mt6897".into(),
            ..DeviceReport::default()
        };
        assert_eq!(d.phone_name(), "Xiaomi 14");
        assert_eq!(d.chip_name(), "mt6897");
    }
}
