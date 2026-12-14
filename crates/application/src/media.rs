//! Plain media data passed between ports, and a small binary format to
//! save it in the project store.

use serde::{Deserialize, Serialize};

use crate::ports::PortError;

/// An RGB picture, 3 bytes per pixel, rows top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// How far each pixel is: 0 is nearest, 255 is farthest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DepthMap {
    pub width: u32,
    pub height: u32,
    pub depth: Vec<u8>,
}

/// Mono 16-bit sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Audio {
    pub sample_rate: u32,
    pub samples: Vec<i16>,
}

impl Audio {
    pub fn silence(sample_rate: u32, ms: u32) -> Self {
        let n = (u64::from(sample_rate) * u64::from(ms) / 1000) as usize;
        Self {
            sample_rate,
            samples: vec![0; n],
        }
    }

    pub fn duration_ms(&self) -> u32 {
        if self.sample_rate == 0 {
            return 0;
        }
        (self.samples.len() as u64 * 1000 / u64::from(self.sample_rate)) as u32
    }
}

/// Caption letters drawn by a text engine: RGBA with premultiplied alpha
/// (as Android draws it), rows top to bottom. Transparent where there are
/// no letters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caption {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// One video frame. The renderer reuses one buffer for every frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// 0-based frame number inside the clip.
    pub index: u32,
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl Frame {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            index: 0,
            width,
            height,
            rgb: vec![0; (width * height * 3) as usize],
        }
    }
}

/// What the device can do. Saved with the project for bug reports.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub model: String,
    pub cpu_cores: u32,
    pub ram_mb: u64,
    pub android_sdk: u32,
}

/// One shot, encoded with its sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedClip {
    pub shot: u32,
    pub frames: u32,
    pub duration_ms: u32,
    pub bytes: Vec<u8>,
}

/// The finished film file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedFilm {
    pub frames: u32,
    pub duration_ms: u32,
    /// `mp4` for real films, something else for test films.
    pub file_extension: String,
    pub bytes: Vec<u8>,
}

// ---- Store format -------------------------------------------------------
// Each kind starts with 4 magic bytes, then little-endian numbers, then
// raw data. Simple, fast, and safe to read back after a restart.

const IMAGE_MAGIC: &[u8; 4] = b"SFIM";
const DEPTH_MAGIC: &[u8; 4] = b"SFDP";
const AUDIO_MAGIC: &[u8; 4] = b"SFAU";
const CLIP_MAGIC: &[u8; 4] = b"SFCL";

fn corrupt(what: &str) -> PortError {
    PortError::new(format!("saved {what} is damaged"))
}

struct Reader<'a> {
    bytes: &'a [u8],
    what: &'static str,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8], magic: &[u8; 4], what: &'static str) -> Result<Self, PortError> {
        match bytes.split_first_chunk::<4>() {
            Some((m, rest)) if m == magic => Ok(Self { bytes: rest, what }),
            _ => Err(corrupt(what)),
        }
    }

    fn u32(&mut self) -> Result<u32, PortError> {
        let (n, rest) = self
            .bytes
            .split_first_chunk::<4>()
            .ok_or(corrupt(self.what))?;
        self.bytes = rest;
        Ok(u32::from_le_bytes(*n))
    }

    fn rest(self, expected_len: usize) -> Result<&'a [u8], PortError> {
        if self.bytes.len() == expected_len {
            Ok(self.bytes)
        } else {
            Err(corrupt(self.what))
        }
    }
}

fn pixel_len(width: u32, height: u32, channels: u64) -> Option<usize> {
    let n = u64::from(width)
        .checked_mul(u64::from(height))?
        .checked_mul(channels)?;
    // 16384 × 16384 × 3 is far beyond any film frame; refuse bigger.
    (n <= 16_384 * 16_384 * 3).then_some(n as usize)
}

impl Image {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + self.rgb.len());
        out.extend_from_slice(IMAGE_MAGIC);
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&self.height.to_le_bytes());
        out.extend_from_slice(&self.rgb);
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PortError> {
        let mut r = Reader::new(bytes, IMAGE_MAGIC, "picture")?;
        let width = r.u32()?;
        let height = r.u32()?;
        let len = pixel_len(width, height, 3).ok_or(corrupt("picture"))?;
        Ok(Self {
            width,
            height,
            rgb: r.rest(len)?.to_vec(),
        })
    }
}

impl DepthMap {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + self.depth.len());
        out.extend_from_slice(DEPTH_MAGIC);
        out.extend_from_slice(&self.width.to_le_bytes());
        out.extend_from_slice(&self.height.to_le_bytes());
        out.extend_from_slice(&self.depth);
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PortError> {
        let mut r = Reader::new(bytes, DEPTH_MAGIC, "depth map")?;
        let width = r.u32()?;
        let height = r.u32()?;
        let len = pixel_len(width, height, 1).ok_or(corrupt("depth map"))?;
        Ok(Self {
            width,
            height,
            depth: r.rest(len)?.to_vec(),
        })
    }
}

impl Audio {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(12 + self.samples.len() * 2);
        out.extend_from_slice(AUDIO_MAGIC);
        out.extend_from_slice(&self.sample_rate.to_le_bytes());
        out.extend_from_slice(&(self.samples.len() as u32).to_le_bytes());
        for s in &self.samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PortError> {
        let mut r = Reader::new(bytes, AUDIO_MAGIC, "sound")?;
        let sample_rate = r.u32()?;
        let count = r.u32()? as usize;
        let data = r.rest(count * 2)?;
        let samples = data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes(*c))
            .collect();
        Ok(Self {
            sample_rate,
            samples,
        })
    }
}

impl EncodedClip {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(20 + self.bytes.len());
        out.extend_from_slice(CLIP_MAGIC);
        out.extend_from_slice(&self.shot.to_le_bytes());
        out.extend_from_slice(&self.frames.to_le_bytes());
        out.extend_from_slice(&self.duration_ms.to_le_bytes());
        out.extend_from_slice(&(self.bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.bytes);
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PortError> {
        let mut r = Reader::new(bytes, CLIP_MAGIC, "clip")?;
        let shot = r.u32()?;
        let frames = r.u32()?;
        let duration_ms = r.u32()?;
        let len = r.u32()? as usize;
        Ok(Self {
            shot,
            frames,
            duration_ms,
            bytes: r.rest(len)?.to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_round_trips() {
        let img = Image {
            width: 2,
            height: 1,
            rgb: vec![1, 2, 3, 4, 5, 6],
        };
        assert_eq!(Image::from_bytes(&img.to_bytes()).unwrap(), img);
        let d = DepthMap {
            width: 1,
            height: 2,
            depth: vec![0, 255],
        };
        assert_eq!(DepthMap::from_bytes(&d.to_bytes()).unwrap(), d);
        let a = Audio {
            sample_rate: 8000,
            samples: vec![-3, 0, 32767],
        };
        assert_eq!(Audio::from_bytes(&a.to_bytes()).unwrap(), a);
        let c = EncodedClip {
            shot: 4,
            frames: 90,
            duration_ms: 3000,
            bytes: vec![9; 5],
        };
        assert_eq!(EncodedClip::from_bytes(&c.to_bytes()).unwrap(), c);
    }

    #[test]
    fn damaged_data_is_an_error_not_a_panic() {
        let img = Image {
            width: 2,
            height: 2,
            rgb: vec![0; 12],
        };
        let mut bytes = img.to_bytes();
        bytes.pop();
        assert!(Image::from_bytes(&bytes).is_err());
        assert!(Image::from_bytes(b"SFIM").is_err());
        assert!(Image::from_bytes(b"nope").is_err());
        assert!(Audio::from_bytes(&img.to_bytes()).is_err());
        // Absurd sizes are refused before allocating.
        let mut huge = b"SFIM".to_vec();
        huge.extend_from_slice(&u32::MAX.to_le_bytes());
        huge.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(Image::from_bytes(&huge).is_err());
    }

    #[test]
    fn audio_length() {
        assert_eq!(Audio::silence(16_000, 1500).duration_ms(), 1500);
        assert_eq!(Audio::silence(16_000, 1500).samples.len(), 24_000);
    }
}
