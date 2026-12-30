use std::sync::Mutex;

use torolights_common::{Attributes, Color, LightState, Link, Mode, Power};

use crate::api::LightEntry;
use crate::driver::{LightDriver, SetStateFuture};

/// In-memory colour bulb that is always online and confirms at once.
struct SimulatedLight(Mutex<(Power, Attributes)>);

impl LightDriver for SimulatedLight {
    fn state(&self) -> (Option<Power>, Link) {
        (Some(self.0.lock().unwrap().0), Link::Online)
    }

    fn attributes(&self) -> Attributes {
        self.0.lock().unwrap().1
    }

    fn set_state(&self, change: LightState) -> SetStateFuture<'_> {
        Box::pin(async move {
            let (power, now) = &mut *self.0.lock().unwrap();
            *power = change.power.unwrap_or(*power);
            now.brightness = change.brightness.or(now.brightness);
            now.temperature = change.temperature.or(now.temperature);
            now.color = change.color.or(now.color);
            let implied = if change.color.is_some() {
                Some(Mode::Color)
            } else {
                change.temperature.map(|_| Mode::White)
            };
            now.mode = change.mode.or(implied).or(now.mode);
            Ok(())
        })
    }
}

pub fn lights() -> Vec<LightEntry> {
    let attributes = Attributes {
        brightness: Some(100),
        temperature: Some(50),
        color: Some(Color {
            hue: 0,
            saturation: 100,
        }),
        mode: Some(Mode::White),
    };
    ["Escritorio", "Velador"]
        .map(|name| LightEntry {
            id: name.to_lowercase(),
            name: name.into(),
            driver: Box::new(SimulatedLight(Mutex::new((Power::Off, attributes)))),
        })
        .into()
}
