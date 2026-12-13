use storyfilm_application::{PortError, TextExtractor};
use storyfilm_domain::Source;

use crate::FakeWorld;

/// Returns pasted text as it is. PDF reading is not built yet.
pub struct FakeTextExtractor {
    world: FakeWorld,
}

impl FakeTextExtractor {
    pub fn new(world: &FakeWorld) -> Self {
        Self {
            world: world.clone(),
        }
    }
}

impl TextExtractor for FakeTextExtractor {
    fn extract(&mut self, source: &Source) -> Result<String, PortError> {
        self.world.call("text.extract");
        match source {
            Source::PastedText { text } => Ok(text.clone()),
            Source::Pdf { .. } => Err(PortError::new("PDF reading is not built yet")),
        }
    }
}
