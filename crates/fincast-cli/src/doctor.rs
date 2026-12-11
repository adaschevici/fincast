//! `fincast doctor` and `fincast update-ytdlp`.

use fincast_audio::{FFMPEG_INSTALL_HINT, Ffmpeg, MP3_ENCODER};
use fincast_core::Date;
use fincast_ytdlp::YtDlp;

use crate::config::{Config, config_path};
use crate::context::{Tools, today};
use crate::device;
use crate::outcome::Outcome;

/// yt-dlp older than this gets a warning: sites change faster than that.
const YTDLP_MAX_AGE_DAYS: i64 = 90;

/// The release date encoded in a yt-dlp version such as `2026.12.06` or `2026.12.06.232915`.
fn ytdlp_release_date(version: &str) -> Option<Date> {
    let mut parts = version.trim().split('.');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    Date::new(year, month, day)
}

fn age_in_days(release: Date, today: Date) -> i64 {
    (today.to_unix() - release.to_unix()) / 86_400
}

/// The Deno on PATH, which is where yt-dlp looks for its JavaScript runtime.
///
/// YouTube needs one since late 2025; nothing else fincast supports does, so a
/// missing runtime is a warning and not a problem.
fn js_runtime_version() -> Option<String> {
    let output = std::process::Command::new("deno")
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    deno_version(&String::from_utf8_lossy(&output.stdout))
}

/// `deno 2.9.9` out of `deno 2.9.9 (stable, release, aarch64-apple-darwin)`.
fn deno_version(output: &str) -> Option<String> {
    let mut words = output.lines().next()?.split_whitespace();
    match (words.next()?, words.next()?) {
        ("deno", version) => Some(format!("deno {version}")),
        _ => None,
    }
}

pub async fn run(config: &Config) -> anyhow::Result<Outcome> {
    let tools = Tools::locate(config);
    let scratch = std::env::temp_dir();
    let mut problems = 0u32;
    println!("fincast {}", env!("CARGO_PKG_VERSION"));

    let ytdlp = YtDlp::new(&tools.ytdlp, &scratch);
    match ytdlp.version().await {
        Ok(version) => {
            println!("[ok]    yt-dlp {version} ({})", tools.ytdlp.display());
            match ytdlp_release_date(&version).map(|release| age_in_days(release, today())) {
                Some(age) if age > YTDLP_MAX_AGE_DAYS => println!(
                    "[warn]  yt-dlp is {age} days old. Sites change often; update it with `fincast update-ytdlp`"
                ),
                _ => {}
            }
        }
        Err(error) => {
            problems += 1;
            println!("[error] {error}");
        }
    }

    let ffmpeg = Ffmpeg::new(&tools.ffmpeg, &tools.ffprobe, &scratch);
    match ffmpeg.version().await {
        Ok(version) => {
            println!("[ok]    {version} ({})", tools.ffmpeg.display());
            match ffmpeg.has_mp3_encoder().await {
                Ok(true) => println!("[ok]    ffmpeg can encode MP3 ({MP3_ENCODER})"),
                Ok(false) => {
                    problems += 1;
                    println!(
                        "[error] this ffmpeg build has no {MP3_ENCODER} encoder, so it cannot write MP3; {FFMPEG_INSTALL_HINT}"
                    );
                }
                Err(error) => {
                    problems += 1;
                    println!("[error] {error}");
                }
            }
        }
        Err(error) => {
            problems += 1;
            println!("[error] {error}");
        }
    }
    match ffmpeg.ffprobe_version().await {
        Ok(version) => println!("[ok]    {version} ({})", tools.ffprobe.display()),
        Err(error) => {
            problems += 1;
            println!("[error] {error}");
        }
    }

    match js_runtime_version() {
        Some(version) => println!("[ok]    JavaScript runtime for YouTube: {version}"),
        None => println!(
            "[warn]  no JavaScript runtime: yt-dlp needs Deno for YouTube (podcasts and LinkedIn \
             work without it); install Deno from https://deno.com or run fincast in its container \
             (docs/container.md)"
        ),
    }

    match device::find_mounted().as_slice() {
        [] => println!(
            "[info]  device: no \"{}\" volume mounted (connect it in MP3 mode, or pass --to to `fincast sync`)",
            device::VOLUME_LABEL
        ),
        mounted => {
            for path in mounted {
                println!("[ok]    device: {}", path.display());
            }
        }
    }

    match config_path() {
        Some(path) if path.is_file() => println!("[ok]    config: {}", path.display()),
        Some(path) => println!(
            "[info]  config: none (optional; would be read from {})",
            path.display()
        ),
        None => println!("[info]  config: no config directory on this system"),
    }
    println!(
        "[info]  output directory: {}",
        config.output_dir().display()
    );
    let cookies = std::env::var_os("FINCAST_COOKIES").is_some_and(|value| !value.is_empty())
        || std::env::var_os("FINCAST_COOKIES_FILE").is_some_and(|value| !value.is_empty());
    println!(
        "[info]  cookies: {}",
        if cookies {
            "provided through the environment"
        } else {
            "not set (opt-in)"
        }
    );

    if problems > 0 {
        println!("{problems} problem(s) found.");
        println!(
            "Tip: `bash scripts/fincast-docker.sh doctor` runs fincast in a container that already \
             has yt-dlp, ffmpeg and Deno (docs/container.md)."
        );
    } else {
        println!("Everything fincast needs is in place.");
    }
    Ok(Outcome {
        succeeded: u32::from(problems == 0),
        failures: Vec::new(),
        other_failures: problems,
    })
}

pub async fn update_ytdlp(config: &Config) -> anyhow::Result<Outcome> {
    let tools = Tools::locate(config);
    let ytdlp = YtDlp::new(&tools.ytdlp, std::env::temp_dir());
    match ytdlp.self_update().await {
        Ok(text) => {
            println!("{text}");
            Ok(Outcome {
                succeeded: 1,
                ..Outcome::default()
            })
        }
        Err(error) => {
            println!("{error}");
            println!(
                "yt-dlp could not update itself. If it was installed with a package manager, update it \
                 there (for example `pipx upgrade yt-dlp` or `brew upgrade yt-dlp`)."
            );
            Ok(Outcome {
                other_failures: 1,
                ..Outcome::default()
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_release_dates_from_versions() {
        assert_eq!(ytdlp_release_date("2026.12.06"), Date::new(2026, 12, 6));
        assert_eq!(
            ytdlp_release_date("2026.12.06.232915\n"),
            Date::new(2026, 12, 6)
        );
        assert_eq!(ytdlp_release_date("nightly"), None);
        assert_eq!(ytdlp_release_date("2026.13.01"), None);
    }

    #[test]
    fn reads_the_deno_version() {
        assert_eq!(
            deno_version("deno 2.9.9 (stable, release, aarch64-apple-darwin)\nv8 14.0\n"),
            Some("deno 2.9.9".to_owned())
        );
        assert_eq!(deno_version("node v24.1.0\n"), None);
        assert_eq!(deno_version(""), None);
    }

    #[test]
    fn computes_age() {
        let release = Date::new(2026, 9, 1).unwrap();
        assert_eq!(age_in_days(release, Date::new(2026, 12, 10).unwrap()), 100);
        assert_eq!(age_in_days(release, release), 0);
    }
}
