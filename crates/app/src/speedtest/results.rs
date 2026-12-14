//! What the speed test found. Saved after every model, so closing the app
//! loses at most the model that was running.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::measure::CpuInfo;
use super::plan::gb;
use crate::platform::{DeviceReport, Heat};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Results {
    pub app_version: String,
    pub started_unix: u64,
    pub device: Option<DeviceReport>,
    pub cpu: CpuInfo,
    pub threads: u32,
    pub llm_engine: String,
    pub image_engine: String,
    pub downloads: Vec<DownloadResult>,
    pub directors: Vec<DirectorResult>,
    pub pictures: Vec<PictureResult>,
    pub heat_start: Option<Heat>,
    pub heat_end: Option<Heat>,
    pub finished: bool,
    /// The model being tested now. Still set on the next start means the
    /// app was closed (or killed) during that model.
    pub current: Option<Running>,
    /// How often each model was interrupted by the app closing.
    pub interruptions: BTreeMap<String, u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Running {
    pub id: String,
    pub started_ms: u64,
    // Live progress: shown while the model runs, copied with the results,
    // and kept on the phone so a crash still says where it was.
    pub name: String,
    /// What it is doing, e.g. "director: writing the answer".
    pub step: String,
    pub step_started_ms: u64,
    /// How far the step got, in `unit`s ("tokens", "steps", "tensors").
    /// `total` is 0 when unknown.
    pub done: u64,
    pub total: u64,
    pub unit: String,
    /// `unit`s per second during this step; 0 until measured.
    pub speed: f64,
    pub last_progress_ms: u64,
}

impl Running {
    /// Plain lines about the running model, as of `now_ms`.
    pub fn lines(&self, now_ms: u64) -> Vec<String> {
        let ago = |ms: u64| duration(now_ms.saturating_sub(ms) as f64 / 1000.0);
        let mut l = vec![format!(
            "Now testing: {} · {} so far",
            if self.name.is_empty() {
                &self.id
            } else {
                &self.name
            },
            ago(self.started_ms)
        )];
        if !self.step.is_empty() {
            l.push(format!(
                "Step: {} · for {}",
                self.step,
                ago(self.step_started_ms)
            ));
        }
        if let Some(p) = self.progress_words() {
            l.push(format!("Progress: {p}"));
        }
        if self.last_progress_ms > 0 {
            l.push(format!("Last progress: {} ago", ago(self.last_progress_ms)));
        }
        l
    }

    /// "412 tokens · 7.9 tokens/s", "step 3 of 4 · 14.2 s per step".
    pub fn progress_words(&self) -> Option<String> {
        if self.unit.is_empty() || (self.done == 0 && self.total == 0) {
            return None;
        }
        let amount = match (self.unit.as_str(), self.total) {
            ("steps", 0) => format!("step {}", self.done),
            ("steps", t) => format!("step {} of {t}", self.done),
            (u, 0) => format!("{} {u}", self.done),
            (u, t) => format!("{} of {t} {u}", self.done),
        };
        let rate = match self.unit.as_str() {
            _ if self.speed <= 0.0 => String::new(),
            "steps" => format!(" · {:.1} s per step", 1.0 / self.speed),
            u => format!(" · {:.1} {u}/s", self.speed),
        };
        Some(amount + &rate)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadResult {
    pub id: String,
    pub bytes: u64,
    pub seconds: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StepTime {
    pub step: String,
    pub ms: u64,
    pub tries: u32,
    /// The step gave up (for example, wrong answers every try).
    pub failed: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CallResult {
    pub role: String,
    pub prompt_tokens: i32,
    pub answer_tokens: i32,
    pub read_tps: f64,
    pub write_tps: f64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DirectorResult {
    pub id: String,
    pub name: String,
    pub ok: bool,
    pub error: Option<String>,
    pub load_ms: u64,
    pub total_ms: u64,
    pub steps: Vec<StepTime>,
    pub calls: Vec<CallResult>,
    pub shots: u32,
    pub peak_memory: u64,
    pub heat_before: Heat,
    pub heat_after: Heat,
    /// The bible and shot script in readable form, for the screen.
    pub script_text: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PictureShot {
    pub shot: u32,
    pub prompt: String,
    pub first_step_ms: u64,
    pub total_ms: u64,
    pub steps: u32,
    /// File name in the speed test folder (raw RGB, see media::Image).
    pub file: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PictureResult {
    pub id: String,
    pub name: String,
    pub ok: bool,
    pub error: Option<String>,
    /// Which director's shot script the prompts came from ("" = built-in).
    pub script_from: String,
    pub width: u32,
    pub height: u32,
    pub shots: Vec<PictureShot>,
    pub peak_memory: u64,
    pub heat_before: Heat,
    pub heat_after: Heat,
}

impl Results {
    pub fn load(path: &Path) -> Option<Self> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    /// Writes to a temporary file first, so a crash never leaves half a file.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default())?;
        std::fs::rename(tmp, path)
    }

    pub fn has_director(&self, id: &str) -> bool {
        self.directors.iter().any(|d| d.id == id)
    }

    pub fn has_picture(&self, id: &str) -> bool {
        self.pictures.iter().any(|p| p.id == id)
    }

    /// The text behind the Copy button.
    pub fn report(&self) -> String {
        self.report_at(now_ms())
    }

    /// The report as of `now_ms` (for the "so far" and "ago" times).
    pub fn report_at(&self, now_ms: u64) -> String {
        let mut r = String::new();
        let line = |r: &mut String, s: String| {
            r.push_str(&s);
            r.push('\n');
        };
        line(
            &mut r,
            format!(
                "StoryFilm speed test · app {} · {}",
                self.app_version,
                date(self.started_unix)
            ),
        );
        if let Some(d) = &self.device {
            line(
                &mut r,
                format!(
                    "Phone: {} · chip {} · Android {} (API {})",
                    d.phone_name(),
                    d.chip_name(),
                    d.android_release,
                    d.android_sdk
                ),
            );
            line(
                &mut r,
                format!(
                    "RAM {} ({} free at start) · storage {} free of {}",
                    gb(d.ram_total_bytes),
                    gb(d.ram_available_bytes),
                    gb(d.storage_free_bytes),
                    gb(d.storage_total_bytes)
                ),
            );
            line(
                &mut r,
                format!(
                    "Board {} · hardware {} · {}",
                    d.board,
                    d.hardware,
                    d.abis.join(",")
                ),
            );
        }
        let yes = |b: bool| if b { "yes" } else { "no" };
        line(
            &mut r,
            format!(
                "CPU: {} · dotprod {} · fp16 {} · i8mm {} · sve {} · AI threads {}",
                self.cpu.clusters(),
                yes(self.cpu.dotprod),
                yes(self.cpu.fp16),
                yes(self.cpu.i8mm),
                yes(self.cpu.sve),
                self.threads
            ),
        );
        line(
            &mut r,
            format!("Engines: {} / {}", self.llm_engine, self.image_engine),
        );
        if let Some(h) = &self.heat_start {
            line(&mut r, format!("Heat at start: {}", h.summary()));
        }

        if !self.downloads.is_empty() {
            let bytes: u64 = self.downloads.iter().map(|d| d.bytes).sum();
            let secs: f64 = self.downloads.iter().map(|d| d.seconds).sum();
            line(
                &mut r,
                format!(
                    "Downloaded {} in {} ({:.1} MB/s)",
                    gb(bytes),
                    duration(secs),
                    bytes as f64 / 1e6 / secs.max(0.1)
                ),
            );
        }

        if let Some(run) = &self.current {
            r.push('\n');
            for l in run.lines(now_ms) {
                line(&mut r, l);
            }
        }

        r.push_str("\nDirector models (Malayalam sample story):\n");
        if self.directors.is_empty() {
            r.push_str("- none tested\n");
        }
        for d in &self.directors {
            if d.ok {
                let tries: u32 = d.steps.iter().map(|s| s.tries.saturating_sub(1)).sum();
                line(
                    &mut r,
                    format!(
                        "- {}: OK, {} shots, {} retries. Load {}. Total {}. Peak memory {}. Heat {} → {}.",
                        d.name,
                        d.shots,
                        tries,
                        duration(d.load_ms as f64 / 1000.0),
                        duration(d.total_ms as f64 / 1000.0),
                        gb(d.peak_memory),
                        d.heat_before.status_words(),
                        d.heat_after.summary()
                    ),
                );
            } else {
                line(
                    &mut r,
                    match d.error.as_deref().unwrap_or("failed: unknown") {
                        e if e.starts_with("failed:") => format!("- {}: {e}", d.name),
                        e => format!(
                            "- {}: failed after {}: {e}",
                            d.name,
                            duration(d.total_ms as f64 / 1000.0)
                        ),
                    },
                );
            }
            if !d.steps.is_empty() {
                let steps: Vec<String> = d
                    .steps
                    .iter()
                    .map(|s| {
                        let note = match (s.tries, s.failed) {
                            (0 | 1, false) => String::new(),
                            (0 | 1, true) => " (failed)".into(),
                            (n, false) => format!(" ({n} tries)"),
                            (n, true) => format!(" ({n} tries, failed)"),
                        };
                        format!("{} {}{note}", s.step, duration(s.ms as f64 / 1000.0))
                    })
                    .collect();
                line(&mut r, format!("    Steps: {}", steps.join(", ")));
            }
            for c in &d.calls {
                line(
                    &mut r,
                    format!(
                        "    {}: {} tokens in ({:.0}/s), {} out ({:.1}/s)",
                        c.role, c.prompt_tokens, c.read_tps, c.answer_tokens, c.write_tps
                    ),
                );
            }
        }

        r.push_str("\nPicture models:\n");
        if self.pictures.is_empty() {
            r.push_str("- none tested\n");
        }
        for p in &self.pictures {
            let head = format!("- {} ({}×{})", p.name, p.width, p.height);
            if p.shots.is_empty() {
                line(
                    &mut r,
                    match p.error.as_deref().unwrap_or("failed: unknown") {
                        e if e.starts_with("failed:") => format!("{head}: {e}"),
                        e => format!("{head}: failed: {e}"),
                    },
                );
                continue;
            }
            let first = &p.shots[0];
            let rest: Vec<&PictureShot> = p.shots.iter().skip(1).collect();
            let each = if rest.is_empty() {
                first.total_ms
            } else {
                rest.iter().map(|s| s.total_ms).sum::<u64>() / rest.len() as u64
            };
            let per_step = rest
                .iter()
                .chain(std::iter::once(&first))
                .filter(|s| s.steps > 0)
                .map(|s| (s.total_ms - s.first_step_ms) as f64 / f64::from(s.steps.max(2) - 1))
                .next()
                .unwrap_or(0.0);
            line(
                &mut r,
                format!(
                    "{head}: {} pictures. First {} (with loading), then {} each, about {:.1} s per step ({} steps). Peak memory {}. Heat {} → {}.{}",
                    p.shots.len(),
                    duration(first.total_ms as f64 / 1000.0),
                    duration(each as f64 / 1000.0),
                    per_step / 1000.0,
                    first.steps,
                    gb(p.peak_memory),
                    p.heat_before.status_words(),
                    p.heat_after.summary(),
                    match &p.error {
                        Some(e) => format!(" Then failed: {e}"),
                        None => String::new(),
                    }
                ),
            );
        }
        if let Some(h) = &self.heat_end {
            line(&mut r, format!("\nHeat at end: {}", h.summary()));
        }
        if !self.finished {
            r.push_str("(Not finished yet.)\n");
        }
        r
    }
}

/// Milliseconds since 1970, from the phone's clock.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// "3 min 12 s".
pub fn duration(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    match s {
        0..60 => format!("{:.1} s", secs.max(0.0)),
        60..3600 => format!("{} min {} s", s / 60, s % 60),
        _ => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
}

/// "2026-12-14 10:05 UTC" from Unix seconds.
pub fn date(unix: u64) -> String {
    let days = (unix / 86_400) as i64;
    let (h, m) = ((unix % 86_400) / 3600, (unix % 3600) / 60);
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(mo <= 2);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02} UTC")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_durations() {
        assert_eq!(date(0), "1970-01-01 00:00 UTC");
        assert_eq!(date(1_797_242_700), "2026-12-14 10:05 UTC");
        assert_eq!(duration(4.25), "4.2 s");
        assert_eq!(duration(192.0), "3 min 12 s");
        assert_eq!(duration(3900.0), "1 h 5 min");
    }

    #[test]
    fn report_reads_well_and_round_trips() {
        let mut r = Results {
            app_version: "0.1.0".into(),
            threads: 4,
            ..Results::default()
        };
        r.directors.push(DirectorResult {
            id: "gemma4_e2b".into(),
            name: "Gemma 4 E2B (director)".into(),
            ok: true,
            shots: 7,
            load_ms: 4100,
            total_ms: 192_000,
            peak_memory: 3_400_000_000,
            calls: vec![CallResult {
                role: "director".into(),
                prompt_tokens: 2400,
                answer_tokens: 900,
                read_tps: 120.0,
                write_tps: 9.5,
            }],
            ..DirectorResult::default()
        });
        r.pictures.push(PictureResult {
            id: "flux2_klein_4b".into(),
            name: "FLUX.2 klein 4B (pictures)".into(),
            width: 768,
            height: 448,
            shots: vec![
                PictureShot {
                    total_ms: 95_000,
                    first_step_ms: 40_000,
                    steps: 4,
                    ..Default::default()
                },
                PictureShot {
                    total_ms: 60_000,
                    first_step_ms: 18_000,
                    steps: 4,
                    ..Default::default()
                },
            ],
            ..PictureResult::default()
        });
        let text = r.report();
        assert!(
            text.contains("Gemma 4 E2B (director): OK, 7 shots"),
            "{text}"
        );
        assert!(
            text.contains("director: 2400 tokens in (120/s), 900 out (9.5/s)"),
            "{text}"
        );
        assert!(
            text.contains(
                "First 1 min 35 s (with loading), then 1 min 0 s each, about 14.0 s per step"
            ),
            "{text}"
        );

        let path = std::env::temp_dir().join(format!("sf-results-{}.json", std::process::id()));
        r.save(&path).unwrap();
        let back = Results::load(&path).unwrap();
        assert_eq!(back.report(), text);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn running_model_is_in_the_copy() {
        let mut r = Results::default();
        r.directors.push(DirectorResult {
            name: "Qwen3 4B (director)".into(),
            ok: true,
            steps: vec![
                StepTime {
                    step: "reader".into(),
                    ms: 62_000,
                    tries: 1,
                    failed: false,
                },
                StepTime {
                    step: "director".into(),
                    ms: 130_000,
                    tries: 2,
                    failed: false,
                },
                StepTime {
                    step: "story keeper".into(),
                    ms: 5_000,
                    tries: 3,
                    failed: true,
                },
            ],
            ..DirectorResult::default()
        });
        r.current = Some(Running {
            id: "flux2_klein_4b".into(),
            name: "FLUX.2 klein 4B (pictures)".into(),
            started_ms: 1_000_000,
            step: "picture 2 of 3: painting".into(),
            step_started_ms: 1_300_000,
            done: 3,
            total: 4,
            unit: "steps".into(),
            speed: 1.0 / 14.2,
            last_progress_ms: 1_340_000,
        });
        let text = r.report_at(1_343_000);
        for want in [
            "Now testing: FLUX.2 klein 4B (pictures) · 5 min 43 s so far",
            "Step: picture 2 of 3: painting · for 43.0 s",
            "Progress: step 3 of 4 · 14.2 s per step",
            "Last progress: 3.0 s ago",
            "Steps: reader 1 min 2 s, director 2 min 10 s (2 tries), story keeper 5.0 s (3 tries, failed)",
        ] {
            assert!(text.contains(want), "missing {want:?} in:\n{text}");
        }
        // Writing tokens reads as a speed.
        let run = Running {
            done: 412,
            unit: "tokens".into(),
            speed: 7.9,
            ..Running::default()
        };
        assert_eq!(
            run.progress_words().as_deref(),
            Some("412 tokens · 7.9 tokens/s")
        );
    }
}
