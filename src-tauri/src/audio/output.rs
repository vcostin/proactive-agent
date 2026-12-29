//! The audio output device, and whether something of ours is sounding.

use std::any::Any;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

/// What an output plays. Called from the thread of the audio device.
pub trait Source: Send + Sync {
    /// The format of the device, before the first `fill`.
    fn start(&self, rate: u32, channels: u16);
    /// The next samples. Those of the channels alternate.
    fn fill(&self, out: &mut [f32]);
    /// The device is gone, and `fill` will not be called again.
    fn lost(&self, why: String);
}

pub trait Output: Send + Sync {
    /// Plays until the result is dropped, on the thread that called this.
    fn open(&self, source: Arc<dyn Source>) -> Result<Box<dyn Any>>;
}

/// The default device of the system.
pub struct DefaultOutput;

impl Output for DefaultOutput {
    fn open(&self, source: Arc<dyn Source>) -> Result<Box<dyn Any>> {
        let device = super::resolve_output_device(&cpal::default_host())?;
        let config: cpal::StreamConfig = device.default_output_config()?.into();
        source.start(config.sample_rate.0, config.channels);
        let failing = source.clone();
        let mut reported = false;
        let stream = device.build_output_stream::<f32, _, _>(
            &config,
            move |out, _| source.fill(out),
            move |e| match e {
                cpal::StreamError::DeviceNotAvailable => failing.lost("the audio device is gone".into()),
                // Often passes. If it does not, `fill` is no longer called, which is noticed.
                e if !reported => {
                    reported = true;
                    eprintln!("[TTS] playback error: {e}");
                }
                _ => {}
            },
            None,
        )?;
        stream.play()?;
        Ok(Box::new(stream))
    }
}

/// Knows whether speech is coming out of the speakers. The microphone is muted meanwhile.
#[derive(Debug, Default)]
pub struct PlaybackGate(Mutex<Sounding>);

#[derive(Debug, Default)]
struct Sounding {
    now: usize,
    last_end: Option<Instant>,
}

/// Room echo and output buffering outlast the last sample by about this much.
const ECHO_TAIL: Duration = Duration::from_millis(400);

impl PlaybackGate {
    /// True from the first sound of an utterance to its last, and a moment longer.
    pub fn is_audible(&self) -> bool {
        let s = self.0.lock().unwrap_or_else(|e| e.into_inner());
        s.now > 0 || s.last_end.is_some_and(|t| t.elapsed() < ECHO_TAIL)
    }

    /// Without the moment longer.
    #[cfg(test)]
    pub fn is_sounding(&self) -> bool {
        self.0.lock().unwrap().now > 0
    }

    /// Audible until the result is dropped.
    pub fn mark_audible(self: &Arc<Self>) -> Audible {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).now += 1;
        Audible(self.clone())
    }
}

pub struct Audible(Arc<PlaybackGate>);

impl Drop for Audible {
    fn drop(&mut self) {
        let mut s = self.0 .0.lock().unwrap_or_else(|e| e.into_inner());
        s.now -= 1;
        s.last_end = Some(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_microphone_stays_muted_through_playback_and_its_echo() {
        let gate = Arc::new(PlaybackGate::default());
        assert!(!gate.is_audible());
        let sounding = gate.mark_audible();
        assert!(gate.is_audible());
        drop(sounding);
        assert!(gate.is_audible(), "echo tail");
        gate.0.lock().unwrap().last_end = Some(Instant::now() - ECHO_TAIL * 2);
        assert!(!gate.is_audible());
    }
}
