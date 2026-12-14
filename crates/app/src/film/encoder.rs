//! The phone's hardware H.264 encoder behind the `Encoder` port. The
//! work happens in Kotlin (`FilmEncoder.kt`); this side hands over frames
//! and moves the finished files in and out of the project store.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::json;
use storyfilm_application::media::{Audio, EncodedClip, EncodedFilm, Frame};
use storyfilm_application::{ClipWriter, Encoder, PortError};
use storyfilm_domain::VideoSettings;

use crate::platform::Platform;

/// About 6 Mbit/s at 720p30: sharp enough for slow camera moves, and a
/// minute of film is about 45 MB.
pub fn bitrate(video: VideoSettings) -> u32 {
    let pixels_per_second = u64::from(video.width) * u64::from(video.height) * u64::from(video.fps);
    (pixels_per_second * 6_000_000 / (1280 * 720 * 30)).clamp(500_000, 20_000_000) as u32
}

pub struct PhoneEncoder {
    platform: Arc<dyn Platform>,
    /// Scratch folder for clip files while they are made.
    work: PathBuf,
}

impl PhoneEncoder {
    pub fn new(platform: Arc<dyn Platform>, work: &Path) -> Self {
        Self {
            platform,
            work: work.to_path_buf(),
        }
    }
}

fn error(e: String) -> PortError {
    PortError::new(e)
}

fn read_and_remove(path: &Path) -> Result<Vec<u8>, PortError> {
    let bytes = std::fs::read(path)
        .map_err(|e| PortError::new(format!("could not read the video file: {e}")))?;
    let _ = std::fs::remove_file(path);
    Ok(bytes)
}

struct PhoneClip<'a> {
    platform: &'a dyn Platform,
    handle: i32,
    path: PathBuf,
    shot: u32,
    video: VideoSettings,
    duration_ms: u32,
    expected: u32,
    count: u32,
    open: bool,
}

#[derive(Deserialize)]
struct Finished {
    frames: u32,
}

impl ClipWriter for PhoneClip<'_> {
    fn push_frame(&mut self, frame: &Frame) -> Result<(), PortError> {
        if frame.index != self.count {
            return Err(PortError::new(format!(
                "frame {} arrived when {} was expected",
                frame.index, self.count
            )));
        }
        if frame.width != self.video.width || frame.height != self.video.height {
            return Err(PortError::new("frame has the wrong size"));
        }
        let pts_us = i64::from(frame.index) * 1_000_000 / i64::from(self.video.fps);
        if let Err(e) = self.platform.encode_frame(self.handle, &frame.rgb, pts_us) {
            // Kotlin has closed the clip already.
            self.open = false;
            return Err(error(e));
        }
        self.count += 1;
        Ok(())
    }

    fn finish(mut self: Box<Self>, _audio: &Audio) -> Result<EncodedClip, PortError> {
        // Narration comes in stage 3; until then films are silent.
        if self.count != self.expected {
            return Err(PortError::new(format!(
                "clip has {} frames, expected {}",
                self.count, self.expected
            )));
        }
        self.open = false;
        let done: Finished = self
            .platform
            .bridge("encoder_finish", json!({ "handle": self.handle }))
            .and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()))
            .map_err(error)?;
        if done.frames != self.count {
            return Err(PortError::new(format!(
                "the encoder took {} of {} frames",
                done.frames, self.count
            )));
        }
        Ok(EncodedClip {
            shot: self.shot,
            frames: self.count,
            duration_ms: self.duration_ms,
            bytes: read_and_remove(&self.path)?,
        })
    }
}

impl Drop for PhoneClip<'_> {
    fn drop(&mut self) {
        // Stopped half way: free the encoder and forget the half clip.
        if self.open {
            let _ = self
                .platform
                .bridge("encoder_cancel", json!({ "handle": self.handle }));
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[derive(Deserialize)]
struct Joined {
    frames: u32,
    duration_us: u64,
}

impl Encoder for PhoneEncoder {
    fn begin_clip(
        &mut self,
        shot: u32,
        video: VideoSettings,
        duration_ms: u32,
    ) -> Result<Box<dyn ClipWriter + '_>, PortError> {
        std::fs::create_dir_all(&self.work)
            .map_err(|e| PortError::new(format!("could not make a work folder: {e}")))?;
        let path = self.work.join(format!("clip-{shot}.mp4"));
        let handle = self
            .platform
            .bridge(
                "encoder_begin",
                json!({
                    "path": path.to_string_lossy(),
                    "width": video.width,
                    "height": video.height,
                    "fps": video.fps,
                    "bitrate": bitrate(video),
                }),
            )
            .and_then(|v| {
                v.as_i64()
                    .map(|h| h as i32)
                    .ok_or_else(|| "bad reply".to_string())
            })
            .map_err(|e| PortError::new(format!("Video encoder did not start: {e}")))?;
        Ok(Box::new(PhoneClip {
            platform: self.platform.as_ref(),
            handle,
            path,
            shot,
            video,
            duration_ms,
            expected: video.frames_for(duration_ms),
            count: 0,
            open: true,
        }))
    }

    fn join(
        &mut self,
        clips: &[EncodedClip],
        video: VideoSettings,
    ) -> Result<EncodedFilm, PortError> {
        std::fs::create_dir_all(&self.work)
            .map_err(|e| PortError::new(format!("could not make a work folder: {e}")))?;
        let mut paths = Vec::with_capacity(clips.len());
        let result = (|| {
            for clip in clips {
                let p = self.work.join(format!("join-{}.mp4", clip.shot));
                std::fs::write(&p, &clip.bytes)
                    .map_err(|e| PortError::new(format!("could not write a clip: {e}")))?;
                paths.push(p);
            }
            let out = self.work.join("film.mp4");
            let joined: Joined = self
                .platform
                .bridge(
                    "film_join",
                    json!({
                        "clips": paths.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
                        "out": out.to_string_lossy(),
                        "fps": video.fps,
                    }),
                )
                .and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()))
                .map_err(|e| PortError::new(format!("Joining the shots failed: {e}")))?;
            Ok(EncodedFilm {
                frames: joined.frames,
                duration_ms: (joined.duration_us / 1000) as u32,
                file_extension: "mp4".into(),
                bytes: read_and_remove(&out)?,
            })
        })();
        for p in paths {
            let _ = std::fs::remove_file(p);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitrate_is_six_megabits_at_720p() {
        let v = VideoSettings {
            width: 1280,
            height: 720,
            fps: 30,
        };
        assert_eq!(bitrate(v), 6_000_000);
        let tiny = VideoSettings {
            width: 64,
            height: 36,
            fps: 10,
        };
        assert_eq!(bitrate(tiny), 500_000);
    }
}
