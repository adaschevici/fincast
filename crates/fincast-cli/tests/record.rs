//! `fincast record` end to end, off a Mac: a stand-in recorder replays a
//! prepared stream in the real recorder's protocol, and a stand-in browser
//! notes how it was started. Everything between them is the real thing.
//!
//! Nothing here touches the network. The steps that make an MP3 need ffmpeg
//! and are skipped without it (set FINCAST_REQUIRE_FFMPEG to fail instead).

#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use fincast_capture::Message;
use fincast_capture::protocol::Format;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn fixture(relative: &str) -> PathBuf {
    repo().join("fixtures").join(relative)
}

fn fixture_file(relative: &str) -> PathBuf {
    fixture(relative)
}

fn ffmpeg_ready() -> bool {
    let found = ["ffmpeg", "ffprobe"].iter().all(|tool| {
        Command::new(tool)
            .arg("-version")
            .output()
            .is_ok_and(|out| out.status.success())
    });
    if !found {
        assert!(
            std::env::var_os("FINCAST_REQUIRE_FFMPEG").is_none(),
            "FINCAST_REQUIRE_FFMPEG is set but ffmpeg/ffprobe are not on PATH"
        );
        eprintln!("skipping: ffmpeg/ffprobe not found on PATH");
    }
    found
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn assert_exit(output: &Output, code: i32) {
    assert_eq!(
        output.status.code(),
        Some(code),
        "stdout:\n{}\nstderr:\n{}",
        text(&output.stdout),
        text(&output.stderr)
    );
}

fn executable(path: &Path, script: &str) {
    std::fs::write(path, script).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

const RATE: u32 = 44_100;

fn format() -> Message {
    Message::Format(Format {
        sample_rate: RATE,
        channels: 2,
    })
}

fn silence(seconds: f32) -> Message {
    Message::Audio(vec![0.0; (seconds * RATE as f32) as usize * 2])
}

/// A 440 Hz tone on both channels.
fn tone(seconds: f32) -> Message {
    let frames = (seconds * RATE as f32) as usize;
    let mut samples = Vec::with_capacity(frames * 2);
    for index in 0..frames {
        let value = 0.4 * (2.0 * std::f32::consts::PI * 440.0 * index as f32 / RATE as f32).sin();
        samples.extend([value, value]);
    }
    Message::Audio(samples)
}

/// What a browser playing a 3 second video delivers: silence while the page
/// loads, the video, silence from then on.
fn a_video() -> Vec<Message> {
    vec![
        Message::Info("listening to 1 process(es) of the program".into()),
        format(),
        silence(1.0),
        tone(3.0),
        silence(4.0),
    ]
}

/// Stand-in for Firefox: notes its arguments and process id, and waits to be
/// told to quit, like a browser left open.
const FAKE_BROWSER: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "$FAKE_BROWSER_LOG.args"
echo $$ > "$FAKE_BROWSER_LOG.pid"
echo "${MOZ_WINDOW_OCCLUSION-unset}" > "$FAKE_BROWSER_LOG.occlusion"
echo "$3" >> "$FAKE_BROWSER_LOG.profiles"
cp "$3/user.js" "$FAKE_BROWSER_LOG.prefs"
ls -ld "$3" | cut -c1-10 > "$FAKE_BROWSER_LOG.mode"
echo started >> "$FAKE_BROWSER_LOG.runs"
trap 'echo closed >> "$FAKE_BROWSER_LOG.runs"; exit 0' TERM
while :; do sleep 0.1; done
"#;

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    /// A sandbox whose recorder replays `stream` and then waits to be stopped.
    fn new(stream: &[Message]) -> Sandbox {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        let ytdlp = path.join("yt-dlp");
        std::fs::copy(fixture("bin/fake-yt-dlp.sh"), &ytdlp).unwrap();
        std::fs::set_permissions(&ytdlp, std::fs::Permissions::from_mode(0o755)).unwrap();
        executable(&path.join("firefox"), FAKE_BROWSER);
        let sandbox = Sandbox { dir };
        sandbox.set_stream(stream, "cat > /dev/null");
        sandbox
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Replaces the recorder: it replays `stream`, then runs `then`.
    fn set_stream(&self, stream: &[Message], then: &str) {
        let bytes: Vec<u8> = stream.iter().flat_map(Message::encode).collect();
        std::fs::write(self.path("stream.bin"), bytes).unwrap();
        executable(
            &self.path("audiotap"),
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\ncat '{}'\n{then}\n",
                self.path("audiotap.args").display(),
                self.path("stream.bin").display()
            ),
        );
    }

    fn out(&self) -> PathBuf {
        self.path("out")
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    fn command(&self, json_fixture: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_fincast"));
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.dir.path())
            .env("FINCAST_CONFIG", self.path("no-config.toml"))
            .env("FINCAST_YTDLP", self.path("yt-dlp"))
            .env("FAKE_YTDLP_JSON", fixture("ytdlp").join(json_fixture))
            .env("FAKE_YTDLP_MEDIA_DIR", fixture("audio"))
            .env("FAKE_YTDLP_LOG", self.path("ytdlp.log"))
            .env("FINCAST_AUDIOTAP", self.path("audiotap"))
            .env("FAKE_BROWSER_LOG", self.path("browser"))
            .env("FINCAST_ITUNES_URL", "http://127.0.0.1:9")
            .stdin(Stdio::null());
        command
    }

    /// `fincast record URL -o out --browser <stand-in> --silence 2 ...`
    fn record(&self, json_fixture: &str, url: &str, extra: &[&str]) -> Output {
        self.command(json_fixture)
            .args(["record", url, "--silence", "2", "-o"])
            .arg(self.out())
            .arg("--browser")
            .arg(self.path("firefox"))
            .args(extra)
            .output()
            .unwrap()
    }

    fn profile(&self) -> PathBuf {
        self.path("recording/profiles/firefox")
    }
}

fn seconds_of(file: &Path) -> f64 {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(file)
        .output()
        .unwrap();
    text(&output.stdout).trim().parse().unwrap()
}

const EVENT: &str = "https://www.linkedin.com/events/7100000000000000001/";

#[test]
fn a_recording_becomes_a_tagged_mp3_like_a_download() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new(&a_video());
    // A cookie login exists; recording must not touch it.
    std::fs::create_dir_all(sandbox.path("logins")).unwrap();
    std::fs::write(
        sandbox.path("logins/linkedin.cookies.txt"),
        "# Netscape HTTP Cookie File\n",
    )
    .unwrap();
    let extra = [
        "--title",
        "Opening session, part 1",
        "--collection",
        "Design Talks",
    ];
    let output = sandbox.record("linkedin-event.json", EVENT, &extra);
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(
            "playing in firefox (a new, empty profile that is deleted when fincast finishes: \
             sign in there if the page asks)"
        ),
        "{stderr}"
    );
    assert!(
        stderr.contains("recorded 0:03 (it went silent for 2 seconds)"),
        "{stderr}"
    );
    assert!(
        stderr.contains("(recording)"),
        "the backend is named: {stderr}"
    );

    // The MP3: the three seconds of the video, with a little room around them.
    let file = sandbox
        .out()
        .join("01 Design Talks/001 - Opening session, part 1.mp3");
    assert!(file.is_file(), "{stderr}");
    let seconds = seconds_of(&file);
    assert!((3.6..4.1).contains(&seconds), "{seconds}");
    let tag = id3::Tag::read_from_path(&file).unwrap();
    use id3::TagLike;
    assert_eq!(tag.title(), Some("Opening session, part 1"));
    assert_eq!(tag.album(), Some("Design Talks"));
    let manifest =
        std::fs::read_to_string(sandbox.out().join("01 Design Talks/.fincast.json")).unwrap();
    assert!(manifest.contains("\"backend\": \"record\""), "{manifest}");
    assert!(
        manifest.contains("/events/7100000000000000001/comments/"),
        "{manifest}"
    );

    // The browser: its own instance on a profile made for this run, the
    // event's page, nothing attached; told to quit afterwards.
    let profile = sandbox.read("browser.profiles");
    let profile = profile.trim();
    let recording_dir = sandbox.path("recording");
    assert!(
        profile.starts_with(&format!("{}/session-profile-", recording_dir.display())),
        "{profile}"
    );
    let args = sandbox.read("browser.args");
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(
        args,
        [
            "--no-remote",
            "--profile",
            profile,
            "https://www.linkedin.com/events/7100000000000000001/comments/",
        ]
    );
    let prefs = sandbox.read("browser.prefs");
    assert!(prefs.contains("\"media.autoplay.default\", 0"), "{prefs}");
    assert_eq!(
        sandbox.read("browser.occlusion").trim(),
        "0",
        "Firefox is told that a covered window still counts as visible"
    );
    assert_eq!(
        sandbox.read("browser.mode").trim(),
        "drwx------",
        "the profile is private"
    );

    // Nothing signed-in stays behind: the profile is gone, and none is kept.
    assert!(!Path::new(profile).exists(), "the run's profile is deleted");
    assert!(!sandbox.path("recording/profiles").exists());
    assert_eq!(sandbox.read("browser.runs"), "started\nclosed\n");

    // The recorder listened to exactly that browser, silently.
    let pid = sandbox.read("browser.pid");
    assert_eq!(
        sandbox.read("audiotap.args").trim(),
        format!("--root-pid {}", pid.trim())
    );

    // No yt-dlp at all: the title was given, and nothing is downloaded.
    assert_eq!(sandbox.read("ytdlp.log"), "");

    // Nothing is left in the scratch area's place, and a second run records nothing.
    let output = sandbox.record("linkedin-event.json", EVENT, &extra);
    assert_exit(&output, 0);
    assert!(text(&output.stdout).contains("Converted 0, already there 1"));
    assert_eq!(
        sandbox.read("browser.runs"),
        "started\nclosed\n",
        "the browser stayed shut"
    );
}

#[test]
fn without_a_title_the_public_page_is_read_without_cookies() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new(&a_video());
    std::fs::create_dir_all(sandbox.path("logins")).unwrap();
    std::fs::write(
        sandbox.path("logins/youtube.cookies.txt"),
        "# Netscape HTTP Cookie File\n",
    )
    .unwrap();
    let output = sandbox
        .command("youtube-video.json")
        .args([
            "convert",
            "--backend",
            "record",
            "https://youtu.be/fixtureVid1",
            "--listen",
        ])
        .args(["--silence", "2", "-o"])
        .arg(sandbox.out())
        .arg("--browser")
        .arg(sandbox.path("firefox"))
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("you hear it while it is recorded"),
        "{stderr}"
    );
    // The fixture video is 15:12 long; three seconds of it is worth a warning.
    assert!(stderr.contains("warning: the video is"), "{stderr}");

    // yt-dlp was asked for the description only, and without the saved login.
    let log = sandbox.read("ytdlp.log");
    assert_eq!(log.lines().count(), 1, "{log}");
    assert!(log.contains("--dump-single-json"), "{log}");
    assert!(!log.contains("--cookies"), "{log}");
    assert!(!log.contains("--output"), "{log}");
    assert!(sandbox.read("audiotap.args").contains("--listen"));

    // Filed where a download of the same video would be.
    let folders: Vec<String> = std::fs::read_dir(sandbox.out())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(folders.len(), 1, "{folders:?}");
    let files: Vec<String> = std::fs::read_dir(sandbox.out().join(&folders[0]))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".mp3"))
        .collect();
    assert_eq!(files.len(), 1, "{files:?}");

    // A page that only shows itself to signed-in visitors still records,
    // under a title made from its link.
    let output = sandbox
        .command("linkedin-event.json")
        .env(
            "FAKE_YTDLP_ERROR",
            "[linkedin:events] 7100000000000000001: Unable to extract video player data",
        )
        .args(["record", EVENT, "--silence", "2", "-o"])
        .arg(sandbox.out())
        .arg("--browser")
        .arg(sandbox.path("firefox"))
        .output()
        .unwrap();
    assert_exit(&output, 0);
    assert!(
        text(&output.stderr).contains("calling it \"LinkedIn event 7100000000000000001\""),
        "{}",
        text(&output.stderr)
    );
    assert!(
        sandbox
            .out()
            .join("02 LinkedIn/001 - LinkedIn event 7100000000000000001.mp3")
            .is_file()
    );
}

#[test]
fn a_page_that_never_plays_is_a_clear_failure() {
    let sandbox = Sandbox::new(&[format(), silence(3.0)]);
    let output = sandbox
        .command("linkedin-event.json")
        .env("FINCAST_RECORD_START_TIMEOUT_SECS", "1")
        .args(["record", EVENT, "--title", "Quiet", "-o"])
        .arg(sandbox.out())
        .arg("--browser")
        .arg(sandbox.path("firefox"))
        .output()
        .unwrap();
    assert_exit(&output, 1);
    let stdout = text(&output.stdout);
    assert!(stdout.contains("no sound arrived within 0:01"), "{stdout}");
    assert!(stdout.contains("press play once"), "{stdout}");
    assert!(stdout.contains("System Audio Recording Only"), "{stdout}");
    assert_eq!(
        sandbox.read("browser.runs"),
        "started\nclosed\n",
        "the browser is closed again"
    );
    assert!(!sandbox.out().join("01 LinkedIn/001 - Quiet.mp3").exists());

    // A recorder that gives up says why.
    sandbox.set_stream(
        &[Message::Error(
            "macOS did not create the recording tap (error 560947818)".into(),
        )],
        "exit 1",
    );
    let output = sandbox.record("linkedin-event.json", EVENT, &["--title", "Quiet"]);
    assert_exit(&output, 1);
    assert!(
        text(&output.stdout).contains("did not create the recording tap (error 560947818)"),
        "{}",
        text(&output.stdout)
    );
}

#[test]
fn closing_the_browser_keeps_the_recording_so_far() {
    if !ffmpeg_ready() {
        return;
    }
    // The recorder reports that the browser quit, two seconds into the video.
    let sandbox = Sandbox::new(&[format(), tone(2.0), Message::Ended]);
    let output = sandbox.record("linkedin-event.json", EVENT, &["--title", "Cut short"]);
    assert_exit(&output, 0);
    assert!(
        text(&output.stderr).contains("recorded 0:02 (the browser was closed)"),
        "{}",
        text(&output.stderr)
    );
    assert!(
        sandbox
            .out()
            .join("01 LinkedIn/001 - Cut short.mp3")
            .is_file()
    );
}

#[test]
fn a_player_that_runs_on_does_not_end_up_in_the_recording() {
    if !ffmpeg_ready() {
        return;
    }
    // The fixture says the video is 3 seconds long; the "player" keeps
    // going with the next one for another 20.
    let sandbox = Sandbox::new(&[format(), tone(23.0), silence(4.0)]);
    let fixture = sandbox.path("short-video.json");
    let json = std::fs::read_to_string(fixture_file("ytdlp/youtube-video.json")).unwrap();
    assert!(json.contains("\"duration\": 912"), "the fixture changed");
    std::fs::write(
        &fixture,
        json.replace("\"duration\": 912", "\"duration\": 3"),
    )
    .unwrap();
    let output = sandbox
        .command("youtube-video.json")
        .env("FAKE_YTDLP_JSON", &fixture)
        .args([
            "record",
            "https://youtu.be/fixtureVid1",
            "--silence",
            "2",
            "-o",
        ])
        .arg(sandbox.out())
        .arg("--browser")
        .arg(sandbox.path("firefox"))
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("recorded 0:08 (the video's length was reached)"),
        "{stderr}"
    );
    assert!(!stderr.contains("warning: the video is"), "{stderr}");
}

#[test]
fn recording_is_refused_where_it_does_not_belong() {
    let sandbox = Sandbox::new(&a_video());
    let stdout_of = |output: &Output| format!("{}{}", text(&output.stdout), text(&output.stderr));

    // Cookies and recording do not mix.
    std::fs::write(sandbox.path("cookies.txt"), "# Netscape HTTP Cookie File\n").unwrap();
    let cookies = sandbox.path("cookies.txt");
    let output = sandbox.record(
        "linkedin-event.json",
        EVENT,
        &["--cookies", cookies.to_str().unwrap()],
    );
    assert_exit(&output, 1);
    assert!(
        stdout_of(&output).contains("recording never uses cookies"),
        "{}",
        stdout_of(&output)
    );

    // Podcasts have feeds; Spotify stays refused as protected.
    let output = sandbox.record("rss-feed.json", "https://feeds.example.org/feed.xml", &[]);
    assert_exit(&output, 1);
    assert!(
        stdout_of(&output).contains("recording is for YouTube and LinkedIn links"),
        "{}",
        stdout_of(&output)
    );
    let output = sandbox.record(
        "rss-feed.json",
        "https://open.spotify.com/show/4rOoJ6Egrf8K2IrywzwOMk",
        &[],
    );
    assert_exit(&output, 3);
    assert!(
        stdout_of(&output).contains("never downloads from Spotify"),
        "{}",
        stdout_of(&output)
    );

    // A video the backend reports as protected is not recorded either.
    let output = sandbox
        .command("youtube-video.json")
        .env(
            "FAKE_YTDLP_ERROR",
            "[youtube] x: This video is DRM protected",
        )
        .args(["record", "https://youtu.be/fixtureVid1", "-o"])
        .arg(sandbox.out())
        .arg("--browser")
        .arg(sandbox.path("firefox"))
        .output()
        .unwrap();
    assert_exit(&output, 3);

    // --title names one page, and only when recording.
    let output = sandbox.record(
        "linkedin-event.json",
        EVENT,
        &["--title", "x", "https://youtu.be/fixtureVid1"],
    );
    assert_exit(&output, 1);
    assert!(
        stdout_of(&output).contains("exactly one link"),
        "{}",
        stdout_of(&output)
    );
    let output = sandbox
        .command("youtube-video.json")
        .args(["convert", "https://youtu.be/fixtureVid1", "--title", "x"])
        .output()
        .unwrap();
    assert_exit(&output, 1);
    assert!(
        stdout_of(&output).contains("--title is for recording"),
        "{}",
        stdout_of(&output)
    );
    let output = sandbox
        .command("youtube-video.json")
        .args([
            "record",
            "https://youtu.be/fixtureVid1",
            "--backend",
            "ytdlp",
        ])
        .output()
        .unwrap();
    assert_exit(&output, 1);

    // None of these opened the browser.
    assert_eq!(sandbox.read("browser.runs"), "");

    // A sign-in wall on the download path does not start a recording by
    // itself; it says that recording exists.
    let output = sandbox
        .command("youtube-video.json")
        .env(
            "FAKE_YTDLP_ERROR",
            "[youtube] x: Sign in to confirm you're not a bot.",
        )
        .args(["convert", "https://youtu.be/fixtureVid1", "-o"])
        .arg(sandbox.out())
        .output()
        .unwrap();
    assert_exit(&output, 1);
    assert!(
        stdout_of(&output).contains("`fincast record` plays the video"),
        "{}",
        stdout_of(&output)
    );
    assert_eq!(sandbox.read("browser.runs"), "");

    // Planning needs neither recorder nor browser.
    let output = sandbox
        .command("youtube-video.json")
        .env_remove("FINCAST_AUDIOTAP")
        .args([
            "plan",
            "--backend",
            "record",
            "https://youtu.be/fixtureVid1",
        ])
        .output()
        .unwrap();
    assert_exit(&output, 0);
}

#[test]
#[cfg(not(target_os = "macos"))]
fn a_build_without_the_recorder_says_so_before_opening_anything() {
    let sandbox = Sandbox::new(&a_video());
    let output = sandbox
        .command("linkedin-event.json")
        .env_remove("FINCAST_AUDIOTAP")
        .args(["record", EVENT, "--title", "x", "--browser"])
        .arg(sandbox.path("firefox"))
        .output()
        .unwrap();
    assert_exit(&output, 1);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("this build of fincast cannot record: recording is only built on macOS"),
        "{stderr}"
    );
    assert_eq!(sandbox.read("browser.runs"), "");

    let output = sandbox
        .command("rss-feed.json")
        .env_remove("FINCAST_AUDIOTAP")
        .arg("doctor")
        .output()
        .unwrap();
    assert!(
        text(&output.stdout).contains("[info]  recording: not in this build"),
        "{}",
        text(&output.stdout)
    );
}

#[test]
fn a_login_for_recording_stays_in_fincasts_profile_until_logout() {
    let sandbox = Sandbox::new(&a_video());
    let mut child = sandbox
        .command("linkedin-event.json")
        .args(["login", "linkedin", "--record", "--browser"])
        .arg(sandbox.path("firefox"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(700));
    child.stdin.take().unwrap().write_all(b"\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert_exit(&output, 0);
    let stdout = text(&output.stdout);
    assert!(stdout.contains("no cookies are copied out"), "{stdout}");

    let args = sandbox.read("browser.args");
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(
        args,
        [
            "--no-remote",
            "--profile",
            sandbox.profile().to_str().unwrap(),
            "https://www.linkedin.com/login",
        ]
    );
    assert_eq!(sandbox.read("browser.runs"), "started\nclosed\n");
    assert!(sandbox.profile().is_dir());
    assert!(
        !sandbox.path("logins").exists(),
        "no cookie file was written"
    );

    let output = sandbox
        .command("rss-feed.json")
        .arg("doctor")
        .output()
        .unwrap();
    let stdout = text(&output.stdout);
    assert!(
        stdout.contains("recording profile: kept for firefox"),
        "{stdout}"
    );
    assert!(
        stdout.contains("[ok]    recording: uses the recorder named by FINCAST_AUDIOTAP"),
        "{stdout}"
    );

    // `logout linkedin` is about the cookie login only.
    let output = sandbox
        .command("rss-feed.json")
        .args(["logout", "linkedin"])
        .output()
        .unwrap();
    assert_exit(&output, 0);
    assert!(sandbox.profile().is_dir());
    let output = sandbox
        .command("rss-feed.json")
        .args(["logout", "--recording"])
        .output()
        .unwrap();
    assert_exit(&output, 0);
    assert!(
        text(&output.stdout).contains("Removed the browser profile"),
        "{}",
        text(&output.stdout)
    );
    assert!(!sandbox.path("recording/profiles").exists());
    let output = sandbox
        .command("rss-feed.json")
        .arg("logout")
        .output()
        .unwrap();
    assert!(text(&output.stdout).contains("No recording profile was on this computer"));
}

#[test]
fn one_run_signs_in_once_and_leaves_no_profile_behind() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new(&a_video());
    // What a run stopped with Ctrl-C leaves behind.
    let leftover = sandbox.path("recording/session-profile-old");
    std::fs::create_dir_all(&leftover).unwrap();
    std::fs::write(leftover.join("cookies.sqlite"), "signed in").unwrap();

    // Two links in one run: the same profile for both, so one sign-in.
    let urls = sandbox.path("urls.txt");
    std::fs::write(
        &urls,
        "https://www.linkedin.com/events/7100000000000000001/\nhttps://www.linkedin.com/events/7100000000000000002/\n",
    )
    .unwrap();
    let output = sandbox
        .command("linkedin-event.json")
        .env(
            "FAKE_YTDLP_ERROR",
            "[linkedin:events] x: Unable to extract video player data",
        )
        .args(["record", "--silence", "2", "-o"])
        .arg(sandbox.out())
        .arg("--browser")
        .arg(sandbox.path("firefox"))
        .arg("--from-file")
        .arg(&urls)
        .args(["--collection", "Two talks"])
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("sign in there if the page asks"),
        "{stderr}"
    );
    assert!(
        stderr.contains("(this run's profile, as before)"),
        "{stderr}"
    );
    assert!(
        text(&output.stdout).contains("Converted 2, already there 0"),
        "{stderr}"
    );

    let profiles = sandbox.read("browser.profiles");
    let profiles: Vec<&str> = profiles.lines().collect();
    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles[0], profiles[1], "one profile for the whole run");
    assert!(
        !Path::new(profiles[0]).exists(),
        "deleted when the run ended"
    );
    assert!(
        !leftover.exists(),
        "an interrupted run's profile is deleted too"
    );
    assert!(
        !sandbox.path("recording/profiles").exists(),
        "no profile was kept"
    );

    // The next run starts from nothing again.
    let output = sandbox.record(
        "linkedin-event.json",
        EVENT,
        &["--title", "Again", "--force"],
    );
    assert_exit(&output, 0);
    let profiles = sandbox.read("browser.profiles");
    let profiles: Vec<&str> = profiles.lines().collect();
    assert_ne!(profiles[2], profiles[0]);
}

/// Stand-in for a Chromium browser: notes its arguments and waits to be told
/// to quit.
const FAKE_CHROMIUM: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "$FAKE_BROWSER_LOG.args"
echo "${MOZ_WINDOW_OCCLUSION-unset}" > "$FAKE_BROWSER_LOG.occlusion"
trap 'exit 0' TERM
while :; do sleep 0.1; done
"#;

#[test]
fn a_chosen_chromium_browser_keeps_playing_out_of_sight() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new(&a_video());
    executable(&sandbox.path("chrome"), FAKE_CHROMIUM);
    let output = sandbox
        .command("linkedin-event.json")
        .args([
            "record",
            EVENT,
            "--title",
            "In Chrome",
            "--silence",
            "2",
            "-o",
        ])
        .arg(sandbox.out())
        .arg("--browser")
        .arg(sandbox.path("chrome"))
        .output()
        .unwrap();
    assert_exit(&output, 0);
    assert!(
        sandbox
            .out()
            .join("01 LinkedIn/001 - In Chrome.mp3")
            .is_file(),
        "{}",
        text(&output.stderr)
    );

    let args = sandbox.read("browser.args");
    let args: Vec<&str> = args.lines().collect();
    assert!(args[0].starts_with("--user-data-dir="), "{args:?}");
    assert!(
        args[0].contains("/recording/session-profile-"),
        "a profile made for this run: {args:?}"
    );
    assert!(
        args.contains(&"--disable-backgrounding-occluded-windows"),
        "a covered window still counts as visible: {args:?}"
    );
    assert!(
        args.contains(&"--autoplay-policy=no-user-gesture-required"),
        "{args:?}"
    );
    assert_eq!(
        args.last().copied(),
        Some("https://www.linkedin.com/events/7100000000000000001/comments/")
    );
    // Nothing that attaches to the page or lets another program drive it.
    assert!(
        !args
            .iter()
            .any(|arg| arg.contains("remote-debugging") || arg.contains("enable-automation")),
        "{args:?}"
    );
    assert_eq!(
        sandbox.read("browser.occlusion").trim(),
        "unset",
        "the Firefox setting is for Firefox only"
    );
}

#[test]
fn a_kept_profile_is_used_only_when_asked_for() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new(&a_video());
    let output = sandbox.record(
        "linkedin-event.json",
        EVENT,
        &["--title", "Kept", "--keep-profile"],
    );
    assert_exit(&output, 0);
    assert!(
        text(&output.stderr).contains("playing in firefox (the profile fincast keeps)"),
        "{}",
        text(&output.stderr)
    );
    assert_eq!(
        sandbox.read("browser.profiles").trim(),
        sandbox.profile().to_str().unwrap()
    );
    assert!(sandbox.profile().is_dir(), "it stays until logout");
    let mode = std::fs::metadata(sandbox.profile())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
}

#[test]
fn doctor_can_try_a_recording() {
    // The recorder hears the tone, then the player ends.
    let sandbox = Sandbox::new(&[format(), tone(4.5), Message::Ended]);
    executable(
        &sandbox.path("player"),
        "#!/bin/sh\ntest -f \"$1\" || exit 9\nsleep 30\n",
    );
    let run = |sandbox: &Sandbox| {
        sandbox
            .command("rss-feed.json")
            .env("FINCAST_RECORD_TEST_PLAYER", sandbox.path("player"))
            .args(["doctor", "--record-test"])
            .output()
            .unwrap()
    };
    let output = run(&sandbox);
    let stdout = text(&output.stdout);
    assert!(
        stdout.contains("[ok]    recording test: 4.5 of 5 seconds of the tone were recorded"),
        "{stdout}"
    );

    // Silence, as when macOS has not allowed it, is a problem with advice.
    sandbox.set_stream(&[format(), silence(1.0), Message::Ended], "exit 0");
    let output = run(&sandbox);
    let stdout = text(&output.stdout);
    assert_ne!(output.status.code(), Some(0), "{stdout}");
    assert!(stdout.contains("[error] recording test:"), "{stdout}");
    assert!(stdout.contains("System Audio Recording Only"), "{stdout}");
}
