//! A project is one chapter on its way to becoming one film. It remembers
//! which steps are finished, so a stopped job can carry on later.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::Language;

/// Version 1 films are at most this long.
pub const MAX_FILM_MS: u32 = 60_000;
/// Seed for new projects.
pub const DEFAULT_SEED: u64 = 20_261_213;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    /// Folder-safe id, like `p0001`.
    pub id: String,
    pub title: String,
    pub language: Language,
    pub source: Source,
    pub video: VideoSettings,
    /// Random seed for the image model and renderer. Same seed, same
    /// script and same packs give the same film, so bugs can be repeated.
    pub seed: u64,
    pub progress: Progress,
}

impl Project {
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        language: Language,
        source: Source,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            language,
            source,
            video: VideoSettings::HD_720,
            seed: DEFAULT_SEED,
            progress: Progress::default(),
        }
    }

    pub fn is_finished(&self) -> bool {
        self.progress.is_done(Step::JoinVideo)
    }
}

/// Where the chapter comes from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "snake_case")]
pub enum Source {
    /// Text typed or pasted by the user.
    PastedText { text: String },
    /// A PDF file the user picked, by its stored name.
    Pdf { file: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VideoSettings {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

impl VideoSettings {
    /// Version 1 output: 1280 × 720 at 30 frames a second.
    pub const HD_720: VideoSettings = VideoSettings {
        width: 1280,
        height: 720,
        fps: 30,
    };

    /// How many frames a clip of `ms` milliseconds has (rounded up).
    pub fn frames_for(&self, ms: u32) -> u32 {
        (u64::from(ms) * u64::from(self.fps)).div_ceil(1000) as u32
    }
}

/// The steps of a film job, in the order they run.
///
/// Voice comes before pictures: shot lengths follow the narration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    ProbeDevice,
    ExtractText,
    ReadScenes,
    BuildStoryBible,
    DirectShots,
    Narrate,
    PaintImages,
    EstimateDepth,
    RenderClips,
    JoinVideo,
}

impl Step {
    pub const ALL: [Step; 10] = [
        Step::ProbeDevice,
        Step::ExtractText,
        Step::ReadScenes,
        Step::BuildStoryBible,
        Step::DirectShots,
        Step::Narrate,
        Step::PaintImages,
        Step::EstimateDepth,
        Step::RenderClips,
        Step::JoinVideo,
    ];

    /// A short name for the screen.
    pub fn label(self) -> &'static str {
        match self {
            Step::ProbeDevice => "Check phone",
            Step::ExtractText => "Read text",
            Step::ReadScenes => "Find scenes",
            Step::BuildStoryBible => "Story bible",
            Step::DirectShots => "Direct shots",
            Step::Narrate => "Narrate",
            Step::PaintImages => "Paint pictures",
            Step::EstimateDepth => "Add depth",
            Step::RenderClips => "Render clips",
            Step::JoinVideo => "Join film",
        }
    }

    /// True for steps that work shot by shot and save after each shot.
    pub fn is_per_shot(self) -> bool {
        matches!(
            self,
            Step::Narrate | Step::PaintImages | Step::EstimateDepth | Step::RenderClips
        )
    }
}

/// What is finished. Saved after every step, and after every shot inside
/// per-shot steps.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Progress {
    done: BTreeSet<Step>,
    shots_done: BTreeMap<Step, BTreeSet<u32>>,
}

impl Progress {
    pub fn is_done(&self, step: Step) -> bool {
        self.done.contains(&step)
    }

    pub fn mark_done(&mut self, step: Step) {
        self.done.insert(step);
        self.shots_done.remove(&step);
    }

    pub fn is_shot_done(&self, step: Step, shot: u32) -> bool {
        self.is_done(step)
            || self
                .shots_done
                .get(&step)
                .is_some_and(|s| s.contains(&shot))
    }

    pub fn mark_shot_done(&mut self, step: Step, shot: u32) {
        self.shots_done.entry(step).or_default().insert(shot);
    }

    pub fn shots_done(&self, step: Step) -> usize {
        self.shots_done.get(&step).map_or(0, BTreeSet::len)
    }

    /// Steps finished, in run order.
    pub fn done_steps(&self) -> impl Iterator<Item = Step> + '_ {
        Step::ALL.into_iter().filter(|s| self.done.contains(s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_up() {
        let v = VideoSettings::HD_720;
        assert_eq!(v.frames_for(1000), 30);
        assert_eq!(v.frames_for(1001), 31);
        assert_eq!(v.frames_for(0), 0);
    }

    #[test]
    fn progress_survives_json() {
        let mut p = Project::new(
            "p1",
            "Kite",
            Language::Hindi,
            Source::PastedText { text: "x".into() },
        );
        p.progress.mark_done(Step::ExtractText);
        p.progress.mark_shot_done(Step::PaintImages, 2);
        let json = serde_json::to_string(&p).unwrap();
        let back: Project = serde_json::from_str(&json).unwrap();
        assert_eq!(p, back);
        assert!(back.progress.is_shot_done(Step::PaintImages, 2));
        assert!(!back.progress.is_shot_done(Step::PaintImages, 3));
        assert_eq!(
            back.progress.done_steps().collect::<Vec<_>>(),
            vec![Step::ExtractText]
        );
    }

    #[test]
    fn finishing_a_step_covers_all_its_shots() {
        let mut p = Progress::default();
        p.mark_shot_done(Step::Narrate, 1);
        p.mark_done(Step::Narrate);
        assert!(p.is_shot_done(Step::Narrate, 7));
        assert_eq!(p.shots_done(Step::Narrate), 0);
    }
}
