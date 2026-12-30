//! "Audio del PC": WASAPI loopback through `cpal`, which captures when an input stream is built
//! on an output device.

use std::sync::mpsc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, SampleFormat, StreamConfig};
use torolights_common::music::Analyzer;

use crate::error::AppError;

/// The stream lives in its own thread; dropping this ends it.
pub struct Capture(#[allow(dead_code)] mpsc::Sender<()>);

fn unavailable(error: impl std::fmt::Display) -> AppError {
    AppError::new("capture_unavailable", &error.to_string())
}

pub async fn start(generation: u32) -> Result<Capture, AppError> {
    let (stop, stopped) = mpsc::channel();
    let (ready, opened) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || match open(generation) {
        Ok(stream) => {
            let _ = ready.send(Ok(()));
            // Returns once the sender is dropped.
            let _ = stopped.recv();
            drop(stream);
        }
        Err(error) => {
            let _ = ready.send(Err(error));
        }
    });
    opened.await.map_err(unavailable)??;
    Ok(Capture(stop))
}

fn open(generation: u32) -> Result<cpal::Stream, AppError> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or_else(|| unavailable("there is no output device"))?;
    let supported = device.default_output_config().map_err(unavailable)?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let channels = usize::from(config.channels).max(1);
    let mut analyzer = Analyzer::new(config.sample_rate);
    let mut feed = move |sample| {
        if let Some(bands) = analyzer.push(sample) {
            super::heard(generation, bands);
        }
    };
    let stream = match format {
        SampleFormat::F32 => device.build_input_stream(
            config,
            move |data: &[f32], _: &_| mono(data, channels, |s| s, &mut feed),
            move |error| failed(generation, error),
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            config,
            move |data: &[i16], _: &_| mono(data, channels, |s| f32::from(s) / 32_768.0, &mut feed),
            move |error| failed(generation, error),
            None,
        ),
        SampleFormat::I32 => device.build_input_stream(
            config,
            move |data: &[i32], _: &_| {
                mono(data, channels, |s| s as f32 / 2_147_483_648.0, &mut feed)
            },
            move |error| failed(generation, error),
            None,
        ),
        _ => return Err(unavailable("unsupported sample format")),
    }
    .map_err(unavailable)?;
    stream.play().map_err(unavailable)?;
    Ok(stream)
}

/// Averages the channels of each frame.
fn mono<T: Copy>(data: &[T], channels: usize, level: fn(T) -> f32, feed: &mut impl FnMut(f32)) {
    for frame in data.chunks(channels) {
        feed(frame.iter().map(|&s| level(s)).sum::<f32>() / frame.len() as f32);
    }
}

fn failed(generation: u32, error: cpal::Error) {
    // The stream follows a new default device by itself.
    if !matches!(
        error.kind(),
        ErrorKind::DeviceChanged | ErrorKind::Xrun | ErrorKind::RealtimeDenied
    ) {
        super::ended(generation);
    }
}
