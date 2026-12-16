//! `fincast doctor` and `fincast update-ytdlp`.

use std::path::Path;

use anyhow::Context;
use fincast_audio::{FFMPEG_INSTALL_HINT, MP3_ENCODER};
use fincast_capture::helper;
use fincast_core::Date;
use tempfile::TempDir;

use crate::args::DoctorArgs;
use crate::config::{Config, config_path};
use crate::context::{Tools, today};
use crate::device;
use crate::outcome::Outcome;
use crate::record;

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

/// The Deno on PATH (of this computer or of the container image), which is
/// where yt-dlp looks for its JavaScript runtime.
///
/// YouTube needs one since late 2025; nothing else fincast supports does, so a
/// missing runtime is a warning and not a problem.
fn js_runtime_version(tools: &Tools, work: &Path) -> Option<String> {
    let mut command = match &tools.container {
        Some(engine) => {
            let (program, args) = engine.launcher(work, false);
            let mut command = std::process::Command::new(program);
            command.args(args).arg("deno");
            command
        }
        None => std::process::Command::new("deno"),
    };
    let output = command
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

/// The macOS version, from the system's own `sw_vers`.
fn macos_version() -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let output = std::process::Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!version.is_empty()).then_some(version)
}

/// Whether `fincast record` can work here: `Ok` with what is in place,
/// `Err` with what is missing. Recording is optional, so neither is a problem.
fn recording_status(
    named_helper: bool,
    built_in: bool,
    build_note: &str,
    macos: Option<&str>,
) -> Result<String, String> {
    let (major, minor) = helper::MIN_MACOS;
    if named_helper {
        return Ok(format!("uses the recorder named by {}", helper::ENV));
    }
    if !built_in {
        return Err(format!("not in this build ({build_note})"));
    }
    match macos {
        Some(version) if helper::macos_can_record(version) == Some(false) => Err(format!(
            "needs macOS {major}.{minor} or later; this is macOS {version}"
        )),
        Some(version) => Ok(format!("ready on macOS {version}")),
        None => Ok("ready".to_owned()),
    }
}

/// `fincast doctor --record-test`. Returns whether it worked.
fn record_test() -> bool {
    println!(
        "Recording test: a 5 second test tone plays now. You should not hear it, because what \
         fincast records is silent on the speakers. macOS may ask for permission the first time."
    );
    match record::self_test() {
        Ok(heard) if heard.as_secs_f64() >= 1.0 => {
            println!(
                "[ok]    recording test: {:.1} of 5 seconds of the tone were recorded",
                heard.as_secs_f64()
            );
            true
        }
        Ok(heard) => {
            println!(
                "[error] recording test: only {:.1} seconds of the tone were recorded",
                heard.as_secs_f64()
            );
            false
        }
        Err(error) => {
            println!("[error] recording test: {error:#}");
            println!(
                "        If nothing was heard: open System Settings > Privacy & Security > Screen & \
                 System Audio Recording, and under \"System Audio Recording Only\" allow the \
                 terminal app you run fincast from. Then quit and reopen that terminal and run \
                 this test again."
            );
            false
        }
    }
}

pub async fn run(args: &DoctorArgs, config: &Config) -> anyhow::Result<Outcome> {
    let tools = Tools::locate(config);
    let scratch =
        TempDir::with_prefix("fincast-doctor-").context("could not create a scratch directory")?;
    let scratch = scratch.path();
    crate::clean::mark_in_use(scratch);
    let mut problems = 0u32;
    println!("fincast {}", env!("CARGO_PKG_VERSION"));

    if let Some(engine) = &tools.container {
        match engine.ensure_ready() {
            Ok(()) => println!(
                "[ok]    yt-dlp, ffmpeg and Deno run in the container image {} ({})",
                engine.image(),
                engine.program().display()
            ),
            Err(error) => {
                println!("[error] {error}");
                println!("1 problem(s) found.");
                return Ok(Outcome {
                    succeeded: 0,
                    failures: Vec::new(),
                    other_failures: 1,
                });
            }
        }
    }

    let ytdlp = tools.ytdlp_in(scratch);
    match ytdlp.version().await {
        Ok(version) => {
            println!("[ok]    yt-dlp {version} ({})", tools.origin(&tools.ytdlp));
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

    let ffmpeg = tools.ffmpeg_in(scratch);
    match ffmpeg.version().await {
        Ok(version) => {
            println!("[ok]    {version} ({})", tools.origin(&tools.ffmpeg));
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
        Ok(version) => println!("[ok]    {version} ({})", tools.origin(&tools.ffprobe)),
        Err(error) => {
            problems += 1;
            println!("[error] {error}");
        }
    }

    match js_runtime_version(&tools, scratch) {
        Some(version) => println!("[ok]    JavaScript runtime for YouTube: {version}"),
        None => println!(
            "[warn]  no JavaScript runtime: yt-dlp needs Deno for YouTube (podcasts and LinkedIn \
             work without it); install Deno from https://deno.com, or let the tools run in a \
             container with --tools container (docs/container.md)"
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
    match crate::login::saved().as_slice() {
        [] => println!(
            "[info]  logins: none (optional; `fincast login youtube` makes a separate one for fincast)"
        ),
        saved => {
            let names: Vec<&str> = saved.iter().map(|(site, _)| site.label()).collect();
            println!(
                "[info]  logins: {} (used for that site's links only)",
                names.join(", ")
            );
        }
    }
    println!(
        "[info]  cookies: {}",
        if cookies {
            "provided through the environment"
        } else {
            "not set (opt-in)"
        }
    );

    let named_helper = std::env::var_os(helper::ENV).is_some_and(|value| !value.is_empty());
    let recording = recording_status(
        named_helper,
        helper::is_built_in(),
        helper::build_note(),
        macos_version().as_deref(),
    );
    match &recording {
        Ok(state) => println!(
            "[ok]    recording: {state} (`fincast record URL`; `fincast doctor --record-test` tries it)"
        ),
        Err(missing) => println!("[info]  recording: {missing}"),
    }
    match record::kept_profiles().as_slice() {
        [] => {
            if recording.is_ok() {
                println!(
                    "[info]  recording profile: none kept (every run uses a new one and deletes it; \
                     --keep-profile changes that)"
                );
            }
        }
        profiles => println!(
            "[info]  recording profile: kept for {} (`fincast logout --recording` deletes it)",
            profiles.join(", ")
        ),
    }
    if args.record_test && !record_test() {
        problems += 1;
    }

    if problems > 0 {
        println!("{problems} problem(s) found.");
        if tools.container.is_none() {
            println!(
                "Tip: `fincast --tools container doctor` runs yt-dlp, ffmpeg and Deno in a container \
                 instead, so only Docker has to be installed (docs/container.md)."
            );
        }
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
    let scratch =
        TempDir::with_prefix("fincast-update-").context("could not create a scratch directory")?;
    crate::clean::mark_in_use(scratch.path());
    let ytdlp = tools.ytdlp_in(scratch.path());
    if let Some(engine) = &tools.container {
        // Inside the image yt-dlp cannot update itself; rebuild its layer instead.
        engine.build(true)?;
        let version = ytdlp.version().await?;
        println!("yt-dlp in the {} image is now {version}", engine.image());
        return Ok(Outcome {
            succeeded: 1,
            ..Outcome::default()
        });
    }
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
    fn says_whether_recording_can_work() {
        let ready = recording_status(false, true, "", Some("15.1")).unwrap();
        assert_eq!(ready, "ready on macOS 15.1");
        let old = recording_status(false, true, "", Some("13.6.1")).unwrap_err();
        assert!(
            old.contains("needs macOS 14.2 or later; this is macOS 13.6.1"),
            "{old}"
        );
        let linux = recording_status(false, false, "recording is only built on macOS", None);
        assert_eq!(
            linux.unwrap_err(),
            "not in this build (recording is only built on macOS)"
        );
        assert!(recording_status(true, false, "x", None).is_ok());
    }

    #[test]
    fn computes_age() {
        let release = Date::new(2026, 9, 1).unwrap();
        assert_eq!(age_in_days(release, Date::new(2026, 12, 10).unwrap()), 100);
        assert_eq!(age_in_days(release, release), 0);
    }
}
