//! A film from pictures the person picked (stage 2): no AI models. The
//! pictures and a shot script go into a new project with the earlier steps
//! already done, so the normal film job renders and joins it, with the same
//! saving and resuming as a full film.

use storyfilm_domain::{
    CameraMove, Focus, Framing, Language, Line, MAX_FILM_MS, Project, Shot, ShotCamera, ShotScript,
    Source, Step, TimeOfDay, VideoSettings, Weather, shotscript,
};

use crate::job::{Timing, keys};
use crate::media::{Audio, DepthMap, Image};
use crate::ports::{PortError, ProjectStore};

/// Fewest and most pictures in a picture film.
pub const MIN_PICTURES: usize = 1;
pub const MAX_PICTURES: usize = 12;

/// Steps a picture film does not need: they count as done.
const SKIPPED: [Step; 8] = [
    Step::ProbeDevice,
    Step::ExtractText,
    Step::ReadScenes,
    Step::BuildStoryBible,
    Step::DirectShots,
    Step::Narrate,
    Step::PaintImages,
    Step::EstimateDepth,
];

/// Sample rate of the (silent) sound until narration comes in stage 3.
const SILENT_RATE: u32 = 8_000;

/// What the person chose for one picture.
#[derive(Clone, Debug, PartialEq)]
pub struct PictureShot {
    pub camera: CameraMove,
    pub weather: Weather,
    pub time: TimeOfDay,
    /// How long the shot lasts, in milliseconds.
    pub ms: u32,
    /// Caption under the picture; empty for none.
    pub caption: String,
    /// Faces to keep in view, if any were found.
    pub focus: Option<Focus>,
}

/// The set name used in picture films (there is no story bible).
pub const PICTURE_SET: &str = "picture";

/// A shot script for `shots`, one shot per picture, in order.
pub fn script(language: Language, shots: &[PictureShot]) -> ShotScript {
    ShotScript {
        version: shotscript::SHOT_SCRIPT_VERSION,
        shots: shots
            .iter()
            .enumerate()
            .map(|(i, p)| Shot {
                shot: i as u32 + 1,
                scene: i as u32 + 1,
                set: PICTURE_SET.into(),
                time: p.time,
                weather: p.weather,
                cast: Vec::new(),
                camera: ShotCamera {
                    movement: p.camera,
                    framing: Framing::Wide,
                    focus: p.focus,
                },
                duration_ms: Some(p.ms),
                line: Some(Line {
                    speaker: storyfilm_domain::NARRATOR.into(),
                    lang: language,
                    text: p.caption.trim().to_string(),
                }),
            })
            .collect(),
    }
}

/// Saves a new project `id` (replacing an old one) from `pictures`, one per
/// shot of `script`. Run the film job on it next.
pub fn prepare(
    store: &mut dyn ProjectStore,
    id: &str,
    title: &str,
    language: Language,
    video: VideoSettings,
    script: &ShotScript,
    pictures: &[Image],
) -> Result<Project, PortError> {
    if !(MIN_PICTURES..=MAX_PICTURES).contains(&pictures.len()) {
        return Err(PortError::new(format!(
            "pick {MIN_PICTURES} to {MAX_PICTURES} pictures"
        )));
    }
    if script.shots.len() != pictures.len() {
        return Err(PortError::new(
            "the shot script needs one shot for each picture",
        ));
    }
    if script.version != shotscript::SHOT_SCRIPT_VERSION
        || script
            .shots
            .iter()
            .enumerate()
            .any(|(i, s)| s.shot != i as u32 + 1)
    {
        return Err(PortError::new("the shot script is not valid"));
    }
    if let Some(p) = pictures
        .iter()
        .find(|p| p.width == 0 || p.height == 0 || p.rgb.len() != (p.width * p.height * 3) as usize)
    {
        return Err(PortError::new(format!(
            "a picture is damaged ({}×{})",
            p.width, p.height
        )));
    }
    let min = (shotscript::MIN_SHOT_SECONDS * 1000.0) as u32;
    let max = (shotscript::MAX_SHOT_SECONDS * 1000.0) as u32;
    if script
        .shots
        .iter()
        .any(|s| !(min..=max).contains(&s.script_ms()))
    {
        return Err(PortError::new(format!(
            "each picture needs {} to {} seconds",
            shotscript::MIN_SHOT_SECONDS,
            shotscript::MAX_SHOT_SECONDS
        )));
    }
    // No narration yet: each shot is exactly as long as the script says.
    let shot_ms: Vec<u32> = script.shots.iter().map(Shot::script_ms).collect();
    let total: u32 = shot_ms.iter().sum();
    if total > MAX_FILM_MS {
        return Err(PortError::new(format!(
            "the film would be {:.1} s; at most {} s",
            f64::from(total) / 1000.0,
            MAX_FILM_MS / 1000
        )));
    }

    store.delete_project(id)?;
    let captions: Vec<&str> = script
        .shots
        .iter()
        .filter_map(|s| s.line.as_ref().map(|l| l.text.as_str()))
        .filter(|t| !t.is_empty())
        .collect();
    let mut project = Project::new(
        id,
        title,
        language,
        Source::PastedText {
            text: captions.join("\n"),
        },
    );
    project.video = video;
    store.save_project(&project)?;

    let timing = Timing {
        shot_ms: shot_ms.clone(),
    };
    let timing = serde_json::to_vec(&timing).expect("plain data always serializes");
    store.put(id, keys::SHOT_SCRIPT, script.to_json_pretty().as_bytes())?;
    store.put(id, keys::TIMING, &timing)?;
    // The renderer does not use depth yet: a flat map is enough.
    let flat = DepthMap {
        width: 1,
        height: 1,
        depth: vec![128],
    };
    for ((shot, picture), ms) in script.shots.iter().zip(pictures).zip(&shot_ms) {
        store.put(id, &keys::image(shot.shot), &picture.to_bytes())?;
        store.put(id, &keys::depth(shot.shot), &flat.to_bytes())?;
        store.put(
            id,
            &keys::audio(shot.shot),
            &Audio::silence(SILENT_RATE, *ms).to_bytes(),
        )?;
    }
    for step in SKIPPED {
        project.progress.mark_done(step);
    }
    store.save_project(&project)?;
    Ok(project)
}
