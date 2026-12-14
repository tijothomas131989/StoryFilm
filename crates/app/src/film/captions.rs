//! Captions drawn by Android's own text engine (`Captions.kt`), with the
//! phone's fonts, so Malayalam and Hindi letters join correctly.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;
use serde_json::json;
use storyfilm_application::media::Caption;
use storyfilm_application::{CaptionPainter, PortError};
use storyfilm_domain::Language;

use crate::platform::Platform;

pub struct PhoneCaptions {
    platform: Arc<dyn Platform>,
    work: PathBuf,
}

impl PhoneCaptions {
    pub fn new(platform: Arc<dyn Platform>, work: &Path) -> Self {
        Self {
            platform,
            work: work.to_path_buf(),
        }
    }
}

#[derive(Deserialize)]
struct Painted {
    width: u32,
    height: u32,
}

impl CaptionPainter for PhoneCaptions {
    fn paint(
        &mut self,
        text: &str,
        language: Language,
        max_width: u32,
        font_px: u32,
    ) -> Result<Caption, PortError> {
        std::fs::create_dir_all(&self.work)
            .map_err(|e| PortError::new(format!("could not make a work folder: {e}")))?;
        let out = self.work.join("caption.rgba");
        let painted: Painted = self
            .platform
            .bridge(
                "caption",
                json!({
                    "text": text,
                    "lang": language.code(),
                    "max_width": max_width,
                    "font_px": font_px,
                    "out": out.to_string_lossy(),
                }),
            )
            .and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()))
            .map_err(|e| PortError::new(format!("Caption could not be drawn: {e}")))?;
        let rgba = std::fs::read(&out)
            .map_err(|e| PortError::new(format!("could not read the caption: {e}")))?;
        let _ = std::fs::remove_file(&out);
        if rgba.len() != (painted.width * painted.height * 4) as usize {
            return Err(PortError::new("the caption picture is damaged"));
        }
        Ok(Caption {
            width: painted.width,
            height: painted.height,
            rgba,
        })
    }
}
