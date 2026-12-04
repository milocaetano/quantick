//! Playing clips through the default output device.
//!
//! The caller opens the device late — when an alarm that names a clip is
//! armed, or on the first clip — never at start-up. Decoding is lazy too:
//! [`rodio`] pulls samples out of the AAC decoder from its own mixer thread
//! as the device asks for them, so a cue costs the caller a header probe and
//! a queue push, whatever the clip's length. Nothing here runs per frame.
//!
//! Windows only: the audio dependency is linked there alone, and every other
//! target gets the stub at the bottom of this file, which answers every clip
//! with the same honest refusal the platform beep already gives.

#[cfg(windows)]
mod windows_player {
    use std::io::Cursor;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use rodio::source::Source as _;
    use rodio::{DeviceSinkBuilder, MixerDeviceSink, Player};

    use super::super::Clip;

    /// The open device and whatever it is currently playing.
    pub struct ClipPlayer {
        device: MixerDeviceSink,
        /// Raised by the stream's own error callback — the device went away,
        /// the driver refused a buffer — from rodio's thread. Read before every
        /// cue: a device that has failed since it was opened is dropped and
        /// reopened rather than trusted, so "the alarm was handed to the
        /// device" is never claimed about a device that is no longer there.
        faulted: Arc<AtomicBool>,
        /// The queue of the newest batch. Replacing it drops the old
        /// [`Player`], and a dropped player stops — which is how a fresh cue
        /// silences a clip still running from the last one.
        current: Option<Player>,
    }

    impl ClipPlayer {
        /// Open the default output device. The reason a device could not be
        /// opened goes to the log in full; the caller gets the sentence a
        /// toast can show.
        pub fn open() -> Result<Self, &'static str> {
            let faulted = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&faulted);
            let opened = DeviceSinkBuilder::from_default_device().and_then(|builder| {
                builder
                    .with_error_callback(move |error| {
                        tracing::warn!(
                            target: "quantick::platform",
                            schema_version = 1_u8,
                            event_code = "AUDIO_DEVICE_FAULTED",
                            error = %error,
                            "the alarm output device reported an error; it is reopened on the next cue"
                        );
                        flag.store(true, Ordering::Relaxed);
                    })
                    .open_sink_or_fallback()
            });
            let mut device = opened.map_err(|error| {
                tracing::warn!(
                    target: "quantick::platform",
                    schema_version = 1_u8,
                    event_code = "AUDIO_DEVICE_UNAVAILABLE",
                    error = %error,
                    "no audio output device could be opened for the alarm clips"
                );
                "no audio output device could be opened"
            })?;
            // The device lives as long as the app; the goodbye rodio prints on
            // drop is noise in a log that already says the app is closing.
            device.log_on_drop(false);
            Ok(Self {
                device,
                faulted,
                current: None,
            })
        }

        /// Whether the device has reported an error since it was opened.
        pub fn is_faulted(&self) -> bool {
            self.faulted.load(Ordering::Relaxed)
        }

        /// Silence whatever is still sounding.
        pub fn stop(&mut self) {
            self.current = None;
        }

        /// Queue these clips, in order, replacing whatever is still sounding.
        ///
        /// Every clip is decoded (its header, that is) before any is played,
        /// so a batch either plays whole or, on the one clip that will not
        /// decode, leaves the previous batch alone and reports.
        pub fn play(&mut self, clips: &[Clip]) -> Result<(), &'static str> {
            let sources = clips
                .iter()
                .map(cue_source)
                .collect::<Result<Vec<_>, _>>()?;
            let player = Player::connect_new(self.device.mixer());
            for source in sources {
                player.append(source);
            }
            self.current = Some(player);
            Ok(())
        }
    }

    /// A clip as something the mixer can pull samples from, cut where its
    /// cap says.
    ///
    /// Its own function so the cut can be asserted by decoding — the rodio
    /// `Source` is the same object the device plays, with no device in sight.
    fn cue_source(clip: &Clip) -> Result<Box<dyn rodio::Source + Send>, &'static str> {
        let decoder = rodio::Decoder::new(Cursor::new(clip.bytes)).map_err(|error| {
            tracing::warn!(
                target: "quantick::platform",
                schema_version = 1_u8,
                event_code = "AUDIO_CLIP_UNDECODABLE",
                clip = clip.name,
                error = %error,
                "an alarm clip shipped in this build does not decode"
            );
            "the alarm clip could not be decoded"
        })?;
        Ok(match clip.cap {
            None => Box::new(decoder),
            Some(duration) => Box::new(decoder.take_duration(duration)),
        })
    }

    /// Whether `clip` decodes with the decoder this build carries: its header
    /// and its first thousand samples, enough to catch a wrong codec or a
    /// file that is not what its name says. For the caller's own test over
    /// the clips it ships.
    #[cfg(any(test, feature = "test-support"))]
    pub fn decodes(clip: &Clip) -> Result<(), &'static str> {
        let mut source = cue_source(clip)?;
        if source.sample_rate().get() == 0 || source.channels().get() == 0 {
            return Err("the clip names no sample rate or channel");
        }
        if source.by_ref().take(1_000).count() < 1_000 {
            return Err("the clip yields fewer than a thousand samples");
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use std::time::Duration;

        use super::*;

        /// A shipped alarm clip longer than three seconds, read from the
        /// assets `app` embeds rather than copied beside this crate.
        const FIXTURE: &[u8] = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../app/assets/alarms/standard/american-phone.m4a"
        ));

        fn clip(cap: Option<Duration>) -> Clip {
            Clip {
                name: "american-phone",
                bytes: FIXTURE,
                cap,
            }
        }

        /// How long a source runs, measured by pulling every sample out of it
        /// — the ground truth a `total_duration` header can only estimate.
        fn measured_length(mut source: Box<dyn rodio::Source + Send>) -> Duration {
            let rate = u64::from(source.sample_rate().get());
            let channels = u64::from(source.channels().get());
            let mut samples: u64 = 0;
            while source.next().is_some() {
                samples += 1;
            }
            Duration::from_secs_f64(samples as f64 / (rate * channels) as f64)
        }

        /// How far a measured length may sit from the one asked for: the
        /// decoder hands out whole frames, and a frame is a few milliseconds.
        const SLACK: Duration = Duration::from_millis(50);

        /// The cap is a cut, not a hint: a clip asked for two seconds runs two
        /// seconds of samples, and one asked for whole runs longer than that.
        /// Measured by decoding, on the same `Source` the device would play.
        #[test]
        fn a_capped_clip_is_cut_where_the_cap_says() {
            let whole = measured_length(cue_source(&clip(None)).expect("decodes"));
            assert!(
                whole > Duration::from_secs(3),
                "the whole clip is longer than the cap under test: {whole:?}"
            );

            let target = Duration::from_secs(2);
            let capped = measured_length(cue_source(&clip(Some(target))).expect("decodes"));
            assert!(
                capped.abs_diff(target) <= SLACK,
                "cut at two seconds, measured {capped:?}"
            );

            // A cap past the end changes nothing.
            let generous = measured_length(
                cue_source(&clip(Some(Duration::from_secs(3_600)))).expect("decodes"),
            );
            assert!(
                generous.abs_diff(whole) <= SLACK,
                "a cap longer than the clip plays it whole: {generous:?} vs {whole:?}"
            );
        }

        /// Bytes that are not a recording are refused, never handed to the
        /// device: the batch reports instead of playing half.
        #[test]
        fn bytes_that_are_not_a_clip_are_refused() {
            let junk = Clip {
                name: "junk",
                bytes: b"not an mp4 container",
                cap: None,
            };
            assert_eq!(
                cue_source(&junk).err(),
                Some("the alarm clip could not be decoded")
            );
            assert!(decodes(&junk).is_err());
            assert_eq!(decodes(&clip(None)), Ok(()));
        }
    }
}

#[cfg(windows)]
pub use windows_player::ClipPlayer;
#[cfg(all(windows, any(test, feature = "test-support")))]
pub use windows_player::decodes;

/// The stub every target but Windows compiles: no device, no decoder,
/// and an honest refusal for every clip.
#[cfg(not(windows))]
pub struct ClipPlayer;

#[cfg(not(windows))]
impl ClipPlayer {
    pub fn open() -> Result<Self, &'static str> {
        Err("this build has no audio backend, so an alarm clip cannot be played")
    }

    pub fn is_faulted(&self) -> bool {
        false
    }

    pub fn stop(&mut self) {}

    pub fn play(&mut self, clips: &[super::Clip]) -> Result<(), &'static str> {
        // What was asked for goes to the log, so a session on a build
        // without audio still shows which clip, and how much of it, an
        // alarm wanted.
        for clip in clips {
            tracing::debug!(
                target: "quantick::platform",
                schema_version = 1_u8,
                event_code = "AUDIO_CLIP_UNPLAYABLE",
                clip = clip.name,
                bytes = clip.bytes.len(),
                cut_secs = clip.cap.map(|cap| cap.as_secs()),
                "an alarm clip was asked for on a build with no audio backend"
            );
        }
        Err("this build has no audio backend, so an alarm clip cannot be played")
    }
}
