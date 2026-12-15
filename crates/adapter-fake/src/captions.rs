//! Fake caption letters: one light block per character, in rows, so tests
//! can see where a caption is without a real text engine. The phone draws
//! real letters (Android's text engine, see `Bridge.kt`).

use storyfilm_application::media::Caption;
use storyfilm_application::{CaptionPainter, PortError};
use storyfilm_domain::Language;

use crate::FakeWorld;

pub struct FakeCaptions {
    world: FakeWorld,
}

impl FakeCaptions {
    pub fn new(world: &FakeWorld) -> Self {
        Self {
            world: world.clone(),
        }
    }
}

/// Draws `text` as blocks: each character is a `font_px / 2` wide block,
/// wrapped at `max_width`. Same text, same picture.
pub fn block_caption(text: &str, max_width: u32, font_px: u32) -> Caption {
    let cell = (font_px / 2).max(2);
    let line_h = font_px + font_px / 4;
    let per_line = (max_width / cell).max(1) as usize;
    let chars: Vec<char> = text.chars().collect();
    let lines = chars.len().div_ceil(per_line).max(1);
    let width = (chars.len().min(per_line) as u32 * cell).max(cell);
    let height = lines as u32 * line_h;
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    for (i, c) in chars.iter().enumerate() {
        if c.is_whitespace() {
            continue;
        }
        let (row, col) = ((i / per_line) as u32, (i % per_line) as u32);
        for y in row * line_h + font_px / 8..row * line_h + font_px {
            for x in col * cell + 1..(col + 1) * cell - 1 {
                let p = ((y * width + x) * 4) as usize;
                rgba[p..p + 4].copy_from_slice(&[240, 240, 240, 255]);
            }
        }
    }
    Caption {
        width,
        height,
        rgba,
    }
}

impl CaptionPainter for FakeCaptions {
    fn paint(
        &mut self,
        text: &str,
        _language: Language,
        max_width: u32,
        font_px: u32,
    ) -> Result<Caption, PortError> {
        self.world
            .call(format!("caption.paint {}", text.chars().count()));
        Ok(block_caption(text, max_width, font_px))
    }
}
