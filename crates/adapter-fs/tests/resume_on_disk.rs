//! Stop a job, "restart the app" (open the folder again with new
//! adapters), and finish it: progress must survive on disk.

use storyfilm_adapter_fake::{FakeOptions, FakeWorld, fake_ports, samples};
use storyfilm_adapter_fs::FileStore;
use storyfilm_application::{JobEvent, JobOutcome, ProjectStore, StopSignal, run_job};
use storyfilm_domain::{Language, Project, Source, Step, VideoSettings};

#[test]
fn job_resumes_after_restart_from_disk() {
    let root = std::env::temp_dir().join(format!("storyfilm-resume-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);

    let mut store = FileStore::open(&root).unwrap();
    let mut p = Project::new(
        "p1",
        "Kite",
        Language::Malayalam,
        Source::PastedText {
            text: samples::chapter(Language::Malayalam).into(),
        },
    );
    p.video = VideoSettings {
        width: 48,
        height: 27,
        fps: 8,
    };
    store.save_project(&p).unwrap();

    let stop = StopSignal::new();
    let stopper = stop.clone();
    let mut ports = fake_ports(&FakeWorld::new(), FakeOptions::default());
    let first = run_job("p1", &mut ports, &mut store, &stop, &mut |e| {
        if e == (JobEvent::Progress {
            step: Step::EstimateDepth,
            done: 3,
            total: 6,
        }) {
            stopper.request();
        }
    })
    .unwrap();
    assert_eq!(
        first,
        JobOutcome::Stopped {
            at: Step::EstimateDepth
        }
    );
    drop(store);

    let mut store = FileStore::open(&root).unwrap();
    let world = FakeWorld::new();
    let mut ports = fake_ports(&world, FakeOptions::default());
    stop.reset();
    let second = run_job("p1", &mut ports, &mut store, &stop, &mut |_| {}).unwrap();
    assert!(matches!(second, JobOutcome::Finished(_)), "{second:?}");
    assert_eq!(world.count("depth.estimate"), 3);
    assert_eq!(world.count("image.paint"), 0);
    assert!(store.load_project("p1").unwrap().unwrap().is_finished());
    std::fs::remove_dir_all(root).unwrap();
}
