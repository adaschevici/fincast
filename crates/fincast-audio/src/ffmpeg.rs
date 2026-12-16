//! Probing and transcoding through the user's own ffmpeg and ffprobe.

use std::cell::Cell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use async_trait::async_trait;
use fincast_core::profile::decide;
use fincast_core::{
    AudioInfo, EncodeSettings, Error, Media, MediaData, Result, TranscodeDecision,
    TranscodeRequest, Transcoder,
};
use serde::Deserialize;
use tokio::process::Command;

/// The ffmpeg encoder fincast asks for.
pub const MP3_ENCODER: &str = "libmp3lame";

/// Where to get ffmpeg.
pub const FFMPEG_INSTALL_HINT: &str = "install ffmpeg (https://ffmpeg.org/download.html, or \
     `brew install ffmpeg`, `sudo apt install ffmpeg`, `winget install ffmpeg`), then run \
     `fincast doctor`";

/// Cookies.txt content for yt-dlp (see `fincast-ytdlp`); removed from the
/// environment of ffmpeg and ffprobe.
const COOKIES_ENV: &str = "FINCAST_COOKIES";

/// EBU R128 loudness target for `--normalize`: -16 LUFS suits speech in noisy places.
const LOUDNORM_FILTER: &str = "loudnorm=I=-16:TP=-1.5:LRA=11";

/// Handle to an ffmpeg + ffprobe installation.
#[derive(Debug)]
pub struct Ffmpeg {
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
    launcher: Option<(PathBuf, Vec<OsString>)>,
    work_dir: PathBuf,
    jobs: Cell<u32>,
}

#[derive(Debug, Deserialize)]
struct ProbeOutput {
    #[serde(default)]
    streams: Vec<ProbeStream>,
    format: Option<ProbeFormat>,
}

#[derive(Debug, Deserialize)]
struct ProbeStream {
    codec_name: Option<String>,
    channels: Option<u8>,
    sample_rate: Option<String>,
    bit_rate: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ProbeFormat {
    duration: Option<String>,
    bit_rate: Option<String>,
}

fn parse_probe(json: &str, file: &Path) -> Result<AudioInfo> {
    let output: ProbeOutput = serde_json::from_str(json)
        .map_err(|err| Error::Tool(format!("could not understand ffprobe's output: {err}")))?;
    let stream = output
        .streams
        .into_iter()
        .next()
        .ok_or_else(|| Error::Invalid(format!("{} has no audio track", file.display())))?;
    let number = |text: Option<String>| text.and_then(|text| text.parse::<f64>().ok());
    let format = output.format;
    let (duration, format_bit_rate) = match format {
        Some(format) => (number(format.duration), number(format.bit_rate)),
        None => (None, None),
    };
    Ok(AudioInfo {
        codec: stream.codec_name.unwrap_or_default(),
        channels: stream.channels.unwrap_or(0),
        sample_rate: number(stream.sample_rate)
            .map(|rate| rate as u32)
            .unwrap_or(0),
        bitrate_bps: number(stream.bit_rate)
            .or(format_bit_rate)
            .map(|rate| rate as u32),
        duration_secs: duration,
    })
}

fn last_line(stderr: &[u8]) -> String {
    String::from_utf8_lossy(stderr)
        .lines()
        .map(str::trim)
        .rfind(|line| !line.is_empty())
        .unwrap_or("no error message")
        .to_owned()
}

impl Ffmpeg {
    /// Uses the given programs (names on `PATH` or paths); scratch files go under `work_dir`.
    pub fn new(
        ffmpeg: impl Into<PathBuf>,
        ffprobe: impl Into<PathBuf>,
        work_dir: impl Into<PathBuf>,
    ) -> Ffmpeg {
        Ffmpeg {
            ffmpeg: ffmpeg.into(),
            ffprobe: ffprobe.into(),
            launcher: None,
            work_dir: work_dir.into(),
            jobs: Cell::new(0),
        }
    }

    /// Starts ffmpeg and ffprobe through another program instead of directly:
    /// the command becomes `launcher args... ffmpeg ...`. This is how they run
    /// inside a container; every file they touch is under the work directory,
    /// which has to be visible to the launched program under the same path.
    pub fn with_launcher(mut self, launcher: impl Into<PathBuf>, args: Vec<OsString>) -> Ffmpeg {
        self.launcher = Some((launcher.into(), args));
        self
    }

    /// The ffmpeg program this handle runs.
    pub fn program(&self) -> &Path {
        &self.ffmpeg
    }

    async fn run(&self, program: &Path, args: Vec<OsString>) -> Result<std::process::Output> {
        tracing::debug!(program = %program.display(), ?args, "running");
        let mut command = match &self.launcher {
            Some((launcher, launcher_args)) => {
                let mut command = Command::new(launcher);
                command.args(launcher_args).arg(program);
                command
            }
            None => Command::new(program),
        };
        command
            .args(&args)
            // These programs parse files from the internet and need no secrets.
            .env_remove(COOKIES_ENV)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output()
            .await
            .map_err(|err| {
                let missing = err.kind() == std::io::ErrorKind::NotFound;
                if let Some((launcher, _)) = &self.launcher {
                    let text = format!(
                        "could not start '{}' through '{}': {err}",
                        program.display(),
                        launcher.display()
                    );
                    if missing {
                        Error::ToolMissing(text)
                    } else {
                        Error::Tool(text)
                    }
                } else if missing {
                    Error::ToolMissing(format!(
                        "'{}' was not found; {FFMPEG_INSTALL_HINT}",
                        program.display()
                    ))
                } else {
                    Error::Tool(format!("could not run '{}': {err}", program.display()))
                }
            })
    }

    /// First line of `ffmpeg -version`.
    pub async fn version(&self) -> Result<String> {
        self.first_line_of_version(&self.ffmpeg).await
    }

    /// First line of `ffprobe -version`.
    pub async fn ffprobe_version(&self) -> Result<String> {
        self.first_line_of_version(&self.ffprobe).await
    }

    async fn first_line_of_version(&self, program: &Path) -> Result<String> {
        let output = self.run(program, vec!["-version".into()]).await?;
        if !output.status.success() {
            return Err(Error::Tool(format!(
                "{} -version failed: {}",
                program.display(),
                last_line(&output.stderr)
            )));
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned())
    }

    /// Whether this ffmpeg build can encode MP3 with [`MP3_ENCODER`].
    pub async fn has_mp3_encoder(&self) -> Result<bool> {
        let output = self
            .run(
                &self.ffmpeg,
                vec!["-hide_banner".into(), "-encoders".into()],
            )
            .await?;
        let listing = String::from_utf8_lossy(&output.stdout);
        Ok(listing
            .lines()
            .any(|line| line.split_whitespace().nth(1) == Some(MP3_ENCODER)))
    }

    /// Reads the first audio stream's parameters.
    pub async fn probe(&self, file: &Path) -> Result<AudioInfo> {
        let args: Vec<OsString> = vec![
            "-v".into(),
            "error".into(),
            "-select_streams".into(),
            "a:0".into(),
            "-show_entries".into(),
            "stream=codec_name,channels,sample_rate,bit_rate:format=duration,bit_rate".into(),
            "-of".into(),
            "json".into(),
            file.into(),
        ];
        let output = self.run(&self.ffprobe, args).await?;
        if !output.status.success() {
            return Err(Error::Invalid(format!(
                "{} is not readable audio: {}",
                file.display(),
                last_line(&output.stderr)
            )));
        }
        parse_probe(&String::from_utf8_lossy(&output.stdout), file)
    }

    fn job_dir(&self) -> Result<PathBuf> {
        let number = self.jobs.get() + 1;
        self.jobs.set(number);
        let dir = self.work_dir.join(format!("transcode-{number:04}"));
        std::fs::create_dir_all(&dir)
            .map_err(|err| Error::Io(format!("could not create {}: {err}", dir.display())))?;
        Ok(dir)
    }

    fn input_path(&self, input: &Media) -> Result<PathBuf> {
        match &input.data {
            MediaData::Stored(path) => Ok(PathBuf::from(path)),
            MediaData::Bytes(bytes) => {
                let extension = input.format.as_deref().unwrap_or("bin");
                let path = self.job_dir()?.join(format!("input.{extension}"));
                std::fs::write(&path, bytes).map_err(|err| {
                    Error::Io(format!("could not write {}: {err}", path.display()))
                })?;
                Ok(path)
            }
        }
    }
}

/// Builds the ffmpeg arguments for one job.
fn ffmpeg_args(
    input: &Path,
    encode: Option<EncodeSettings>,
    normalize: bool,
    split_seconds: Option<u64>,
    output: &Path,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["-nostdin", "-hide_banner", "-loglevel", "error", "-y", "-i"]
        .map(Into::into)
        .to_vec();
    args.push(input.into());
    // First audio stream only; drop video, subtitles, data, tags and chapters.
    args.extend(
        [
            "-map",
            "0:a:0",
            "-vn",
            "-sn",
            "-dn",
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
        ]
        .map(OsString::from),
    );
    match encode {
        Some(settings) => {
            if normalize {
                args.extend(["-af", LOUDNORM_FILTER].map(OsString::from));
            }
            // A fixed -b:a with libmp3lame is constant bitrate.
            args.extend(
                [
                    "-c:a".to_owned(),
                    MP3_ENCODER.to_owned(),
                    "-b:a".to_owned(),
                    format!("{}k", settings.bitrate_kbps),
                    "-ac".to_owned(),
                    settings.channels.to_string(),
                    "-ar".to_owned(),
                    settings.sample_rate.to_string(),
                ]
                .map(OsString::from),
            );
        }
        None => args.extend(["-c:a", "copy"].map(OsString::from)),
    }
    match split_seconds {
        Some(seconds) => args.extend(
            [
                "-f".to_owned(),
                "segment".to_owned(),
                "-segment_time".to_owned(),
                seconds.to_string(),
                "-segment_format".to_owned(),
                "mp3".to_owned(),
                "-reset_timestamps".to_owned(),
                "1".to_owned(),
            ]
            .map(OsString::from),
        ),
        None => args.extend(["-f", "mp3"].map(OsString::from)),
    }
    args.push(output.into());
    args
}

#[async_trait(?Send)]
impl Transcoder for Ffmpeg {
    async fn transcode(&self, input: &Media, request: &TranscodeRequest) -> Result<Vec<Media>> {
        let source = self.input_path(input)?;
        let info = self.probe(&source).await?;
        let decision = decide(&info, request.profile, request.normalize);
        let split_seconds = request
            .split_minutes
            .filter(|minutes| *minutes > 0)
            .map(|m| u64::from(m) * 60);
        // Nothing to split when the input is shorter than one chunk.
        let split_seconds = split_seconds.filter(|seconds| {
            info.duration_secs
                .is_none_or(|duration| duration > *seconds as f64)
        });

        let encode = match decision {
            TranscodeDecision::Copy if split_seconds.is_none() => {
                tracing::info!(file = %source.display(), "input already fits the profile; retag only");
                return Ok(vec![Media {
                    data: MediaData::Stored(source.to_string_lossy().into_owned()),
                    format: Some("mp3".to_owned()),
                }]);
            }
            TranscodeDecision::Copy => None,
            TranscodeDecision::Encode(settings) => Some(settings),
        };

        let dir = self.job_dir()?;
        let output = match split_seconds {
            Some(_) => dir.join("part-%04d.mp3"),
            None => dir.join("audio.mp3"),
        };
        let args = ffmpeg_args(&source, encode, request.normalize, split_seconds, &output);
        let result = self.run(&self.ffmpeg, args).await?;
        if !result.status.success() {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(Error::Tool(format!(
                "ffmpeg could not convert the audio: {}",
                last_line(&result.stderr)
            )));
        }

        let read_error =
            |err: std::io::Error| Error::Io(format!("could not read {}: {err}", dir.display()));
        let mut parts = Vec::new();
        for entry in std::fs::read_dir(&dir).map_err(read_error)? {
            let path = entry.map_err(read_error)?.path();
            if path.extension().is_some_and(|ext| ext == "mp3") {
                parts.push(path);
            }
        }
        parts.sort();
        if parts.is_empty() {
            return Err(Error::Tool(
                "ffmpeg reported success but wrote no audio".to_owned(),
            ));
        }
        Ok(parts
            .into_iter()
            .map(|path| Media {
                data: MediaData::Stored(path.to_string_lossy().into_owned()),
                format: Some("mp3".to_owned()),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args_text(args: &[OsString]) -> String {
        args.iter()
            .map(|arg| arg.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn encode_arguments_are_cbr_mp3_without_metadata() {
        let settings = EncodeSettings {
            bitrate_kbps: 64,
            channels: 1,
            sample_rate: 44_100,
        };
        let args = ffmpeg_args(
            Path::new("in.m4a"),
            Some(settings),
            false,
            None,
            Path::new("out.mp3"),
        );
        let text = args_text(&args);
        assert!(
            text.contains("-c:a libmp3lame -b:a 64k -ac 1 -ar 44100"),
            "{text}"
        );
        assert!(text.contains("-map 0:a:0 -vn"), "{text}");
        assert!(text.contains("-map_metadata -1"), "{text}");
        assert!(!text.contains("loudnorm"), "{text}");
        assert!(!text.contains("-q:a"), "no VBR: {text}");
        assert!(text.ends_with("-f mp3 out.mp3"), "{text}");
    }

    #[test]
    fn normalize_and_split_arguments() {
        let settings = EncodeSettings {
            bitrate_kbps: 160,
            channels: 2,
            sample_rate: 44_100,
        };
        let args = ffmpeg_args(
            Path::new("in.webm"),
            Some(settings),
            true,
            Some(900),
            Path::new("part-%04d.mp3"),
        );
        let text = args_text(&args);
        assert!(text.contains("-af loudnorm=I=-16:TP=-1.5:LRA=11"), "{text}");
        assert!(
            text.contains("-f segment -segment_time 900 -segment_format mp3"),
            "{text}"
        );
        assert!(text.ends_with("part-%04d.mp3"), "{text}");
    }

    #[test]
    fn copy_arguments_do_not_reencode() {
        let args = ffmpeg_args(
            Path::new("in.mp3"),
            None,
            false,
            Some(60),
            Path::new("part-%04d.mp3"),
        );
        let text = args_text(&args);
        assert!(text.contains("-c:a copy"), "{text}");
        assert!(!text.contains("libmp3lame"), "{text}");
    }

    #[test]
    fn parses_ffprobe_json() {
        let json = r#"{"programs":[],"streams":[{"codec_name":"mp3","sample_rate":"44100","channels":2,"bit_rate":"128000"}],"format":{"duration":"3.030204","bit_rate":"129703"}}"#;
        let info = parse_probe(json, Path::new("x.mp3")).unwrap();
        assert_eq!(info.codec, "mp3");
        assert_eq!(info.channels, 2);
        assert_eq!(info.sample_rate, 44_100);
        assert_eq!(info.bitrate_bps, Some(128_000));
        assert!((info.duration_secs.unwrap() - 3.03).abs() < 0.01);
    }

    #[test]
    fn probe_falls_back_to_container_bitrate() {
        let json = r#"{"streams":[{"codec_name":"opus","sample_rate":"48000","channels":2}],"format":{"duration":"3.0","bit_rate":"53000"}}"#;
        let info = parse_probe(json, Path::new("x.webm")).unwrap();
        assert_eq!(info.bitrate_bps, Some(53_000));
    }

    #[test]
    fn file_without_audio_is_invalid_input() {
        let error = parse_probe(r#"{"streams":[],"format":{}}"#, Path::new("x.mp4")).unwrap_err();
        assert!(matches!(error, Error::Invalid(_)));
        assert!(error.to_string().contains("no audio track"));
    }
}
