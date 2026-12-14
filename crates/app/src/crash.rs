//! Crash reports the owner can read on the phone. The Kotlin launcher
//! (`android/.../CrashReport.kt`) shows this file, with a Copy button, the
//! next time the app opens.

use std::path::Path;

/// Same name as `CrashReport.FILE_NAME` in Kotlin.
pub const FILE_NAME: &str = "crash-report.txt";

/// Builds the report text.
pub fn report(title: &str, details: &str) -> String {
    format!(
        "{title}\n\nApp: storyfilm {} (Rust)\n\n{details}\n",
        env!("CARGO_PKG_VERSION")
    )
}

/// Writes the report into `files_dir`. Never panics: this runs inside the
/// panic hook, where a second panic would hide the first.
pub fn save(files_dir: &Path, title: &str, details: &str) {
    let _ = std::fs::create_dir_all(files_dir);
    let _ = std::fs::write(files_dir.join(FILE_NAME), report(title, details));
}

/// Text for a Rust panic: where it happened, the message and a backtrace.
pub fn panic_details(info: &std::panic::PanicHookInfo<'_>) -> String {
    let thread = std::thread::current();
    let backtrace = std::backtrace::Backtrace::force_capture();
    format!(
        "Thread: {}\n{info}\n\nBacktrace:\n{backtrace}",
        thread.name().unwrap_or("unnamed")
    )
}

/// Saves a report for every panic, then runs the previous hook.
pub fn install_panic_hook(files_dir: std::path::PathBuf) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        save(
            &files_dir,
            "StoryFilm crashed (Rust panic)",
            &panic_details(info),
        );
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panic_writes_a_report() {
        let dir = std::env::temp_dir().join(format!("storyfilm-crash-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        install_panic_hook(dir.clone());
        let result = std::thread::Builder::new()
            .name("worker".into())
            .spawn(|| panic!("test boom 42"))
            .unwrap()
            .join();
        let _ = std::panic::take_hook();
        assert!(result.is_err());
        let text = std::fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert!(text.starts_with("StoryFilm crashed (Rust panic)"), "{text}");
        assert!(
            text.contains("test boom 42") && text.contains("worker"),
            "{text}"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
