//! Where a recording starts and ends.
//!
//! The helper delivers everything the browser plays, including the silence
//! before the video starts and after it ends. The recording starts shortly
//! before the first sound and ends when it has been silent for a while (or
//! the browser quit, or the length limit was reached); the trailing silence
//! is cut off.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::protocol::{Format, Message};
use crate::tap::Event;
use crate::wav::WavWriter;
use crate::{Error, Result};

/// When to start and stop.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// This much silence ends the recording.
    pub silence: Duration,
    /// Give up when nothing audible arrived for this long after the start.
    pub start_timeout: Duration,
    /// Never record longer than this.
    pub max_length: Duration,
    /// Samples louder than this (of full scale 1.0) count as sound.
    pub threshold: f32,
    /// Kept from before the first sound, so that a soft start is not clipped.
    pub pre_roll: Duration,
    /// Kept after the last sound.
    pub tail: Duration,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            silence: Duration::from_secs(30),
            start_timeout: Duration::from_secs(600),
            max_length: Duration::from_secs(4 * 3600),
            // -60 dB. A paused or finished player delivers exact zeros.
            threshold: 0.001,
            pre_roll: Duration::from_millis(300),
            tail: Duration::from_millis(500),
        }
    }
}

/// Why a recording ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// It was silent for [`Settings::silence`].
    Silence,
    /// The browser quit.
    ProgramEnded,
    /// [`Settings::max_length`] was reached.
    MaxLength,
    /// The sound output changed its sample rate or channels midway.
    FormatChanged,
    /// The watcher of [`record_watched`] had what it was waiting for.
    Asked,
}

/// What the watcher of [`record_watched`] wants next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// Keep recording.
    Continue,
    /// End the recording here: see [`Stop::Asked`].
    Stop,
}

/// What the recorder is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// Nothing audible yet.
    Waiting,
    /// Sound is being written.
    Recording,
}

/// A progress report.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    /// See [`Stage`].
    pub stage: Stage,
    /// Time since the recorder started.
    pub elapsed: Duration,
    /// Length of the recording so far.
    pub recorded: Duration,
    /// Silence at the end of the recording so far.
    pub quiet: Duration,
}

/// A finished recording.
#[derive(Debug, Clone, PartialEq)]
pub struct Recording {
    /// The WAV file.
    pub path: PathBuf,
    /// Frames per second.
    pub sample_rate: u32,
    /// Samples per frame.
    pub channels: u16,
    /// Its length.
    pub duration: Duration,
    /// Why it ended.
    pub stop: Stop,
    /// Places where the sound source delivered nothing for a while: the
    /// frame the recording had reached, and how long the pause was. Such a
    /// pause is not in the file.
    pub breaks: Vec<(u64, Duration)>,
}

/// How far a recording has come: what [`record_watched`] tells its watcher.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reach<'a> {
    /// Frames in the file so far, all of them readable from the file. 0
    /// while nothing audible has arrived (the file may not exist yet).
    pub frames: u64,
    /// Places where the sound source delivered nothing for a while, so far:
    /// see [`Recording::breaks`].
    pub breaks: &'a [(u64, Duration)],
}

/// A pause in delivery of at least this long is noted in
/// [`Recording::breaks`].
const BREAK: Duration = Duration::from_millis(750);

/// The decisions, without clocks or threads: time is passed in.
struct Gate {
    settings: Settings,
    path: PathBuf,
    format: Option<Format>,
    /// Samples from before the first sound.
    before: VecDeque<f32>,
    wav: Option<WavWriter>,
    /// Frames in the file up to the end of the last sound.
    loud_until: u64,
    /// Silent frames received since the last sound.
    quiet_frames: u64,
    /// When the last sound arrived.
    loud_at: Duration,
    /// When audio last arrived, loud or not.
    audio_at: Option<Duration>,
    breaks: Vec<(u64, Duration)>,
}

impl Gate {
    fn new(path: &Path, settings: &Settings) -> Gate {
        Gate {
            settings: settings.clone(),
            path: path.to_owned(),
            format: None,
            before: VecDeque::new(),
            wav: None,
            loud_until: 0,
            quiet_frames: 0,
            loud_at: Duration::ZERO,
            audio_at: None,
            breaks: Vec::new(),
        }
    }

    /// Frames in the file so far.
    fn frames(&self) -> u64 {
        self.wav.as_ref().map_or(0, WavWriter::frames)
    }

    /// Makes everything recorded so far readable from the file.
    fn flush(&mut self) -> Result<()> {
        match &mut self.wav {
            Some(wav) => wav.flush(),
            None => Ok(()),
        }
    }

    fn frames_in(&self, time: Duration, format: Format) -> u64 {
        let _ = self;
        (time.as_secs_f64() * f64::from(format.sample_rate)) as u64
    }

    fn recorded(&self) -> Duration {
        match (&self.wav, self.format) {
            (Some(wav), Some(format)) => {
                Duration::from_secs_f64(wav.frames() as f64 / f64::from(format.sample_rate))
            }
            _ => Duration::ZERO,
        }
    }

    fn progress(&self, now: Duration) -> Progress {
        let quiet = self.format.map_or(Duration::ZERO, |format| {
            Duration::from_secs_f64(self.quiet_frames as f64 / f64::from(format.sample_rate))
        });
        Progress {
            stage: if self.wav.is_some() {
                Stage::Recording
            } else {
                Stage::Waiting
            },
            elapsed: now,
            recorded: self.recorded(),
            quiet,
        }
    }

    fn on_message(&mut self, message: Message, now: Duration) -> Result<Option<Stop>> {
        match message {
            Message::Info(text) => {
                tracing::info!("recorder: {text}");
                Ok(None)
            }
            Message::Error(text) => Err(Error::Helper(text)),
            Message::Ended => self.on_program_end().map(Some),
            Message::Format(format) => {
                if self.format == Some(format) {
                    return Ok(None);
                }
                if self.wav.is_some() {
                    return Ok(Some(Stop::FormatChanged));
                }
                self.format = Some(format);
                self.before.clear();
                Ok(None)
            }
            Message::Audio(samples) => self.on_audio(&samples, now),
        }
    }

    fn on_audio(&mut self, samples: &[f32], now: Duration) -> Result<Option<Stop>> {
        let Some(format) = self.format else {
            return Err(Error::Protocol("audio before its format".into()));
        };
        if let (Some(wav), Some(last)) = (&self.wav, self.audio_at) {
            let pause = now.saturating_sub(last);
            if pause >= BREAK {
                self.breaks.push((wav.frames(), pause));
            }
        }
        self.audio_at = Some(now);
        let channels = usize::from(format.channels);
        // Decide in steps of about 50 ms, however large the messages are.
        let step = ((format.sample_rate as usize / 20).max(1)) * channels;
        let silence_frames = self.frames_in(self.settings.silence, format);
        let most_frames = self.frames_in(self.settings.max_length, format);
        for chunk in samples.chunks(step) {
            let loud = chunk
                .iter()
                .any(|sample| sample.abs() > self.settings.threshold);
            let frames = (chunk.len() / channels) as u64;
            match &mut self.wav {
                None if loud => {
                    let mut wav =
                        WavWriter::create(&self.path, format.sample_rate, format.channels)?;
                    let before: Vec<f32> = self.before.drain(..).collect();
                    wav.write(&before)?;
                    wav.write(chunk)?;
                    self.loud_until = wav.frames();
                    self.quiet_frames = 0;
                    self.loud_at = now;
                    self.wav = Some(wav);
                }
                None => {
                    self.before.extend(chunk);
                    let keep = self.frames_in(self.settings.pre_roll, format) as usize * channels;
                    let extra = self.before.len().saturating_sub(keep);
                    // Whole frames only, so that the channels stay in place.
                    self.before.drain(..extra - extra % channels);
                }
                Some(wav) => {
                    wav.write(chunk)?;
                    if loud {
                        self.loud_until = wav.frames();
                        self.quiet_frames = 0;
                        self.loud_at = now;
                    } else {
                        self.quiet_frames += frames;
                    }
                    if wav.frames() >= most_frames || wav.frames_left() < frames.max(1) {
                        return Ok(Some(Stop::MaxLength));
                    }
                    if self.quiet_frames >= silence_frames {
                        return Ok(Some(Stop::Silence));
                    }
                }
            }
        }
        Ok(None)
    }

    /// Checks that depend on the clock alone, for when no audio arrives.
    fn on_tick(&mut self, now: Duration) -> Result<Option<Stop>> {
        if self.wav.is_none() {
            if now >= self.settings.start_timeout {
                return Err(Error::NoSound(format!(
                    "no sound arrived within {}",
                    human(self.settings.start_timeout)
                )));
            }
            return Ok(None);
        }
        // The helper normally keeps delivering silence, which `on_audio`
        // counts. This covers a browser that closed its sound output.
        let grace = Duration::from_secs(2);
        if now.saturating_sub(self.loud_at) >= self.settings.silence + grace {
            return Ok(Some(Stop::Silence));
        }
        Ok(None)
    }

    fn on_program_end(&mut self) -> Result<Stop> {
        if self.wav.is_none() {
            return Err(Error::NoSound(
                "the browser was closed before any sound played".to_owned(),
            ));
        }
        Ok(Stop::ProgramEnded)
    }

    fn closed(&self, detail: &str) -> Error {
        let mut message = "the recorder stopped unexpectedly".to_owned();
        if self.wav.is_some() {
            message.push_str(&format!(" after {}", human(self.recorded())));
        }
        if !detail.is_empty() {
            message.push_str(&format!(" ({detail})"));
        }
        Error::Helper(message)
    }

    fn finish(self, stop: Stop) -> Result<Recording> {
        let (Some(wav), Some(format)) = (self.wav, self.format) else {
            return Err(Error::NoSound("nothing was recorded".to_owned()));
        };
        let tail = (self.settings.tail.as_secs_f64() * f64::from(format.sample_rate)) as u64;
        let frames = wav.finish(Some(self.loud_until + tail))?;
        let mut breaks = self.breaks;
        breaks.retain(|(frame, _)| *frame < frames);
        Ok(Recording {
            path: self.path,
            sample_rate: format.sample_rate,
            channels: format.channels,
            duration: Duration::from_secs_f64(frames as f64 / f64::from(format.sample_rate)),
            stop,
            breaks,
        })
    }
}

/// `1:02:03` or `2:03`.
pub fn human(time: Duration) -> String {
    let seconds = time.as_secs();
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

/// Records what `events` delivers into the WAV file `path` until it ends.
///
/// `on_progress` is called about twice a second.
pub fn record(
    events: &Receiver<Event>,
    path: &Path,
    settings: &Settings,
    on_progress: impl FnMut(&Progress),
) -> Result<Recording> {
    record_watched(events, path, settings, on_progress, |_| Ok(Next::Continue))
}

/// Like [`record`], and tells `watch` how far the recording is, for every
/// message and at least four times a second. What `watch` is told about can
/// be read from the file right away, so that a long recording can be used
/// while it is still being made. `watch` must not wait for anything: the
/// sound keeps arriving. It can end the recording with [`Next::Stop`], and
/// an error it returns ends it as a failure.
///
/// The finished recording can be a little shorter than what `watch` was
/// last told: the silence at its end is taken off.
pub fn record_watched(
    events: &Receiver<Event>,
    path: &Path,
    settings: &Settings,
    mut on_progress: impl FnMut(&Progress),
    mut watch: impl FnMut(&Reach<'_>) -> Result<Next>,
) -> Result<Recording> {
    let started = Instant::now();
    let mut gate = Gate::new(path, settings);
    let mut reported = Duration::ZERO;
    let stop = loop {
        let stop = match events.recv_timeout(Duration::from_millis(250)) {
            Ok(Event::Message(message)) => gate.on_message(message, started.elapsed())?,
            Ok(Event::Closed(detail)) => return Err(gate.closed(&detail)),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return Err(gate.closed("")),
        };
        if let Some(stop) = stop {
            break stop;
        }
        let now = started.elapsed();
        if let Some(stop) = gate.on_tick(now)? {
            break stop;
        }
        gate.flush()?;
        let next = watch(&Reach {
            frames: gate.frames(),
            breaks: &gate.breaks,
        })?;
        if next == Next::Stop && gate.frames() > 0 {
            break Stop::Asked;
        }
        if now.saturating_sub(reported) >= Duration::from_millis(500) {
            reported = now;
            on_progress(&gate.progress(now));
        }
    };
    gate.finish(stop)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    const RATE: u32 = 8_000;

    fn format() -> Message {
        Message::Format(Format {
            sample_rate: RATE,
            channels: 2,
        })
    }

    fn sound(seconds: f64) -> Message {
        Message::Audio(vec![0.5; (seconds * f64::from(RATE)) as usize * 2])
    }

    fn silence(seconds: f64) -> Message {
        Message::Audio(vec![0.0; (seconds * f64::from(RATE)) as usize * 2])
    }

    fn settings() -> Settings {
        Settings {
            silence: Duration::from_secs(5),
            start_timeout: Duration::from_secs(60),
            max_length: Duration::from_secs(600),
            ..Settings::default()
        }
    }

    struct Run {
        gate: Gate,
        _dir: tempfile::TempDir,
    }

    fn run(settings: &Settings) -> Run {
        let dir = tempfile::tempdir().unwrap();
        Run {
            gate: Gate::new(&dir.path().join("r.wav"), settings),
            _dir: dir,
        }
    }

    /// Feeds messages; returns the stop reason if one of them ended the recording.
    fn feed(gate: &mut Gate, messages: Vec<Message>) -> Option<Stop> {
        for message in messages {
            if let Some(stop) = gate.on_message(message, Duration::ZERO).unwrap() {
                return Some(stop);
            }
        }
        None
    }

    fn seconds(recording: &Recording) -> f64 {
        recording.duration.as_secs_f64()
    }

    #[test]
    fn starts_at_the_first_sound_and_stops_after_lasting_silence() {
        let mut run = run(&settings());
        let stop = feed(
            &mut run.gate,
            vec![
                Message::Info("listening".into()),
                format(),
                silence(20.0),
                sound(3.0),
                silence(2.0), // a pause, shorter than the limit
                sound(1.0),
                silence(30.0),
                sound(9.0), // never reached
            ],
        );
        assert_eq!(stop, Some(Stop::Silence));
        let recording = run.gate.finish(Stop::Silence).unwrap();
        // 0.3 s before the first sound, 3 + 2 + 1 s, 0.5 s after the last.
        assert!((seconds(&recording) - 6.8).abs() < 0.11, "{recording:?}");
        assert_eq!((recording.sample_rate, recording.channels), (RATE, 2));
        let size = std::fs::metadata(&recording.path).unwrap().len();
        assert_eq!(
            size,
            44 + (recording.duration.as_secs_f64() * f64::from(RATE)).round() as u64 * 4
        );
    }

    #[test]
    fn a_quiet_page_is_not_a_recording() {
        let mut run = run(&settings());
        assert_eq!(feed(&mut run.gate, vec![format(), silence(50.0)]), None);
        assert_eq!(run.gate.progress(Duration::ZERO).stage, Stage::Waiting);
        // The pre-roll buffer does not grow with the wait.
        assert!(run.gate.before.len() <= (RATE as usize * 3 / 10) * 2);
        assert_eq!(run.gate.on_tick(Duration::from_secs(59)).unwrap(), None);
        let error = run.gate.on_tick(Duration::from_secs(60)).unwrap_err();
        assert!(matches!(error, Error::NoSound(_)), "{error}");
        assert!(error.to_string().contains("within 1:00"), "{error}");

        let mut run = self::run(&settings());
        feed(&mut run.gate, vec![format(), silence(1.0)]);
        let error = run
            .gate
            .on_message(Message::Ended, Duration::ZERO)
            .unwrap_err();
        assert!(
            error.to_string().contains("closed before any sound"),
            "{error}"
        );
    }

    #[test]
    fn closing_the_browser_keeps_what_was_recorded() {
        let mut run = run(&settings());
        let stop = feed(
            &mut run.gate,
            vec![format(), sound(4.0), silence(1.0), Message::Ended],
        );
        assert_eq!(stop, Some(Stop::ProgramEnded));
        let recording = run.gate.finish(Stop::ProgramEnded).unwrap();
        assert!((seconds(&recording) - 4.5).abs() < 0.11, "{recording:?}");
    }

    #[test]
    fn the_length_limit_ends_a_recording() {
        let limits = Settings {
            max_length: Duration::from_secs(10),
            ..settings()
        };
        let mut run = run(&limits);
        assert_eq!(
            feed(&mut run.gate, vec![format(), sound(25.0)]),
            Some(Stop::MaxLength)
        );
        let recording = run.gate.finish(Stop::MaxLength).unwrap();
        assert!((seconds(&recording) - 10.0).abs() < 0.11, "{recording:?}");
    }

    #[test]
    fn silence_is_also_noticed_when_no_audio_arrives_at_all() {
        let mut run = run(&settings());
        run.gate.on_message(format(), Duration::ZERO).unwrap();
        run.gate
            .on_message(sound(1.0), Duration::from_secs(100))
            .unwrap();
        assert_eq!(run.gate.on_tick(Duration::from_secs(104)).unwrap(), None);
        assert_eq!(
            run.gate.on_tick(Duration::from_secs(107)).unwrap(),
            Some(Stop::Silence)
        );
    }

    #[test]
    fn a_new_format_restarts_the_wait_or_ends_the_recording() {
        let other = Message::Format(Format {
            sample_rate: 44_100,
            channels: 2,
        });
        // While waiting, the new format is simply used.
        let mut run = run(&settings());
        feed(&mut run.gate, vec![format(), silence(1.0), other.clone()]);
        assert!(run.gate.before.is_empty());
        let loud = Message::Audio(vec![0.5; 44_100 * 2]);
        assert_eq!(
            feed(&mut run.gate, vec![loud, Message::Ended]),
            Some(Stop::ProgramEnded)
        );
        let recording = run.gate.finish(Stop::ProgramEnded).unwrap();
        assert_eq!(recording.sample_rate, 44_100);

        // Midway, the recording ends with what it has.
        let mut run = self::run(&settings());
        let stop = feed(&mut run.gate, vec![format(), sound(2.0), format(), other]);
        assert_eq!(stop, Some(Stop::FormatChanged));
    }

    #[test]
    fn helper_failures_are_reported_with_their_reason() {
        let mut run = run(&settings());
        let error = run
            .gate
            .on_message(
                Message::Error("the tap could not be created (-1)".into()),
                Duration::ZERO,
            )
            .unwrap_err();
        assert!(
            error.to_string().contains("could not be created"),
            "{error}"
        );
        assert!(
            run.gate.on_message(sound(1.0), Duration::ZERO).is_err(),
            "audio needs a format"
        );

        feed(&mut run.gate, vec![format(), sound(65.0)]);
        let error = run.gate.closed("broken pipe").to_string();
        assert!(
            error.contains("unexpectedly after 1:05 (broken pipe)"),
            "{error}"
        );
    }

    #[test]
    fn record_drives_the_gate_from_a_channel() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.wav");
        let (sender, receiver) = channel();
        for message in [format(), silence(1.0), sound(2.0), silence(6.0)] {
            sender.send(Event::Message(message)).unwrap();
        }
        let recording = record(&receiver, &path, &settings(), |_| {}).unwrap();
        assert_eq!(recording.stop, Stop::Silence);
        assert!((seconds(&recording) - 2.8).abs() < 0.11, "{recording:?}");

        // A stream that just ends is a failure, not a short recording.
        let (sender, receiver) = channel();
        sender.send(Event::Message(format())).unwrap();
        sender.send(Event::Message(sound(1.0))).unwrap();
        sender.send(Event::Closed(String::new())).unwrap();
        let error = record(&receiver, &path, &settings(), |_| {}).unwrap_err();
        assert!(matches!(error, Error::Helper(_)), "{error}");
        drop(sender);
    }

    #[test]
    fn a_watcher_can_read_what_was_recorded_so_far() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.wav");
        let (sender, receiver) = channel();
        for message in [format(), sound(2.0), sound(1.0), silence(6.0), sound(1.0)] {
            sender.send(Event::Message(message)).unwrap();
        }
        let mut reached = Vec::new();
        let recording = record_watched(
            &receiver,
            &path,
            &settings(),
            |_| {},
            |reach| {
                let in_file = std::fs::metadata(&path).map_or(0, |meta| meta.len());
                reached.push((reach.frames, in_file));
                Ok(Next::Continue)
            },
        )
        .unwrap();
        assert_eq!(recording.stop, Stop::Silence);
        let rate = u64::from(RATE);
        // Before any sound, after two seconds, after three. The message
        // that ended the recording is not reported.
        assert_eq!(
            reached,
            [
                (0, 0),
                (rate * 2, 44 + rate * 2 * 4),
                (rate * 3, 44 + rate * 3 * 4)
            ]
        );

        // A watcher that fails ends the recording.
        let (sender, receiver) = channel();
        for message in [format(), sound(1.0)] {
            sender.send(Event::Message(message)).unwrap();
        }
        let error = record_watched(
            &receiver,
            &path,
            &settings(),
            |_| {},
            |_| Err(Error::Tracks("no room".to_owned())),
        )
        .unwrap_err();
        assert!(matches!(error, Error::Tracks(_)), "{error}");

        // A watcher that has enough ends it for good, once there is sound.
        let (sender, receiver) = channel();
        for message in [format(), silence(1.0), sound(2.0), sound(3.0), sound(4.0)] {
            sender.send(Event::Message(message)).unwrap();
        }
        let recording = record_watched(
            &receiver,
            &path,
            &settings(),
            |_| {},
            |reach| {
                Ok(if reach.frames >= rate * 4 {
                    Next::Stop
                } else {
                    Next::Continue
                })
            },
        )
        .unwrap();
        assert_eq!(recording.stop, Stop::Asked);
        assert!((seconds(&recording) - 5.3).abs() < 0.11, "{recording:?}");
        drop(sender);
    }

    #[test]
    fn a_pause_in_delivery_is_noted() {
        let mut run = run(&settings());
        let at = |seconds: u64| Duration::from_secs(seconds);
        let gate = &mut run.gate;
        gate.on_message(format(), at(0)).unwrap();
        // Before the recording starts, pauses mean nothing.
        gate.on_message(silence(1.0), at(0)).unwrap();
        gate.on_message(sound(2.0), at(9)).unwrap();
        gate.on_message(sound(2.0), at(9)).unwrap();
        // The source went away for four seconds; nothing was delivered.
        gate.on_message(sound(2.0), at(13)).unwrap();
        gate.on_message(silence(1.0), at(13)).unwrap();
        // A pause after the last sound falls off with the trailing silence.
        gate.on_message(silence(1.0), at(20)).unwrap();
        let recording = run.gate.finish(Stop::Silence).unwrap();
        // 0.3 s of the silence before, then 4 s of sound, then the pause.
        let frame = (4.3 * f64::from(RATE)) as u64;
        assert_eq!(recording.breaks, [(frame, Duration::from_secs(4))]);
    }

    #[test]
    fn durations_read_like_a_player() {
        assert_eq!(human(Duration::from_secs(59)), "0:59");
        assert_eq!(human(Duration::from_secs(2415)), "40:15");
        assert_eq!(human(Duration::from_secs(3723)), "1:02:03");
    }
}
