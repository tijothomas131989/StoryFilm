//! The fake film workflow the first screen runs. No Slint here, so it can
//! be tested on the build server.

use std::path::Path;

use storyfilm_adapter_fake::{FakeOptions, FakeWorld, contact_sheet, fake_ports, samples};
use storyfilm_adapter_fs::FileStore;
use storyfilm_application::job::{FilmSummary, keys};
use storyfilm_application::media::Image;
use storyfilm_application::{
    JobError, JobEvent, JobOutcome, PortError, ProjectStore, StopSignal, run_job,
};
use storyfilm_domain::{Language, Project, Source, VideoSettings};

/// One sample project per language, like `sample_ml`.
pub fn project_id(language: Language) -> String {
    format!("sample_{}", language.code())
}

/// Loads the sample project, creating it first if needed.
pub fn ensure_project(
    store: &mut FileStore,
    language: Language,
    video: VideoSettings,
) -> Result<Project, PortError> {
    let id = project_id(language);
    if let Some(p) = store.load_project(&id)? {
        return Ok(p);
    }
    let mut p = Project::new(
        id,
        samples::title(language),
        language,
        Source::PastedText {
            text: samples::chapter(language).into(),
        },
    );
    p.video = video;
    store.save_project(&p)?;
    Ok(p)
}

/// Runs (or resumes) the sample film with fake adapters.
pub fn run_sample(
    root: &Path,
    language: Language,
    video: VideoSettings,
    stop: &StopSignal,
    on_event: &mut dyn FnMut(JobEvent),
) -> Result<JobOutcome, JobError> {
    let to_job = |e: PortError| JobError::Port {
        step: storyfilm_domain::Step::ProbeDevice,
        source: e,
    };
    let mut store = FileStore::open(root).map_err(to_job)?;
    ensure_project(&mut store, language, video).map_err(to_job)?;
    let mut ports = fake_ports(&FakeWorld::new(), FakeOptions::default());
    run_job(
        &project_id(language),
        &mut ports,
        &mut store,
        stop,
        on_event,
    )
}

/// The storyboard of a finished sample film, if there is one.
pub fn storyboard(root: &Path, language: Language) -> Option<Image> {
    let store = FileStore::open(root).ok()?;
    let id = project_id(language);
    let summary: FilmSummary =
        serde_json::from_slice(&store.get(&id, keys::FILM_SUMMARY).ok()??).ok()?;
    contact_sheet(&store.get(&id, &summary.file).ok()??)
}

/// Deletes the sample project so the next run starts from the beginning.
pub fn reset(root: &Path, language: Language) -> Result<(), PortError> {
    FileStore::open(root)?.delete_project(&project_id(language))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_runs_stops_resumes_and_resets() {
        let root = std::env::temp_dir().join(format!("storyfilm-app-demo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let video = VideoSettings {
            width: 48,
            height: 27,
            fps: 5,
        };
        let stop = StopSignal::new();
        stop.request();
        let first = run_sample(&root, Language::Hindi, video, &stop, &mut |_| {}).unwrap();
        assert!(matches!(first, JobOutcome::Stopped { .. }));
        assert!(storyboard(&root, Language::Hindi).is_none());

        stop.reset();
        let done = run_sample(&root, Language::Hindi, video, &stop, &mut |_| {}).unwrap();
        assert!(matches!(done, JobOutcome::Finished(_)));
        let sheet = storyboard(&root, Language::Hindi).unwrap();
        assert_eq!((sheet.width, sheet.height), (496, 192));

        reset(&root, Language::Hindi).unwrap();
        assert!(storyboard(&root, Language::Hindi).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
