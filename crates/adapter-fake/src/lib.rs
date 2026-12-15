//! Fake adapters for every port, so the whole film job can run and be
//! tested before any real AI model exists. They are deterministic: the
//! same input always gives the same bytes.
//!
//! A shared [`FakeWorld`] records every call and checks that only one
//! model is loaded at a time.

mod captions;
mod device;
mod encoder;
mod image;
mod language;
pub mod png;
mod renderer;
pub mod samples;
mod store;
mod text;
mod voice;
mod world;

pub use captions::{FakeCaptions, block_caption};
pub use device::FakeDeviceProbe;
pub use encoder::{FakeEncoder, contact_sheet};
pub use image::{FakeDepthModel, FakeImageModel};
pub use language::FakeLanguageModel;
pub use renderer::FakeRenderer;
pub use store::MemoryStore;
pub use text::FakeTextExtractor;
pub use voice::FakeVoice;
pub use world::FakeWorld;

use storyfilm_application::{Ports, StopSignal};

/// Ways to make the fakes misbehave, for tests.
#[derive(Clone, Debug, Default)]
pub struct FakeOptions {
    /// The director's first N answers use a camera move that does not exist.
    pub bad_director_answers: u32,
    /// The image model fails once when painting this shot.
    pub fail_paint_on_shot: Option<u32>,
    /// Requests this stop while rendering (shot, frame index).
    pub stop_while_rendering: Option<(u32, u32, StopSignal)>,
}

/// One fake adapter for every port, sharing `world`.
pub fn fake_ports(world: &FakeWorld, options: FakeOptions) -> Ports {
    Ports {
        probe: Box::new(FakeDeviceProbe::new(world)),
        text: Box::new(FakeTextExtractor::new(world)),
        language: Box::new(FakeLanguageModel::new(world, options.bad_director_answers)),
        voice: Box::new(FakeVoice::new(world)),
        image: Box::new(FakeImageModel::new(world, options.fail_paint_on_shot)),
        depth: Box::new(FakeDepthModel::new(world)),
        renderer: Box::new(FakeRenderer::new(world, options.stop_while_rendering)),
        encoder: Box::new(FakeEncoder::new(world)),
        captions: Box::new(FakeCaptions::new(world)),
    }
}

/// FNV-1a, a tiny stable hash. Same bytes, same number, on every phone.
pub(crate) fn fnv1a(seed: u64, bytes: &[u8]) -> u64 {
    let mut h = seed ^ 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// A small, stable random number generator (xorshift).
pub(crate) struct Rng(u64);

impl Rng {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub(crate) fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// A number in `0..n`.
    pub(crate) fn below(&mut self, n: u32) -> u32 {
        (self.next() % u64::from(n.max(1))) as u32
    }
}
