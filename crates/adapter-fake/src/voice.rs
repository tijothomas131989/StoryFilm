use storyfilm_application::media::Audio;
use storyfilm_application::{Model, PortError, Voice};
use storyfilm_domain::Language;

use crate::FakeWorld;

const NAME: &str = "voice";
pub const SAMPLE_RATE: u32 = 16_000;

/// "Speaks" a soft hum whose length grows with the text, like real speech.
pub struct FakeVoice {
    world: FakeWorld,
    loaded: bool,
}

impl FakeVoice {
    pub fn new(world: &FakeWorld) -> Self {
        Self {
            world: world.clone(),
            loaded: false,
        }
    }
}

impl Model for FakeVoice {
    fn name(&self) -> String {
        "fake voice 1".into()
    }

    fn load(&mut self) -> Result<(), PortError> {
        self.loaded = true;
        self.world.loaded(NAME);
        Ok(())
    }

    fn unload(&mut self) {
        self.loaded = false;
        self.world.unloaded(NAME);
    }
}

impl Voice for FakeVoice {
    fn speak(&mut self, text: &str, language: Language) -> Result<Audio, PortError> {
        if !self.loaded {
            return Err(PortError::new("voice used before loading"));
        }
        self.world.call(format!("voice.speak {}", language.code()));
        // About 14 characters a second, between 0.5 and 8 seconds.
        let chars = text.chars().count() as u32;
        let ms = (500 + chars * 70).min(8_000);
        let n = (SAMPLE_RATE * ms / 1000) as usize;
        let pitch = 180.0 + f32::from((chars % 40) as u8) * 2.0;
        let samples = (0..n)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE as f32;
                (f32::sin(t * pitch * std::f32::consts::TAU) * 1500.0) as i16
            })
            .collect();
        Ok(Audio {
            sample_rate: SAMPLE_RATE,
            samples,
        })
    }
}
