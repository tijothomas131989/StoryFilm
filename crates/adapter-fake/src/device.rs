use storyfilm_application::media::DeviceInfo;
use storyfilm_application::{DeviceProbe, PortError};

use crate::FakeWorld;

/// Says the phone is a typical budget phone.
pub struct FakeDeviceProbe {
    world: FakeWorld,
}

impl FakeDeviceProbe {
    pub fn new(world: &FakeWorld) -> Self {
        Self {
            world: world.clone(),
        }
    }
}

impl DeviceProbe for FakeDeviceProbe {
    fn probe(&mut self) -> Result<DeviceInfo, PortError> {
        self.world.call("probe");
        Ok(DeviceInfo {
            model: "Fake budget phone".into(),
            cpu_cores: 8,
            ram_mb: 4096,
            android_sdk: 36,
        })
    }
}
