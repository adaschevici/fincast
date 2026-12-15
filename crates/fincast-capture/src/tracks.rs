//! Cutting one long recording into the songs it holds.
//!
//! A page that plays one thing after another (a mix, a playlist left
//! running) is recorded as one file. Two things tell where a song ends:
//!
//! * the short silence between two songs, and
//! * when the caller knows it, the moment the page moved on (see
//!   [`session`](crate::session)), which is only known to within some
//!   seconds: the silence nearest to it is the cut.
//!
//! Nothing here uses a clock: positions are frames of the recording.

use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::wav::header;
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
    /// Frames in the file.
    pub frames: u64,
    /// Frames per loudness step.
    window: u64,
    /// One entry per step: whether anything in it is audible.
    loud: Vec<bool>,
}

fn wrong(path: &Path, what: &str) -> Error {
    Error::Tracks(format!("{} {what}", path.display()))
}

/// Reads the header of a WAV file this crate wrote.
fn open(path: &Path) -> Result<(BufReader<File>, u32, u16, u64)> {
    let context = || format!("could not read {}", path.display());
    let mut file = BufReader::new(File::open(path).map_err(Error::io(context()))?);
    let mut head = [0u8; 44];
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
    /// Reads the WAV file `path` (one this crate wrote) and notes where it
    /// is louder than `threshold` (of full scale 1.0).
    pub fn of(path: &Path, threshold: f32) -> Result<Survey> {
        let (mut file, sample_rate, channels, frames) = open(path)?;
        let window = frames_in(WINDOW, sample_rate).max(1);
        let limit = (threshold.clamp(0.0, 1.0) * f32::from(i16::MAX)).round() as i32;
        let step_bytes = window as usize * usize::from(channels) * 2;
        let mut buffer = vec![0u8; step_bytes];
        let mut loud = Vec::with_capacity((frames / window + 1) as usize);
        let mut left = frames * u64::from(channels) * 2;
        while left > 0 {
            let take = (left as usize).min(step_bytes);
            file.read_exact(&mut buffer[..take])
                .map_err(Error::io(format!("could not read {}", path.display())))?;
            left -= take as u64;
            let (samples, _) = buffer[..take].as_chunks::<2>();
            loud.push(
                samples
                    .iter()
                    .any(|sample| i32::from(i16::from_le_bytes(*sample)).abs() > limit),
            );
        }
        Ok(Survey {
            sample_rate,
            channels,
            frames,
            window,
            loud,
        })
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

/// Cuts for page changes.
///
/// `seen` holds, in order, the position the recording had reached when each
/// change became known; the change itself happened up to `lag` earlier. The
/// longest silence in that stretch is taken for the gap between the two
/// songs (the latest one, when several are equally long). Where there is
/// none, the cut is `lag` before the change became known.
///
/// The result has one cut per entry of `seen`. A change that was known
/// before the recording had anything in it cuts at 0, and a change with no
/// room after the previous cut repeats that cut: the caller treats equal
/// cuts as one.
pub fn cuts_for_changes(
    seen: &[u64],
    silences: &[Run],
    survey: &Survey,
    lag: Duration,
) -> Vec<Cut> {
    let lag = survey.frames_in(lag);
    // The page can be a moment ahead of the sound.
    let ahead = survey.frames_in(Duration::from_millis(500));
    let mut cuts: Vec<Cut> = Vec::with_capacity(seen.len());
    for position in seen {
        let previous = cuts.last().map_or(0, |cut| cut.frame);
        if *position == 0 {
            cuts.push(Cut {
                frame: previous,
                at_silence: true,
            });
            continue;
        }
        let from = position.saturating_sub(lag).max(previous);
        let to = (position + ahead).min(survey.frames);
        let overlap = |run: &Run| run.end.min(to).saturating_sub(run.start.max(from));
        let best = silences
            .iter()
            .filter(|run| overlap(run) > 0 && run.middle() > previous)
            .max_by_key(|run| (overlap(run), run.start));
        let cut = match best {
            Some(run) => Cut {
                // Inside the stretch the change can have happened in.
                frame: run
                    .middle()
                    .clamp(from.max(previous + 1), to.max(previous + 1)),
                at_silence: true,
            },
            None => Cut {
                frame: position.saturating_sub(lag).max(previous),
                at_silence: false,
            },
        };
        cuts.push(cut);
    }
    cuts
}

/// Cuts at every silence of at least `gap`, and at every `break` (a place
/// where the sound source stopped delivering for that long). For recordings
/// where nothing else tells the songs apart.
pub fn cuts_at_silences(
    silences: &[Run],
    breaks: &[(u64, Duration)],
    gap: Duration,
    survey: &Survey,
) -> Vec<Cut> {
    let least = survey.frames_in(gap);
    let mut frames: Vec<u64> = silences
        .iter()
        // A silence at the very start or end separates nothing.
        .filter(|run| run.frames() >= least && run.start > 0 && run.end < survey.frames)
        .map(Run::middle)
        .chain(
            breaks
                .iter()
                .filter(|(frame, pause)| *pause >= gap && *frame > 0 && *frame < survey.frames)
                .map(|(frame, _)| *frame),
        )
        .collect();
    frames.sort_unstable();
    frames.dedup();
    frames
        .into_iter()
        .map(|frame| Cut {
            frame,
            at_silence: true,
        })
        .collect()
}

/// One song, in a file of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    /// Which stretch of the recording this is: 0 is the part before the
    /// first cut, 1 the part after it, and so on. Stretches that hold
    /// nothing worth keeping have no piece.
    pub part: usize,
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

/// Writes the stretches between `cuts` (frames, ascending; equal ones count
/// once) to `dir` as `piece-0001.wav`, `piece-0002.wav`, ..., each trimmed
/// to its sound.
pub fn split(
    source: &Path,
    survey: &Survey,
    cuts: &[u64],
    dir: &Path,
    trim: &Trim,
) -> Result<Vec<Piece>> {
    let (mut file, sample_rate, channels, frames) = open(source)?;
    if (sample_rate, channels, frames) != (survey.sample_rate, survey.channels, survey.frames) {
        return Err(wrong(source, "changed while it was being cut"));
    }
    let frame_bytes = u64::from(channels) * 2;
    let mut edges: Vec<u64> = std::iter::once(0)
        .chain(cuts.iter().map(|cut| (*cut).min(frames)))
        .chain(std::iter::once(frames))
        .collect();
    edges.sort_unstable();

    let mut pieces = Vec::new();
    // Equal cuts make empty stretches; they still count as parts, so that
    // `part` is the index of the last cut at this place.
    for (part, edge) in edges.windows(2).enumerate() {
        let (from, to) = (edge[0], edge[1]);
        let Some((first, last)) = survey.audible(from, to) else {
            continue;
        };
        if last - first < survey.frames_in(trim.shortest) {
            continue;
        }
        let start = first.saturating_sub(survey.frames_in(trim.lead)).max(from);
        let end = (last + survey.frames_in(trim.tail)).min(to);
        let path = dir.join(format!("piece-{:04}.wav", pieces.len() + 1));
        let context = || format!("could not write {}", path.display());
        let bytes = (end - start) * frame_bytes;
        let mut out = BufWriter::new(File::create(&path).map_err(Error::io(context()))?);
        out.write_all(&header(sample_rate, channels, bytes as u32))
            .map_err(Error::io(context()))?;
        file.seek(SeekFrom::Start(44 + start * frame_bytes))
            .map_err(Error::io(context()))?;
        let copied =
            std::io::copy(&mut (&mut file).take(bytes), &mut out).map_err(Error::io(context()))?;
        if copied != bytes {
            return Err(wrong(source, "is shorter than its header says"));
        }
        out.flush().map_err(Error::io(context()))?;
        pieces.push(Piece {
            part,
            path,
            duration: survey.time(end - start),
            starts_at: survey.time(start),
        });
    }
    Ok(pieces)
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
        let survey = Survey::of(&path, 0.001).unwrap();
        let silences = survey.silences();
        // The change became known 12 seconds into the second song.
        let cuts = cuts_for_changes(
            &[0, seconds(63.8)],
            &silences,
            &survey,
            Duration::from_secs(17),
        );
        assert_eq!(cuts.len(), 2);
        assert_eq!(cuts[0].frame, 0, "known before any sound: the start");
        assert!(cuts[1].at_silence);
        assert!(near(cuts[1].frame, 51.2), "{cuts:?}");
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
        let survey = Survey::of(&path, 0.001).unwrap();
        let cuts = cuts_for_changes(
            &[seconds(35.0)],
            &survey.silences(),
            &survey,
            Duration::from_secs(17),
        );
        assert!(near(cuts[0].frame, 29.5), "{cuts:?}");
    }

    #[test]
    fn without_a_silence_the_cut_is_an_estimate() {
        let dir = tempfile::tempdir().unwrap();
        let path = recording(dir.path(), &[(120.0, true)]);
        let survey = Survey::of(&path, 0.001).unwrap();
        let cuts = cuts_for_changes(
            &[seconds(40.0), seconds(41.0), seconds(100.0)],
            &survey.silences(),
            &survey,
            Duration::from_secs(17),
        );
        assert!(!cuts[0].at_silence);
        assert!(near(cuts[0].frame, 23.0), "{cuts:?}");
        // A second change right after the first has no stretch of its own.
        assert!(near(cuts[1].frame, 24.0), "{cuts:?}");
        assert!(near(cuts[2].frame, 83.0), "{cuts:?}");
        assert!(cuts.windows(2).all(|pair| pair[0].frame <= pair[1].frame));
    }

    #[test]
    fn a_silence_is_only_used_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = recording(dir.path(), &[(20.0, true), (2.0, false), (40.0, true)]);
        let survey = Survey::of(&path, 0.001).unwrap();
        // Two changes became known within the same stretch.
        let cuts = cuts_for_changes(
            &[seconds(25.0), seconds(30.0)],
            &survey.silences(),
            &survey,
            Duration::from_secs(17),
        );
        assert!(near(cuts[0].frame, 21.0), "{cuts:?}");
        // The second repeats the first: to the caller they are one cut.
        assert_eq!(cuts[1].frame, cuts[0].frame, "{cuts:?}");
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
                (2.0, false),
            ],
        );
        let survey = Survey::of(&path, 0.001).unwrap();
        let cuts = cuts_at_silences(
            &survey.silences(),
            &[
                (seconds(45.0), Duration::from_secs(3)),
                (seconds(50.0), Duration::from_millis(200)),
            ],
            Duration::from_secs(1),
            &survey,
        );
        let frames: Vec<u64> = cuts.iter().map(|cut| cut.frame).collect();
        assert_eq!(frames.len(), 2, "{frames:?}");
        assert!(near(frames[0], 31.65), "{frames:?}");
        assert_eq!(frames[1], seconds(45.0), "where the source paused");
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
        let survey = Survey::of(&path, 0.001).unwrap();
        let out = tempfile::tempdir().unwrap();
        let cuts = [seconds(13.0), seconds(13.0), seconds(18.0), seconds(30.0)];
        let pieces = split(&path, &survey, &cuts, out.path(), &Trim::default()).unwrap();
        assert_eq!(pieces.len(), 2, "{pieces:?}");

        // The first song: all of it and half a second of what follows.
        assert_eq!(pieces[0].part, 0);
        assert!((pieces[0].duration.as_secs_f64() - 12.5).abs() < 0.05);
        assert_eq!(pieces[0].starts_at, Duration::ZERO);
        // The third stretch was a scrap. The song after it is part 3: the
        // doubled cut counts twice, so that `part` names the last cut there.
        assert_eq!(pieces[1].part, 3);
        assert!((pieces[1].duration.as_secs_f64() - 9.7).abs() < 0.05);
        assert!((pieces[1].starts_at.as_secs_f64() - 18.8).abs() < 0.05);

        // Each piece is a complete WAV file with the same format.
        let piece = Survey::of(&pieces[1].path, 0.001).unwrap();
        assert_eq!((piece.sample_rate, piece.channels), (RATE, 2));
        assert_eq!(piece.duration(), pieces[1].duration);
        let size = std::fs::metadata(&pieces[1].path).unwrap().len();
        assert_eq!(size, 44 + piece.frames * 4);
        assert!(pieces[1].path.ends_with("piece-0002.wav"));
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
