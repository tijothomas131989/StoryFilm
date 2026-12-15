//! Build-machine trial of the AnimateDiff clip (not shipped). Settings come
//! from environment variables; frames are written as PPM files.
//! STORYFILM_ENGINE_DIR must point at the host engine build.

use std::io::Write;
use std::time::Instant;

use storyfilm_adapter_engines::image::ImageStage;
use storyfilm_adapter_engines::motion::{ClipPlan, DglEngine};

fn env(k: &str, d: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| d.to_string())
}

fn peak_mb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        })
        .unwrap_or(0)
        / 1024
}

fn main() {
    let plan = ClipPlan {
        weights: env("W", "").into(),
        motion: env("M", "").into(),
        camera: std::env::var("CAM")
            .ok()
            .map(|p| (p.into(), env("CAM_S", "1.0").parse().unwrap())),
        lcm: std::env::var("LCM").ok().map(Into::into),
        prompt: env(
            "PROMPT",
            "photo of a fishing boat on a river in Kerala at sunset, coconut palms, gentle waves, detailed, film grain",
        ),
        negative: env("NEG", "blurry, low quality, deformed, cartoon, text"),
        width: env("WIDTH", &env("SIZE", "384")).parse().unwrap(),
        height: env("HEIGHT", &env("SIZE", "384")).parse().unwrap(),
        frames: env("FRAMES", "16").parse().unwrap(),
        steps: env("STEPS", "20").parse().unwrap(),
        cfg: env("CFG", "8").parse().unwrap(),
        seed: 42,
        tiled_decode: env("TILED", "1") == "1",
        // TAE=path uses the tiny decoder (TAESD).
        tiny_decoder: std::env::var("TAE").ok().map(Into::into),
    };
    let out = env("OUT", "motion-out");
    std::fs::create_dir_all(&out).unwrap();
    let engine = DglEngine::open()
        .unwrap()
        .with_settings(&env("EXTRA", "").replace(';', "\n"));
    let t0 = Instant::now();
    let mut last = Instant::now();
    let mut last_stage = None;
    // EDIT="from~>to;from~>to" changes the script, for experiments.
    let mut script = plan.script();
    for pair in env("EDIT", "").split(';').filter(|p| !p.is_empty()) {
        let (from, to) = pair.split_once("~>").unwrap();
        assert!(script.contains(from), "{from} not in the script");
        script = script.replace(from, to);
    }
    println!("{script}");
    let max = (plan.width, plan.height, plan.frames);
    let r = engine.run_script(
        &script,
        max,
        env("THREADS", "4").parse().unwrap(),
        &mut |stage, done, total| {
            if stage == ImageStage::Sampling || Some(stage) != last_stage {
                println!(
                    "{:7.1} s  {:?} {done}/{total}  (+{:.1} s)  peak {} MB",
                    t0.elapsed().as_secs_f64(),
                    stage,
                    last.elapsed().as_secs_f64(),
                    peak_mb()
                );
                std::io::stdout().flush().ok();
                last = Instant::now();
                last_stage = Some(stage);
            }
            true
        },
    );
    match r {
        Ok(Some(clip)) => {
            for i in 0..clip.frames {
                let mut f = std::fs::File::create(format!("{out}/frame{i:02}.ppm")).unwrap();
                write!(f, "P6\n{} {}\n255\n", clip.width, clip.height).unwrap();
                f.write_all(clip.frame(i)).unwrap();
            }
            println!(
                "done: {}x{}, {} frames in {:.1} s, peak {} MB, {}",
                clip.width,
                clip.height,
                clip.frames,
                t0.elapsed().as_secs_f64(),
                peak_mb(),
                engine.fd_counts().words()
            );
        }
        Ok(None) => println!("stopped"),
        Err(e) => println!("error after {:.1} s: {e}", t0.elapsed().as_secs_f64()),
    }
}
