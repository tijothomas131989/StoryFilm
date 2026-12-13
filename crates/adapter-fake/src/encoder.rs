//! A fake encoder. Instead of an MP4 it writes a small "film card": frame
//! counts, a fingerprint of every frame and one thumbnail per shot. That is
//! enough to prove every frame arrived, in order, and to show a storyboard.

use storyfilm_application::media::{Audio, EncodedClip, EncodedFilm, Frame, Image};
use storyfilm_application::{ClipWriter, Encoder, PortError};
use storyfilm_domain::VideoSettings;

use crate::{FakeWorld, fnv1a};

pub const THUMB_W: u32 = 160;
pub const THUMB_H: u32 = 90;
const CLIP_MAGIC: &[u8; 8] = b"FAKECLIP";
const FILM_MAGIC: &[u8; 8] = b"FAKEFILM";
/// File extension of the fake film.
pub const FAKE_FILM_EXTENSION: &str = "sfcard";

pub struct FakeEncoder {
    world: FakeWorld,
}

impl FakeEncoder {
    pub fn new(world: &FakeWorld) -> Self {
        Self {
            world: world.clone(),
        }
    }
}

struct FakeClip {
    shot: u32,
    expected: u32,
    duration_ms: u32,
    count: u32,
    hash: u64,
    thumb: Vec<u8>,
    video: VideoSettings,
}

impl ClipWriter for FakeClip {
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
        self.hash = fnv1a(self.hash, &frame.rgb);
        // Thumbnail from the middle frame.
        if self.count == self.expected / 2 {
            self.thumb = thumbnail(frame);
        }
        self.count += 1;
        Ok(())
    }

    fn finish(self: Box<Self>, audio: &Audio) -> Result<EncodedClip, PortError> {
        if self.count != self.expected {
            return Err(PortError::new(format!(
                "clip has {} frames, expected {}",
                self.count, self.expected
            )));
        }
        let mut bytes = Vec::with_capacity(32 + self.thumb.len());
        bytes.extend_from_slice(CLIP_MAGIC);
        bytes.extend_from_slice(&self.hash.to_le_bytes());
        bytes.extend_from_slice(&(audio.samples.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&self.thumb);
        Ok(EncodedClip {
            shot: self.shot,
            frames: self.count,
            duration_ms: self.duration_ms,
            bytes,
        })
    }
}

fn thumbnail(frame: &Frame) -> Vec<u8> {
    let mut out = Vec::with_capacity((THUMB_W * THUMB_H * 3) as usize);
    for y in 0..THUMB_H {
        let sy = y * frame.height / THUMB_H;
        for x in 0..THUMB_W {
            let sx = x * frame.width / THUMB_W;
            let i = ((sy * frame.width + sx) * 3) as usize;
            out.extend_from_slice(&frame.rgb[i..i + 3]);
        }
    }
    out
}

impl Encoder for FakeEncoder {
    fn begin_clip(
        &mut self,
        shot: u32,
        video: VideoSettings,
        duration_ms: u32,
    ) -> Result<Box<dyn ClipWriter + '_>, PortError> {
        self.world.call(format!("encoder.clip {shot}"));
        let expected = video.frames_for(duration_ms);
        Ok(Box::new(FakeClip {
            shot,
            expected,
            duration_ms,
            count: 0,
            hash: 0,
            thumb: vec![0; (THUMB_W * THUMB_H * 3) as usize],
            video,
        }))
    }

    fn join(
        &mut self,
        clips: &[EncodedClip],
        _video: VideoSettings,
    ) -> Result<EncodedFilm, PortError> {
        self.world.call("encoder.join");
        let mut bytes = Vec::new();
        bytes.extend_from_slice(FILM_MAGIC);
        bytes.extend_from_slice(&(clips.len() as u32).to_le_bytes());
        for (i, clip) in clips.iter().enumerate() {
            if clip.shot != i as u32 + 1 || !clip.bytes.starts_with(CLIP_MAGIC) {
                return Err(PortError::new(format!(
                    "clip {} is out of order or damaged",
                    i + 1
                )));
            }
            bytes.extend_from_slice(&clip.shot.to_le_bytes());
            bytes.extend_from_slice(&clip.frames.to_le_bytes());
            bytes.extend_from_slice(&clip.bytes[CLIP_MAGIC.len()..]);
        }
        Ok(EncodedFilm {
            frames: clips.iter().map(|c| c.frames).sum(),
            duration_ms: clips.iter().map(|c| c.duration_ms).sum(),
            file_extension: FAKE_FILM_EXTENSION.into(),
            bytes,
        })
    }
}

/// Lays the thumbnails of a fake film out in a grid, 3 per row, for the
/// screen and for test outputs.
pub fn contact_sheet(film: &[u8]) -> Option<Image> {
    let rest = film.strip_prefix(FILM_MAGIC)?;
    let (count, mut rest) = rest.split_first_chunk::<4>()?;
    let count = u32::from_le_bytes(*count);
    let thumb_len = (THUMB_W * THUMB_H * 3) as usize;
    let mut thumbs = Vec::new();
    for _ in 0..count {
        // shot, frames, hash, audio sample count, thumbnail
        let skip = 4 + 4 + 8 + 4;
        if rest.len() < skip + thumb_len {
            return None;
        }
        thumbs.push(&rest[skip..skip + thumb_len]);
        rest = &rest[skip + thumb_len..];
    }
    if thumbs.is_empty() {
        return None;
    }
    let cols = 3u32.min(thumbs.len() as u32);
    let rows = (thumbs.len() as u32).div_ceil(cols);
    let gap = 4;
    let width = cols * THUMB_W + (cols + 1) * gap;
    let height = rows * THUMB_H + (rows + 1) * gap;
    let mut rgb = vec![24u8; (width * height * 3) as usize];
    for (i, thumb) in thumbs.iter().enumerate() {
        let col = i as u32 % cols;
        let row = i as u32 / cols;
        let x0 = gap + col * (THUMB_W + gap);
        let y0 = gap + row * (THUMB_H + gap);
        for y in 0..THUMB_H {
            let src = (y * THUMB_W * 3) as usize;
            let dst = (((y0 + y) * width + x0) * 3) as usize;
            rgb[dst..dst + (THUMB_W * 3) as usize]
                .copy_from_slice(&thumb[src..src + (THUMB_W * 3) as usize]);
        }
    }
    Some(Image { width, height, rgb })
}
