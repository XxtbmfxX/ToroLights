use std::pin::Pin;

use torolights_common::{Attributes, LightState, Link, Power};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverError {
    /// Not connected; the command was not sent.
    Offline,
    /// The bulb rejects the local key or the protocol version.
    AuthFailed,
    /// Sent, but the bulb did not report the requested state in time.
    NotConfirmed,
    /// The light does not have what was asked; nothing was sent.
    Unsupported,
}

impl DriverError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Offline => "the light is not connected",
            Self::AuthFailed => "the light rejected the local key or protocol version",
            Self::NotConfirmed => "the light did not confirm the new state in time",
            Self::Unsupported => "the light does not support this change",
        }
    }
}

pub type SendFuture<'a> = Pin<Box<dyn Future<Output = bool> + Send + 'a>>;

pub type SetStateFuture<'a> = Pin<Box<dyn Future<Output = Result<(), DriverError>> + Send + 'a>>;

/// One bulb. The rest of the server depends on this, never on a Tuya library.
pub trait LightDriver: Send + Sync {
    /// Last reported power and the current link, without waiting.
    fn state(&self) -> (Option<Power>, Link);

    /// Last reported brightness and colour; absent fields are not supported.
    fn attributes(&self) -> Attributes;

    /// Changes the fields present in `change`. Resolves to `Ok` only once the bulb itself has
    /// reported them. Dropping the future must leave the driver usable.
    fn set_state(&self, change: LightState) -> SetStateFuture<'_>;

    /// Fast path of music sync: sends `change` without waiting for the bulb to report it, and
    /// drops it if the light is busy or not connected. False if it was dropped.
    fn send_frame(&self, change: LightState) -> SendFuture<'_> {
        Box::pin(async move { self.set_state(change).await.is_ok() })
    }

    fn set_power(&self, power: Power) -> SetStateFuture<'_> {
        self.set_state(LightState {
            power: Some(power),
            ..LightState::default()
        })
    }
}
