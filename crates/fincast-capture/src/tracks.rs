//! Cutting a long recording into the songs it holds, while it is made.
//!
//! A page that plays one thing after another (a mix, a playlist left
//! running) is recorded as one file. Two things tell where a song ends:
//!
//! * the short silence between two songs, and
//! * when the caller knows it, the moment the page moved on (see
//!   [`session`](crate::session)), which is only known to within some
//!   seconds: the silence nearest to it is the cut.
//!
//! A [`Cutter`] reads the file as it grows and writes every finished song to
//! a file of its own, so that a song can be used as soon as it is over.
//!
//! Nothing here uses a clock: positions are frames of the recording.

use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::wav::{HEADER_BYTES, header};
use crate::{Error, Result};

/// Loudness is judged in steps of this length.
const WINDOW: Duration = Duration::from_millis(20);
/// Shorter quiet stretches are not worth knowing about.
const SHORTEST_RUN: Duration = Duration::from_millis(100);

/// A stretch of silence, in frames; `end` is the first frame after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    /// First silent frame.
    pub start: u64,
    /// First frame after the silence.
    pub end: u64,
}

impl Run {
    fn frames(&self) -> u64 {
        self.end - self.start
    }

    fn middle(&self) -> u64 {
        self.start + self.frames() / 2
    }
}

/// Where a recording is loud and where it is silent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Survey {
    /// Frames per second.
    pub sample_rate: u32,
    /// Samples per frame.
    pub channels: u16,
    /// Frames looked at.
    pub frames: u64,
    /// Frames per loudness step.
    window: u64,
    /// Samples beyond this, of 16 bits, are audible.
    limit: i32,
    /// One entry per step: whether anything in it is audible. Only the last
    /// step can be shorter than `window`, and only at the end of the file.
    loud: Vec<bool>,
}

fn wrong(path: &Path, what: &str) -> Error {
    Error::Tracks(format!("{} {what}", path.display()))
}

/// Opens a WAV file this crate wrote or is writing. Returns the file, its
/// sample rate and channels, and the frames its header says it has (none
/// while it is being written).
fn open(path: &Path) -> Result<(File, u32, u16, u64)> {
    let context = || format!("could not read {}", path.display());
    let mut file = File::open(path).map_err(Error::io(context()))?;
    let mut head = [0u8; HEADER_BYTES as usize];
    file.read_exact(&mut head).map_err(Error::io(context()))?;
    let u16_at = |at: usize| u16::from_le_bytes([head[at], head[at + 1]]);
    let u32_at =
        |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let (channels, sample_rate, bits) = (u16_at(22), u32_at(24), u16_at(34));
    if &head[0..4] != b"RIFF"
        || &head[8..12] != b"WAVE"
        || &head[36..40] != b"data"
        || u16_at(20) != 1
        || bits != 16
        || channels == 0
        || sample_rate == 0
    {
        return Err(wrong(path, "is not a recording fincast made"));
    }
    let frames = u64::from(u32_at(40)) / (u64::from(channels) * 2);
    Ok((file, sample_rate, channels, frames))
}

fn frames_in(time: Duration, sample_rate: u32) -> u64 {
    (time.as_secs_f64() * f64::from(sample_rate)) as u64
}

impl Survey {
    fn empty(sample_rate: u32, channels: u16, threshold: f32) -> Survey {
        Survey {
            sample_rate,
            channels,
            frames: 0,
            window: frames_in(WINDOW, sample_rate).max(1),
            limit: (threshold.clamp(0.0, 1.0) * f32::from(i16::MAX)).round() as i32,
            loud: Vec::new(),
        }
    }

    /// Reads the finished WAV file `path` (one this crate wrote) and notes
    /// where it is louder than `threshold` (of full scale 1.0).
    pub fn of(path: &Path, threshold: f32) -> Result<Survey> {
        let (mut file, sample_rate, channels, frames) = open(path)?;
        let mut survey = Survey::empty(sample_rate, channels, threshold);
        survey.read(&mut file, path, frames, true)?;
        Ok(survey)
    }

    /// Looks at what `file` holds between the frames already looked at and
    /// `frames`: whole steps only, unless `to_the_end` says that the file
    /// will not grow any more.
    fn read(&mut self, file: &mut File, path: &Path, frames: u64, to_the_end: bool) -> Result<()> {
        let context = || format!("could not read {}", path.display());
        let frame_bytes = u64::from(self.channels) * 2;
        let mut take = frames.saturating_sub(self.frames);
        if !to_the_end {
            take -= take % self.window;
        }
        // A step that was cut short is never followed by another.
        if take == 0 || !self.frames.is_multiple_of(self.window) {
            return Ok(());
        }
        file.seek(SeekFrom::Start(HEADER_BYTES + self.frames * frame_bytes))
            .map_err(Error::io(context()))?;
        let step_bytes = (self.window * frame_bytes) as usize;
        // About a second at a time.
        let mut buffer = vec![0u8; step_bytes * 50];
        let mut left = take * frame_bytes;
        while left > 0 {
            let count = (left as usize).min(buffer.len());
            file.read_exact(&mut buffer[..count])
                .map_err(Error::io(context()))?;
            left -= count as u64;
            for step in buffer[..count].chunks(step_bytes) {
                let (samples, _) = step.as_chunks::<2>();
                self.loud.push(
                    samples
                        .iter()
                        .any(|sample| i32::from(i16::from_le_bytes(*sample)).abs() > self.limit),
                );
            }
        }
        self.frames += take;
        Ok(())
    }

    /// Forgets what lies beyond `frames`.
    fn keep(&mut self, frames: u64) {
        if frames < self.frames {
            self.frames = frames;
            self.loud.truncate(frames.div_ceil(self.window) as usize);
        }
    }

    /// Length of the recording.
    pub fn duration(&self) -> Duration {
        self.time(self.frames)
    }

    /// `frames` as time.
    pub fn time(&self, frames: u64) -> Duration {
        Duration::from_secs_f64(frames as f64 / f64::from(self.sample_rate))
    }

    /// `time` as frames.
    pub fn frames_in(&self, time: Duration) -> u64 {
        frames_in(time, self.sample_rate)
    }

    /// Every silence of at least a tenth of a second, in order.
    pub fn silences(&self) -> Vec<Run> {
        let shortest = self.frames_in(SHORTEST_RUN);
        let mut runs = Vec::new();
        let mut start = None;
        for (index, loud) in self.loud.iter().chain(std::iter::once(&true)).enumerate() {
            let at = (index as u64 * self.window).min(self.frames);
            match (loud, start) {
                (false, None) => start = Some(at),
                (true, Some(from)) => {
                    start = None;
                    if at - from >= shortest {
                        runs.push(Run {
                            start: from,
                            end: at,
                        });
                    }
                }
                _ => {}
            }
        }
        runs
    }

    /// The audible part of `[from, to)`: from the first loud step to the
    /// end of the last one. `None` when it is silent throughout.
    fn audible(&self, from: u64, to: u64) -> Option<(u64, u64)> {
        let first = (from / self.window) as usize;
        let last = (to.div_ceil(self.window) as usize).min(self.loud.len());
        let steps = self.loud.get(first..last)?;
        let start = steps.iter().position(|loud| *loud)?;
        let end = steps.iter().rposition(|loud| *loud)?;
        let start = ((first + start) as u64 * self.window).max(from);
        let end = ((first + end + 1) as u64 * self.window).min(to);
        (start < end).then_some((start, end))
    }
}

/// Where to cut, and how sure that is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cut {
    /// The frame the next song starts at.
    pub frame: u64,
    /// Whether a silence was found there. Without one the place is an
    /// estimate.
    pub at_silence: bool,
}

/// The cut for one page change.
///
/// `seen` is the position the recording had reached when the change became
/// known; the change itself happened up to `lag` earlier. `previous` is the
/// cut before this one. The longest silence in that stretch is taken for
/// the gap between the two songs (the latest one, when several are equally
/// long). Where there is none, the cut is `lag` before the change became
/// known.
///
/// A change that was known before the recording had anything in it cuts at
/// `previous`, and so does one with no room after it: the caller treats a
/// cut that repeats the previous one as none.
pub fn cut_for_change(
    seen: u64,
    previous: u64,
    silences: &[Run],
    survey: &Survey,
    lag: Duration,
) -> Cut {
    if seen == 0 {
        return Cut {
            frame: previous,
            at_silence: true,
        };
    }
    let lag = survey.frames_in(lag);
    // The page can be a moment ahead of the sound.
    let ahead = survey.frames_in(AHEAD);
    let from = seen.saturating_sub(lag).max(previous);
    let to = (seen + ahead).min(survey.frames);
    let overlap = |run: &Run| run.end.min(to).saturating_sub(run.start.max(from));
    let best = silences
        .iter()
        .filter(|run| overlap(run) > 0 && run.middle() > previous)
        .max_by_key(|run| (overlap(run), run.start));
    match best {
        Some(run) => Cut {
            // Inside the stretch the change can have happened in.
            frame: run
                .middle()
                .clamp(from.max(previous + 1), to.max(previous + 1)),
            at_silence: true,
        },
        None => Cut {
            frame: seen.saturating_sub(lag).max(previous),
            at_silence: false,
        },
    }
}

/// How far the page can be ahead of the sound: a change that became known
/// at some position is judged once the recording is this much further.
pub const AHEAD: Duration = Duration::from_millis(500);

/// One song, in a file of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    /// The WAV file.
    pub path: PathBuf,
    /// Its length.
    pub duration: Duration,
    /// Where it starts in the recording.
    pub starts_at: Duration,
}

/// How pieces are trimmed and which are kept.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Trim {
    /// Silence kept before the first sound of a piece.
    pub lead: Duration,
    /// Silence kept after its last sound.
    pub tail: Duration,
    /// Pieces with less sound than this are left out.
    pub shortest: Duration,
}

impl Default for Trim {
    fn default() -> Trim {
        Trim {
            lead: Duration::from_millis(200),
            tail: Duration::from_millis(500),
            shortest: Duration::from_secs(5),
        }
    }
}

/// Cuts songs out of a recording while it is still being made.
///
/// The recording is a WAV file another part of this crate is writing.
/// [`follow`](Cutter::follow) reads what it gained, and
/// [`cut`](Cutter::cut) closes the song that was playing: what lies between
/// the previous cut and this one is written to a file of its own, trimmed to
/// its sound. Where to cut is the caller's decision;
/// [`cut_for_change`](Cutter::cut_for_change) and
/// [`silence_cuts`](Cutter::silence_cuts) propose places.
#[derive(Debug)]
pub struct Cutter {
    source: PathBuf,
    dir: PathBuf,
    threshold: f32,
    trim: Trim,
    /// The recording and what is known about it, once it exists.
    reading: Option<(File, Survey)>,
    /// Where the song being recorded starts.
    previous: u64,
    /// Files written so far.
    pieces: usize,
    /// Loudness steps looked at for [`silence_cuts`](Cutter::silence_cuts).
    scanned: usize,
    /// Where the silence at the end of what was looked at begins.
    quiet_since: Option<u64>,
    /// Pauses in delivery looked at.
    breaks: usize,
    /// Places to cut that were found and not handed out yet.
    due: Vec<u64>,
}

impl Cutter {
    /// A cutter for the recording `source` (which need not exist yet) that
    /// writes `piece-0001.wav`, `piece-0002.wav`, ... to `dir`. Samples
    /// louder than `threshold` (of full scale 1.0) count as sound.
    pub fn new(source: &Path, dir: &Path, threshold: f32, trim: Trim) -> Cutter {
        Cutter {
            source: source.to_owned(),
            dir: dir.to_owned(),
            threshold,
            trim,
            reading: None,
            previous: 0,
            pieces: 0,
            scanned: 0,
            quiet_since: None,
            breaks: 0,
            due: Vec::new(),
        }
    }

    /// Reads on, now that the recording has `frames` frames in its file.
    pub fn follow(&mut self, frames: u64) -> Result<()> {
        self.read_to(frames, false)
    }

    /// Reads to the end of the finished recording, which has `frames`
    /// frames. Whatever was read beyond that (silence the recorder took
    /// off the end again) is forgotten.
    pub fn end(&mut self, frames: u64) -> Result<()> {
        self.read_to(frames, true)?;
        if let Some((_, survey)) = &mut self.reading {
            survey.keep(frames);
            self.previous = self.previous.min(survey.frames);
        }
        Ok(())
    }

    fn read_to(&mut self, frames: u64, whole: bool) -> Result<()> {
        if frames == 0 {
            return Ok(());
        }
        if self.reading.is_none() {
            let (file, sample_rate, channels, _) = open(&self.source)?;
            let survey = Survey::empty(sample_rate, channels, self.threshold);
            self.reading = Some((file, survey));
        }
        let source = &self.source;
        match &mut self.reading {
            Some((file, survey)) => survey.read(file, source, frames, whole),
            None => Ok(()),
        }
    }

    fn survey(&self) -> Option<&Survey> {
        self.reading.as_ref().map(|(_, survey)| survey)
    }

    /// Frames read so far.
    pub fn frames(&self) -> u64 {
        self.survey().map_or(0, |survey| survey.frames)
    }

    /// Where the song being recorded starts: the last cut.
    pub fn start(&self) -> u64 {
        self.previous
    }

    /// `time` as frames of this recording; 0 before it has any.
    pub fn frames_in(&self, time: Duration) -> u64 {
        self.survey().map_or(0, |survey| survey.frames_in(time))
    }

    /// `frames` of this recording as time.
    pub fn time(&self, frames: u64) -> Duration {
        self.survey()
            .map_or(Duration::ZERO, |survey| survey.time(frames))
    }

    /// Where to cut for a page change that became known when the recording
    /// had `seen` frames and happened up to `lag` earlier: see
    /// [`cut_for_change`]. Judge a change once [`frames`](Cutter::frames)
    /// is [`AHEAD`] past `seen`, or the recording is over.
    pub fn cut_for_change(&self, seen: u64, lag: Duration) -> Cut {
        match self.survey() {
            Some(survey) => cut_for_change(seen, self.previous, &survey.silences(), survey, lag),
            None => Cut {
                frame: self.previous,
                at_silence: seen == 0,
            },
        }
    }

    /// For recordings where nothing else tells the songs apart: the places
    /// to cut that became known since the last call, in order. These are
    /// the middle of every silence of at least `gap` that sound has followed,
    /// and every one of `breaks` (the recorder's list of places where the
    /// sound source stopped delivering) that lasted as long.
    pub fn silence_cuts(&mut self, gap: Duration, breaks: &[(u64, Duration)]) -> Vec<u64> {
        let Some((_, survey)) = &self.reading else {
            return Vec::new();
        };
        let least = survey.frames_in(gap).max(survey.frames_in(SHORTEST_RUN));
        for (index, loud) in survey.loud.iter().enumerate().skip(self.scanned) {
            let at = index as u64 * survey.window;
            match (loud, self.quiet_since) {
                (false, None) => self.quiet_since = Some(at),
                (true, Some(from)) => {
                    self.quiet_since = None;
                    // A silence at the very start separates nothing.
                    if at - from >= least && from > 0 {
                        self.due.push(from + (at - from) / 2);
                    }
                }
                _ => {}
            }
        }
        self.scanned = self.scanned.max(survey.loud.len());
        for (frame, pause) in breaks.iter().skip(self.breaks) {
            if *pause >= gap && *frame > 0 {
                self.due.push(*frame);
            }
        }
        self.breaks = self.breaks.max(breaks.len());
        self.due.sort_unstable();
        self.due.dedup();
        let (frames, previous) = (survey.frames, self.previous);
        let ready = self.due.partition_point(|frame| *frame <= frames);
        self.due
            .drain(..ready)
            .filter(|frame| *frame > previous)
            .collect()
    }

    /// Ends the song that is being recorded at `frame` (not before the
    /// previous cut, not beyond what was read). Its sound goes to the next
    /// `piece-NNNN.wav`, with a little silence around it. `None` when the
    /// stretch holds less sound than is worth keeping.
    pub fn cut(&mut self, frame: u64) -> Result<Option<Piece>> {
        let Some((file, survey)) = &mut self.reading else {
            return Ok(None);
        };
        let (from, to) = (self.previous, frame.clamp(self.previous, survey.frames));
        self.previous = to;
        let Some((first, last)) = survey.audible(from, to) else {
            return Ok(None);
        };
        if last - first < survey.frames_in(self.trim.shortest) {
            return Ok(None);
        }
        let start = first
            .saturating_sub(survey.frames_in(self.trim.lead))
            .max(from);
        let end = (last + survey.frames_in(self.trim.tail)).min(to);
        let frame_bytes = u64::from(survey.channels) * 2;
        let path = self.dir.join(format!("piece-{:04}.wav", self.pieces + 1));
        let context = || format!("could not write {}", path.display());
        let bytes = (end - start) * frame_bytes;
        let mut out = BufWriter::new(File::create(&path).map_err(Error::io(context()))?);
        out.write_all(&header(survey.sample_rate, survey.channels, bytes as u32))
            .map_err(Error::io(context()))?;
        file.seek(SeekFrom::Start(HEADER_BYTES + start * frame_bytes))
            .map_err(Error::io(context()))?;
        let copied =
            std::io::copy(&mut (&mut *file).take(bytes), &mut out).map_err(Error::io(context()))?;
        if copied != bytes {
            return Err(wrong(&self.source, "is shorter than what was read of it"));
        }
        out.flush().map_err(Error::io(context()))?;
        self.pieces += 1;
        Ok(Some(Piece {
            path,
            duration: survey.time(end - start),
            starts_at: survey.time(start),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wav::WavWriter;

    const RATE: u32 = 8_000;

    fn seconds(time: f64) -> u64 {
        (time * f64::from(RATE)) as u64
    }

    /// A stereo recording made of `(seconds, loud)` stretches.
    fn recording(dir: &Path, parts: &[(f64, bool)]) -> PathBuf {
        let path = dir.join("long.wav");
        let mut wav = WavWriter::create(&path, RATE, 2).unwrap();
        for (length, loud) in parts {
            let level = if *loud { 0.4 } else { 0.0 };
            wav.write(&vec![level; seconds(*length) as usize * 2])
                .unwrap();
        }
        wav.finish(None).unwrap();
        path
    }

    fn near(frames: u64, time: f64) -> bool {
        (frames as f64 / f64::from(RATE) - time).abs() < 0.05
    }

    #[test]
    fn a_survey_finds_the_silences() {
        let dir = tempfile::tempdir().unwrap();
        let path = recording(
            dir.path(),
            &[
                (10.0, true),
                (1.5, false),
                (20.0, true),
                (0.05, false), // too short to count
                (5.0, true),
                (3.0, false),
            ],
        );
        let survey = Survey::of(&path, 0.001).unwrap();
        assert_eq!((survey.sample_rate, survey.channels), (RATE, 2));
        assert!((survey.duration().as_secs_f64() - 39.55).abs() < 0.01);
        let silences = survey.silences();
        assert_eq!(silences.len(), 2, "{silences:?}");
        assert!(near(silences[0].start, 10.0) && near(silences[0].end, 11.5));
        assert!(near(silences[1].start, 36.55) && near(silences[1].end, 39.55));
    }

    const LAG: Duration = Duration::from_secs(17);

    /// A cutter that has read all of the finished recording `path`.
    fn cutter(path: &Path, out: &Path) -> Cutter {
        let frames = Survey::of(path, 0.001).unwrap().frames;
        let mut cutter = Cutter::new(path, out, 0.001, Trim::default());
        cutter.end(frames).unwrap();
        cutter
    }

    #[test]
    fn a_page_change_cuts_at_the_silence_before_it() {
        let dir = tempfile::tempdir().unwrap();
        // Song one has a pause of its own, shorter than the gap between songs.
        let path = recording(
            dir.path(),
            &[
                (30.0, true),
                (0.6, false),
                (20.0, true),
                (1.2, false), // the gap: 50.6 to 51.8
                (60.0, true),
            ],
        );
        let cutter = cutter(&path, dir.path());
        let first = cutter.cut_for_change(0, LAG);
        assert_eq!(first.frame, 0, "known before any sound: the start");
        // The change became known 12 seconds into the second song.
        let cut = cutter.cut_for_change(seconds(63.8), LAG);
        assert!(cut.at_silence);
        assert!(near(cut.frame, 51.2), "{cut:?}");
    }

    #[test]
    fn of_two_equal_silences_the_later_one_is_the_cut() {
        let dir = tempfile::tempdir().unwrap();
        let path = recording(
            dir.path(),
            &[
                (20.0, true),
                (1.0, false),
                (8.0, true),
                (1.0, false),
                (30.0, true),
            ],
        );
        let cut = cutter(&path, dir.path()).cut_for_change(seconds(35.0), LAG);
        assert!(near(cut.frame, 29.5), "{cut:?}");
    }

    #[test]
    fn without_a_silence_the_cut_is_an_estimate() {
        let dir = tempfile::tempdir().unwrap();
        let path = recording(dir.path(), &[(120.0, true)]);
        let mut cutter = cutter(&path, dir.path());
        let first = cutter.cut_for_change(seconds(40.0), LAG);
        assert!(!first.at_silence);
        assert!(near(first.frame, 23.0), "{first:?}");
        assert!(cutter.cut(first.frame).unwrap().is_some());
        // A second change right after the first has a second of its own.
        let second = cutter.cut_for_change(seconds(41.0), LAG);
        assert!(near(second.frame, 24.0), "{second:?}");
        assert!(cutter.cut(second.frame).unwrap().is_none(), "a scrap");
        let third = cutter.cut_for_change(seconds(100.0), LAG);
        assert!(near(third.frame, 83.0), "{third:?}");
    }

    #[test]
    fn a_silence_is_only_used_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = recording(dir.path(), &[(20.0, true), (2.0, false), (40.0, true)]);
        let mut cutter = cutter(&path, dir.path());
        // Two changes became known within the same stretch.
        let first = cutter.cut_for_change(seconds(25.0), LAG);
        assert!(near(first.frame, 21.0), "{first:?}");
        cutter.cut(first.frame).unwrap();
        // The second repeats the first: to the caller that is no cut.
        let second = cutter.cut_for_change(seconds(30.0), LAG);
        assert_eq!(second.frame, cutter.start(), "{second:?}");
    }

    #[test]
    fn silences_alone_cut_where_they_are_long_enough() {
        let dir = tempfile::tempdir().unwrap();
        let path = recording(
            dir.path(),
            &[
                (0.5, false), // at the start: separates nothing
                (20.0, true),
                (0.4, false), // a pause inside a song
                (10.0, true),
                (1.5, false),
                (25.0, true),
                (2.0, false), // at the end: separates nothing
            ],
        );
        let mut cutter = cutter(&path, dir.path());
        let frames = cutter.silence_cuts(
            Duration::from_secs(1),
            &[
                (seconds(45.0), Duration::from_secs(3)),
                (seconds(50.0), Duration::from_millis(200)),
            ],
        );
        assert_eq!(frames.len(), 2, "{frames:?}");
        assert!(near(frames[0], 31.65), "{frames:?}");
        assert_eq!(frames[1], seconds(45.0), "where the source paused");
        // Asked again, there is nothing new.
        assert!(cutter.silence_cuts(Duration::from_secs(1), &[]).is_empty());
    }

    #[test]
    fn pieces_are_trimmed_and_scraps_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = recording(
            dir.path(),
            &[
                (12.0, true),
                (2.0, false),
                (3.0, true), // a scrap: under five seconds
                (2.0, false),
                (9.0, true),
                (4.0, false),
            ],
        );
        let out = tempfile::tempdir().unwrap();
        let mut cutter = cutter(&path, out.path());
        // The first song: all of it and half a second of what follows.
        let first = cutter.cut(seconds(13.0)).unwrap().unwrap();
        assert!((first.duration.as_secs_f64() - 12.5).abs() < 0.05);
        assert_eq!(first.starts_at, Duration::ZERO);
        // A cut that repeats the one before closes nothing.
        assert!(cutter.cut(seconds(13.0)).unwrap().is_none());
        assert!(cutter.cut(seconds(18.0)).unwrap().is_none(), "the scrap");
        let second = cutter.cut(seconds(30.0)).unwrap().unwrap();
        assert!((second.duration.as_secs_f64() - 9.7).abs() < 0.05);
        assert!((second.starts_at.as_secs_f64() - 18.8).abs() < 0.05);
        // Only silence is left.
        assert!(cutter.cut(u64::MAX).unwrap().is_none());
        assert_eq!(cutter.start(), cutter.frames());

        // Each piece is a complete WAV file with the same format.
        let piece = Survey::of(&second.path, 0.001).unwrap();
        assert_eq!((piece.sample_rate, piece.channels), (RATE, 2));
        assert_eq!(piece.duration(), second.duration);
        let size = std::fs::metadata(&second.path).unwrap().len();
        assert_eq!(size, 44 + piece.frames * 4);
        assert!(second.path.ends_with("piece-0002.wav"));
    }

    #[test]
    fn songs_are_cut_out_while_the_recording_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("long.wav");
        let out = tempfile::tempdir().unwrap();
        let mut cutter = Cutter::new(&path, out.path(), 0.001, Trim::default());
        let gap = Duration::from_secs(1);
        // Nothing recorded yet: nothing to read, nothing to cut.
        cutter.follow(0).unwrap();
        assert!(cutter.silence_cuts(gap, &[]).is_empty());
        assert!(cutter.cut(seconds(5.0)).unwrap().is_none());

        let mut wav = WavWriter::create(&path, RATE, 2).unwrap();
        let mut add = |wav: &mut WavWriter, length: f64, loud: bool| {
            let level = if loud { 0.4 } else { 0.0 };
            wav.write(&vec![level; seconds(length) as usize * 2])
                .unwrap();
            wav.flush().unwrap();
            cutter.follow(wav.frames()).unwrap();
            cutter.silence_cuts(gap, &[])
        };
        assert!(add(&mut wav, 12.0, true).is_empty());
        // The silence is not over yet: it could be the end.
        assert!(add(&mut wav, 2.0, false).is_empty());
        // Half a step more than whole steps, to see that nothing is lost.
        let cuts = add(&mut wav, 3.005, true);
        assert_eq!(cuts.len(), 1, "{cuts:?}");
        assert!(near(cuts[0], 13.0), "{cuts:?}");
        let first = cutter.cut(cuts[0]).unwrap().unwrap();
        assert!((first.duration.as_secs_f64() - 12.5).abs() < 0.05);
        assert!(first.path.ends_with("piece-0001.wav"));
        assert_eq!(Survey::of(&first.path, 0.001).unwrap().silences().len(), 1);

        // The recorder takes the silence off the end again.
        wav.write(&vec![0.4; seconds(6.0) as usize * 2]).unwrap();
        wav.write(&vec![0.0; seconds(8.0) as usize * 2]).unwrap();
        wav.flush().unwrap();
        cutter.follow(wav.frames()).unwrap();
        let frames = wav.finish(Some(seconds(21.505))).unwrap();
        cutter.end(frames).unwrap();
        assert_eq!(cutter.frames(), frames);
        assert!(cutter.silence_cuts(gap, &[]).is_empty());
        let rest = cutter.cut(u64::MAX).unwrap().unwrap();
        // From shortly before 14.0 to the end at 21.505.
        assert!(
            (rest.duration.as_secs_f64() - 7.705).abs() < 0.05,
            "{rest:?}"
        );
        assert!((rest.starts_at.as_secs_f64() - 13.8).abs() < 0.05);
    }

    #[test]
    fn a_file_that_is_not_a_recording_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.wav");
        std::fs::write(&path, vec![0u8; 100]).unwrap();
        let error = Survey::of(&path, 0.001).unwrap_err();
        assert!(error.to_string().contains("is not a recording"), "{error}");
        assert!(Survey::of(&dir.path().join("none.wav"), 0.001).is_err());
    }
}
