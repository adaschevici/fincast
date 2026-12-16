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

fn write_messages(file: &Path, messages: &[Message]) {
    let bytes: Vec<u8> = messages.iter().flat_map(Message::encode).collect();
    std::fs::write(file, bytes).unwrap();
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

const MIX: &str = "https://www.youtube.com/watch?v=fixtureVid1&list=RDfixtureVid1";

/// What a mix delivers: song after song with a short pause between them,
/// then nothing.
fn three_songs() -> Vec<Message> {
    vec![
        format(),
        silence(1.0),
        tone(6.0),
        silence(1.5),
        tone(7.0),
        silence(0.4), // a pause inside the second song
        tone(2.0),
        silence(1.5),
        tone(6.0),
        silence(4.0),
    ]
}

#[test]
fn a_page_that_plays_on_is_cut_into_numbered_songs() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new(&three_songs());
    let output = sandbox.record(
        "youtube-video.json",
        MIX,
        &["--tracks", "--title", "Morning mix"],
    );
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(
            "Every song becomes an MP3 as soon as it is over. It records until the page is \
             silent for 2 seconds, the song that is playing after 4:00:00 (--max-minutes) is \
             over, or you quit that browser."
        ),
        "{stderr}"
    );
    assert!(
        stderr.contains("recorded 0:25 (it went silent for 2 seconds)"),
        "{stderr}"
    );
    assert!(
        stderr.contains(
            "3 song(s), cut at every silence of 1 seconds or more (--track-gap); Firefox did \
             not show what was playing, so they are numbered"
        ),
        "{stderr}"
    );
    assert!(
        text(&output.stdout).contains("Converted 3, already there 0, failed 0"),
        "{}",
        text(&output.stdout)
    );
    // The page is not asked for its list: what plays is what is recorded.
    assert_eq!(sandbox.read("ytdlp.log"), "", "yt-dlp was not run");

    let folder = sandbox.out().join("01 YouTube");
    let lengths = [
        ("001 - Morning mix (track 01).mp3", 6.7),
        ("002 - Morning mix (track 02).mp3", 10.1),
        ("003 - Morning mix (track 03).mp3", 6.7),
    ];
    for (name, expected) in lengths {
        let file = folder.join(name);
        assert!(file.is_file(), "{name}: {stderr}");
        let seconds = seconds_of(&file);
        assert!((seconds - expected).abs() < 0.3, "{name}: {seconds}");
    }
    use id3::TagLike;
    let tag = id3::Tag::read_from_path(folder.join(lengths[1].0)).unwrap();
    assert_eq!(tag.title(), Some("Morning mix (track 02)"));
    assert_eq!(tag.track(), Some(2));
    let manifest = std::fs::read_to_string(folder.join(".fincast.json")).unwrap();
    assert_eq!(manifest.matches("\"backend\": \"record\"").count(), 3);
    assert!(manifest.contains(MIX), "{manifest}");
    // The browser got the link as given, list and all: the shortened link
    // of the one video would not play the mix.
    assert_eq!(sandbox.read("browser.args").lines().last(), Some(MIX));

    // A shorter gap setting also cuts at the pause inside the second song.
    let sandbox = Sandbox::new(&three_songs());
    let output = sandbox.record(
        "youtube-video.json",
        MIX,
        &["--tracks", "--title", "Morning mix", "--track-gap", "0.3"],
    );
    assert_exit(&output, 0);
    assert!(
        text(&output.stderr).contains("3 song(s), cut at every silence of 0.3 seconds"),
        "the two seconds after the pause are a scrap, not a song: {}",
        text(&output.stderr)
    );
    let seconds = seconds_of(&sandbox.out().join("01 YouTube").join(lengths[1].0));
    assert!((seconds - 7.7).abs() < 0.3, "{seconds}");
}

#[test]
fn the_song_cut_off_by_the_length_limit_is_left_out() {
    if !ffmpeg_ready() {
        return;
    }
    let mut stream = vec![format(), tone(25.0), silence(1.5), tone(25.0), silence(1.5)];
    stream.push(tone(30.0));
    let sandbox = Sandbox::new(&stream);
    // The third song does not end within the time it is given for that
    // (none at all here; a quarter of an hour outside of tests).
    let output = sandbox
        .command("youtube-video.json")
        .env("FINCAST_RECORD_OVERTIME_SECS", "0")
        .args(["record", MIX, "--tracks", "--max-minutes", "1"])
        .args(["--silence", "2", "-o"])
        .arg(sandbox.out())
        .arg("--browser")
        .arg(sandbox.path("firefox"))
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("recorded 1:00 (the length limit was reached)"),
        "{stderr}"
    );
    assert!(
        stderr.contains(
            "the song that was playing when the limit was reached is left out (0:07 of it \
             were recorded)"
        ),
        "{stderr}"
    );
    let folder = sandbox.out().join("01 YouTube");
    let mut files: Vec<String> = std::fs::read_dir(&folder)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".mp3"))
        .collect();
    files.sort();
    assert_eq!(
        files,
        [
            "001 - YouTube mix (track 01).mp3",
            "002 - YouTube mix (track 02).mp3",
        ]
    );
}

#[test]
fn the_song_that_is_playing_at_the_limit_is_finished() {
    if !ffmpeg_ready() {
        return;
    }
    // The limit of one minute falls into the third song, which ends at
    // 1:13. The fourth is not wanted.
    let stream = [
        format(),
        tone(25.0),
        silence(1.5),
        tone(25.0),
        silence(1.5),
        tone(20.0),
        silence(1.5),
        tone(30.0),
    ];
    let sandbox = Sandbox::new(&stream);
    executable(&sandbox.path("chrome"), FAKE_CHROMIUM);
    let record = |sandbox: &Sandbox, overtime: Option<&str>| {
        let mut command = sandbox.command("youtube-video.json");
        if let Some(seconds) = overtime {
            command.env("FINCAST_RECORD_OVERTIME_SECS", seconds);
        }
        command
            .args(["record", MIX, "--tracks", "--max-minutes", "1"])
            .args(["--silence", "2", "-o"])
            .arg(sandbox.out())
            .arg("--browser")
            .arg(sandbox.path("chrome"))
            .output()
            .unwrap()
    };
    let output = record(&sandbox, None);
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("the song that is playing after 1:00 (--max-minutes) is over"),
        "{stderr}"
    );
    assert!(
        stderr.contains("recorded 1:13 (the song that was playing at the limit is over)"),
        "{stderr}"
    );
    assert!(
        stderr.contains("3 song(s), cut at every silence"),
        "{stderr}"
    );
    assert!(!stderr.contains("is left out"), "{stderr}");
    let folder = sandbox.out().join("01 YouTube");
    for (name, expected) in [
        ("001 - YouTube mix (track 01).mp3", 25.5),
        ("002 - YouTube mix (track 02).mp3", 25.7),
        ("003 - YouTube mix (track 03).mp3", 20.7),
    ] {
        let seconds = seconds_of(&folder.join(name));
        assert!((seconds - expected).abs() < 0.3, "{name}: {seconds}");
    }
    assert!(!folder.join("004 - YouTube mix (track 04).mp3").exists());

    // A song that does not end in the time it is given for that is cut off
    // after all, and left out.
    let sandbox = Sandbox::new(&[format(), tone(25.0), silence(1.5), tone(100.0)]);
    executable(&sandbox.path("chrome"), FAKE_CHROMIUM);
    let output = record(&sandbox, Some("10"));
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(
            "recorded 1:10 (the song that was playing after 1:00 had not ended 0:10 later)"
        ),
        "{stderr}"
    );
    assert!(
        stderr.contains(
            "the song that was playing when the limit was reached is left out (0:43 of it \
             were recorded)"
        ),
        "{stderr}"
    );
    assert!(stderr.contains("1 song(s)"), "{stderr}");
}

/// Packs JSON the way Firefox packs its session file, without compressing.
fn mozlz4(json: &str) -> Vec<u8> {
    let mut out = b"mozLz40\0".to_vec();
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    let mut rest = json.len() - 15;
    out.push(0xF0);
    while rest >= 255 {
        out.push(255);
        rest -= 255;
    }
    out.push(rest as u8);
    out.extend_from_slice(json.as_bytes());
    out
}

/// The session file of a tab that has played the first `songs` songs of a mix.
fn session_after(songs: usize) -> Vec<u8> {
    let pages = [
        (MIX.to_owned(), "First Song - YouTube"),
        (
            "https://www.youtube.com/watch?v=fixtureVid2&list=RDfixtureVid1&index=2".to_owned(),
            "(1) Second: Song? - YouTube",
        ),
        (
            "https://www.youtube.com/watch?v=fixtureVid3&list=RDfixtureVid1&index=3".to_owned(),
            "Third Song - YouTube",
        ),
    ];
    let shown: Vec<(&str, &str)> = pages[..songs]
        .iter()
        .map(|(url, title)| (url.as_str(), *title))
        .collect();
    session_of(&shown)
}

/// The session file of a tab that went through `pages` (address and title)
/// and shows the last of them.
fn session_of(pages: &[(&str, &str)]) -> Vec<u8> {
    let entries: Vec<String> = pages
        .iter()
        .map(|(url, title)| format!(r#"{{"url":"{url}","title":"{title}"}}"#))
        .collect();
    mozlz4(&format!(
        r#"{{"windows":[{{"selected":1,"tabs":[{{"index":{},"entries":[{}]}}]}}]}}"#,
        pages.len(),
        entries.join(",")
    ))
}

/// Stand-in for Firefox playing a mix: its session file shows the first
/// song at once, the second after two seconds, the third after four.
const FAKE_FIREFOX_WITH_SESSION: &str = r#"#!/bin/sh
printf '%s\n' "$@" > "$FAKE_BROWSER_LOG.args"
cp "$3/user.js" "$FAKE_BROWSER_LOG.prefs"
trap 'exit 0' TERM
backups="$3/sessionstore-backups"
mkdir -p "$backups"
show() {
  cp "$FAKE_SESSIONS/$1" "$backups/next" && mv "$backups/next" "$backups/recovery.jsonlz4"
}
show 1
sleep 2
show 2
sleep 2
show 3
while :; do sleep 0.1; done
"#;

#[test]
fn in_firefox_the_songs_of_a_mix_get_their_titles() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new(&[]);
    // The sound arrives in three parts: one second in, three seconds in and
    // five seconds in. In between, the browser moves on to the next song.
    let parts: [Vec<Message>; 3] = [
        vec![format(), silence(0.5), tone(19.0), silence(1.2)],
        vec![tone(19.0), silence(1.2)],
        vec![tone(6.0), silence(4.0)],
    ];
    let mut script = "#!/bin/sh\n".to_owned();
    for (number, part) in parts.iter().enumerate() {
        let bytes: Vec<u8> = part.iter().flat_map(Message::encode).collect();
        let file = sandbox.path(&format!("part-{number}.bin"));
        std::fs::write(&file, bytes).unwrap();
        script.push_str(&format!(
            "sleep {}\ncat '{}'\n",
            if number == 0 { 1 } else { 2 },
            file.display()
        ));
    }
    script.push_str("cat > /dev/null\n");
    executable(&sandbox.path("audiotap"), &script);
    for songs in 1..=3 {
        std::fs::create_dir_all(sandbox.path("sessions")).unwrap();
        std::fs::write(
            sandbox.path(&format!("sessions/{songs}")),
            session_after(songs),
        )
        .unwrap();
    }
    executable(&sandbox.path("firefox"), FAKE_FIREFOX_WITH_SESSION);

    let output = sandbox
        .command("youtube-video.json")
        .env("FAKE_SESSIONS", sandbox.path("sessions"))
        .args(["record", MIX, "--tracks", "--silence", "2", "-o"])
        .arg(sandbox.out())
        .args(["--collection", "Morning mix", "--browser"])
        .arg(sandbox.path("firefox"))
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(
            "3 song(s), cut where the page moved on to the next one; titles from Firefox"
        ),
        "{stderr}"
    );
    assert!(!stderr.contains("is an estimate"), "{stderr}");
    // The first song was an MP3 while the third was still playing.
    let first = stderr.find("[1] ok      001 - First Song.mp3");
    let over = stderr.find("  recorded 0:");
    assert!(first.is_some() && first < over, "{stderr}");

    let folder = sandbox.out().join("01 Morning mix");
    let songs = [
        ("001 - First Song.mp3", "First Song", 19.7),
        ("002 - Second Song.mp3", "Second: Song?", 19.7),
        ("003 - Third Song.mp3", "Third Song", 6.7),
    ];
    use id3::TagLike;
    for (name, title, expected) in songs {
        let file = folder.join(name);
        assert!(file.is_file(), "{name}: {stderr}");
        let seconds = seconds_of(&file);
        assert!((seconds - expected).abs() < 0.3, "{name}: {seconds}");
        let tag = id3::Tag::read_from_path(&file).unwrap();
        assert_eq!(tag.title(), Some(title));
        assert_eq!(tag.album(), Some("Morning mix"));
    }
    let manifest = std::fs::read_to_string(folder.join(".fincast.json")).unwrap();
    for video in ["fixtureVid1", "fixtureVid2", "fixtureVid3"] {
        assert!(
            manifest.contains(&format!("\"id\": \"youtube:{video}\"")),
            "{manifest}"
        );
        assert!(
            manifest.contains(&format!("https://www.youtube.com/watch?v={video}\"")),
            "{manifest}"
        );
    }
    // The profile was told to write its session file soon after a change.
    let prefs = sandbox.read("browser.prefs");
    assert!(
        prefs.contains("\"browser.sessionstore.interval.idle\", 2000"),
        "{prefs}"
    );
    assert_eq!(sandbox.read("ytdlp.log"), "", "yt-dlp was not run");

    // Recorded again, the same songs are recognised and not added twice.
    let again = sandbox
        .command("youtube-video.json")
        .env("FAKE_SESSIONS", sandbox.path("sessions"))
        .args(["record", MIX, "--tracks", "--silence", "2", "-o"])
        .arg(sandbox.out())
        .args(["--collection", "Morning mix", "--browser"])
        .arg(sandbox.path("firefox"))
        .output()
        .unwrap();
    assert_exit(&again, 0);
    let stderr = text(&again.stderr);
    assert!(
        stderr.contains("[2] already there  Second: Song?"),
        "{stderr}"
    );
    assert!(
        text(&again.stdout).contains("Converted 0, already there 3, failed 0"),
        "{}",
        text(&again.stdout)
    );
    let mp3s = std::fs::read_dir(&folder)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".mp3"))
        .count();
    assert_eq!(mp3s, 3);
}

#[test]
fn in_firefox_the_song_at_the_limit_is_finished_too() {
    if !ffmpeg_ready() {
        return;
    }
    // The second song plays from 0:20 to 1:10, across the limit of one
    // minute. Firefox tells of the third song when it has begun.
    let sandbox = Sandbox::new(&[]);
    let parts: [Vec<Message>; 3] = [
        vec![format(), silence(0.5), tone(19.0), silence(1.2)],
        vec![tone(50.0), silence(1.2)],
        vec![tone(6.0), silence(4.0)],
    ];
    let mut script = "#!/bin/sh\n".to_owned();
    for (number, part) in parts.iter().enumerate() {
        let file = sandbox.path(&format!("part-{number}.bin"));
        write_messages(&file, part);
        script.push_str(&format!(
            "sleep {}\ncat '{}'\n",
            if number == 0 { 1 } else { 2 },
            file.display()
        ));
    }
    script.push_str("cat > /dev/null\n");
    executable(&sandbox.path("audiotap"), &script);
    std::fs::create_dir_all(sandbox.path("sessions")).unwrap();
    for songs in 1..=3 {
        std::fs::write(
            sandbox.path(&format!("sessions/{songs}")),
            session_after(songs),
        )
        .unwrap();
    }
    executable(&sandbox.path("firefox"), FAKE_FIREFOX_WITH_SESSION);
    let output = sandbox
        .command("youtube-video.json")
        .env("FAKE_SESSIONS", sandbox.path("sessions"))
        .args(["record", MIX, "--tracks", "--max-minutes", "1"])
        .args(["--silence", "2", "-o"])
        .arg(sandbox.out())
        .arg("--browser")
        .arg(sandbox.path("firefox"))
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("recorded 1:11 (the song that was playing at the limit is over)"),
        "{stderr}"
    );
    assert!(
        stderr.contains("2 song(s), cut where the page moved on"),
        "{stderr}"
    );
    assert!(!stderr.contains("is left out"), "{stderr}");
    let folder = sandbox.out().join("01 YouTube");
    for (name, expected) in [
        ("001 - First Song.mp3", 19.7),
        ("002 - Second Song.mp3", 50.7),
    ] {
        let file = folder.join(name);
        assert!(file.is_file(), "{name}: {stderr}");
        let seconds = seconds_of(&file);
        assert!((seconds - expected).abs() < 0.3, "{name}: {seconds}");
    }
    assert!(!folder.join("003 - Third Song.mp3").exists());
}

#[test]
fn a_page_shown_before_the_first_song_is_not_a_song() {
    if !ffmpeg_ready() {
        return;
    }
    // The site asks a question first. Firefox notes the page of the first
    // song only when twenty seconds of it are recorded: that is not the
    // start of a second song.
    let sandbox = Sandbox::new(&[]);
    let parts: [Vec<Message>; 3] = [
        vec![format(), silence(0.5), tone(20.0)],
        vec![tone(5.0), silence(1.2), tone(3.0)],
        vec![tone(6.0), silence(4.0)],
    ];
    let mut script = "#!/bin/sh\n".to_owned();
    for (number, part) in parts.iter().enumerate() {
        let file = sandbox.path(&format!("part-{number}.bin"));
        write_messages(&file, part);
        script.push_str(&format!(
            "sleep {}\ncat '{}'\n",
            if number == 0 { 1 } else { 2 },
            file.display()
        ));
    }
    script.push_str("cat > /dev/null\n");
    executable(&sandbox.path("audiotap"), &script);
    let pages = [
        (
            "https://consent.youtube.com/m?continue=fixture",
            "Before you continue to YouTube",
        ),
        (MIX, "First Song - YouTube"),
        (
            "https://www.youtube.com/watch?v=fixtureVid2&list=RDfixtureVid1&index=2",
            "Second Song - YouTube",
        ),
    ];
    std::fs::create_dir_all(sandbox.path("sessions")).unwrap();
    for shown in 1..=3 {
        std::fs::write(
            sandbox.path(&format!("sessions/{shown}")),
            session_of(&pages[..shown]),
        )
        .unwrap();
    }
    executable(&sandbox.path("firefox"), FAKE_FIREFOX_WITH_SESSION);
    let output = sandbox
        .command("youtube-video.json")
        .env("FAKE_SESSIONS", sandbox.path("sessions"))
        .args(["record", MIX, "--tracks", "--silence", "2", "-o"])
        .arg(sandbox.out())
        .arg("--browser")
        .arg(sandbox.path("firefox"))
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("2 song(s), cut where the page moved on"),
        "{stderr}"
    );
    assert!(!stderr.contains("is an estimate"), "{stderr}");
    let folder = sandbox.out().join("01 YouTube");
    for (name, expected) in [
        ("001 - First Song.mp3", 25.7),
        ("002 - Second Song.mp3", 9.7),
    ] {
        let file = folder.join(name);
        assert!(file.is_file(), "{name}: {stderr}");
        let seconds = seconds_of(&file);
        assert!((seconds - expected).abs() < 0.3, "{name}: {seconds}");
    }
}

/// A recorder stand-in for a mix that plays in real time: two songs arrive,
/// then the third keeps playing until `$FAKE_WAIT_FOR` exists (for twenty
/// seconds at most), and what it does after that is `then`.
fn playing_until_the_second_song_is_filed(sandbox: &Sandbox, then: &str) {
    let write = |name: &str, messages: &[Message]| {
        write_messages(&sandbox.path(name), messages);
    };
    write(
        "two-songs.bin",
        &[
            format(),
            silence(0.5),
            tone(6.0),
            silence(1.5),
            tone(7.0),
            silence(1.5),
        ],
    );
    write("a-moment.bin", &[tone(0.2)]);
    let dir = sandbox.dir.path().display();
    executable(
        &sandbox.path("audiotap"),
        &format!(
            "#!/bin/sh\ncat '{dir}/two-songs.bin'\nn=0\n\
             while [ ! -f \"$FAKE_WAIT_FOR\" ] && [ $n -lt 100 ]; do\n  \
             cat '{dir}/a-moment.bin'; sleep 0.2; n=$((n+1))\ndone\n\
             [ -f \"$FAKE_WAIT_FOR\" ] && echo yes > '{dir}/filed-while-playing'\n{then}\n"
        ),
    );
    executable(&sandbox.path("chrome"), FAKE_CHROMIUM);
}

#[test]
fn every_song_is_an_mp3_as_soon_as_it_is_over() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new(&[]);
    write_messages(&sandbox.path("the-end.bin"), &[tone(6.0), silence(21.0)]);
    playing_until_the_second_song_is_filed(
        &sandbox,
        &format!(
            "cat '{}'\ncat > /dev/null",
            sandbox.path("the-end.bin").display()
        ),
    );
    let folder = sandbox.out().join("01 YouTube");
    let output = sandbox
        .command("youtube-video.json")
        .env(
            "FAKE_WAIT_FOR",
            folder.join("002 - Morning mix (track 02).mp3"),
        )
        .args(["record", MIX, "--tracks", "--title", "Morning mix"])
        .args(["--silence", "20", "-o"])
        .arg(sandbox.out())
        .arg("--browser")
        .arg(sandbox.path("chrome"))
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert_eq!(
        sandbox.read("filed-while-playing").trim(),
        "yes",
        "the second song was in the folder while the third was playing: {stderr}"
    );
    // In that order: two songs filed, the recording over, the third filed.
    let at = |what: &str| {
        stderr
            .find(what)
            .unwrap_or_else(|| panic!("{what}: {stderr}"))
    };
    let second = at("[2] ok      002 - Morning mix (track 02).mp3");
    let over = at("  recorded 0:");
    let third = at("[3] ok      003 - Morning mix (track 03).mp3");
    assert!(second < over && over < third, "{stderr}");
    assert!(
        stderr.contains(
            "3 song(s), cut at every silence of 1 seconds or more (--track-gap); only Firefox \
             shows fincast what is playing, so they are numbered"
        ),
        "{stderr}"
    );
    assert!(
        stderr.contains("01 YouTube: every song is added when it is over (profile music)"),
        "{stderr}"
    );
    for (name, expected) in [
        ("001 - Morning mix (track 01).mp3", 6.7),
        ("002 - Morning mix (track 02).mp3", 7.7),
    ] {
        let seconds = seconds_of(&folder.join(name));
        assert!((seconds - expected).abs() < 0.3, "{name}: {seconds}");
    }
    let third = seconds_of(&folder.join("003 - Morning mix (track 03).mp3"));
    assert!(
        third > 6.5,
        "what played while waiting, and six seconds: {third}"
    );
    // Without a known number of songs, the tag has the song's number alone.
    use id3::TagLike;
    let tag = id3::Tag::read_from_path(folder.join("002 - Morning mix (track 02).mp3")).unwrap();
    assert_eq!((tag.track(), tag.total_tracks()), (Some(2), None));
    // Nothing of the recording is left in the scratch folder's place.
    assert_eq!(sandbox.read("ytdlp.log"), "", "yt-dlp was not run");
}

#[test]
fn a_recording_that_breaks_off_keeps_the_songs_that_were_over() {
    if !ffmpeg_ready() {
        return;
    }
    // The recorder dies in the middle of the third song.
    let sandbox = Sandbox::new(&[]);
    playing_until_the_second_song_is_filed(&sandbox, "exit 3");
    let folder = sandbox.out().join("01 YouTube");
    let output = sandbox
        .command("youtube-video.json")
        .env(
            "FAKE_WAIT_FOR",
            folder.join("002 - Morning mix (track 02).mp3"),
        )
        .args(["record", MIX, "--tracks", "--title", "Morning mix"])
        .args(["--silence", "20", "-o"])
        .arg(sandbox.out())
        .arg("--browser")
        .arg(sandbox.path("chrome"))
        .output()
        .unwrap();
    assert_exit(&output, 2);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("the recorder stopped unexpectedly after 0:"),
        "{stderr}"
    );
    assert!(
        text(&output.stdout).contains("Converted 2, already there 0, failed 1"),
        "{}",
        text(&output.stdout)
    );
    let manifest = std::fs::read_to_string(folder.join(".fincast.json")).unwrap();
    assert_eq!(manifest.matches("\"backend\": \"record\"").count(), 2);
    for name in [
        "001 - Morning mix (track 01).mp3",
        "002 - Morning mix (track 02).mp3",
    ] {
        assert!(folder.join(name).is_file(), "{name}: {stderr}");
    }
    assert!(!folder.join("003 - Morning mix (track 03).mp3").exists());
}

#[test]
fn a_run_that_is_killed_keeps_the_songs_that_were_over() {
    if !ffmpeg_ready() {
        return;
    }
    // Ctrl-C while the third song plays: the recorder stand-in ends fincast
    // itself once the second song is in the folder.
    let sandbox = Sandbox::new(&[]);
    playing_until_the_second_song_is_filed(&sandbox, "kill -KILL $PPID\nsleep 1");
    executable(
        &sandbox.path("chrome"),
        "#!/bin/sh\necho $$ > \"$FAKE_BROWSER_LOG.pid\"\ntrap 'exit 0' TERM\n\
         while :; do sleep 0.1; done\n",
    );
    let folder = sandbox.out().join("01 YouTube");
    std::fs::create_dir_all(sandbox.path("tmp")).unwrap();
    let output = sandbox
        .command("youtube-video.json")
        .env("TMPDIR", sandbox.path("tmp"))
        .env(
            "FAKE_WAIT_FOR",
            folder.join("002 - Morning mix (track 02).mp3"),
        )
        .args(["record", MIX, "--tracks", "--title", "Morning mix"])
        .args(["--silence", "20", "-o"])
        .arg(sandbox.out())
        .arg("--browser")
        .arg(sandbox.path("chrome"))
        .output()
        .unwrap();
    // The browser stand-in outlives a fincast that could not tidy up.
    let browser = sandbox.read("browser.pid");
    let _ = Command::new("kill").arg(browser.trim()).status();
    assert_eq!(output.status.code(), None, "it was killed");
    let manifest = std::fs::read_to_string(folder.join(".fincast.json")).unwrap();
    assert_eq!(
        manifest.matches("\"backend\": \"record\"").count(),
        2,
        "{manifest}"
    );
    for (name, expected) in [
        ("001 - Morning mix (track 01).mp3", 6.7),
        ("002 - Morning mix (track 02).mp3", 7.7),
    ] {
        let seconds = seconds_of(&folder.join(name));
        assert!((seconds - expected).abs() < 0.3, "{name}: {seconds}");
    }

    // What it could not tidy up: its scratch folder with the recording, and
    // the browser profile. `fincast clean` removes both and nothing else.
    let left = |dir: &str, prefix: &str| -> Vec<PathBuf> {
        std::fs::read_dir(sandbox.path(dir))
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with(prefix))
            })
            .collect()
    };
    let scratch = left("tmp", "fincast-");
    assert_eq!(scratch.len(), 1, "{scratch:?}");
    assert!(scratch[0].join("tracks-0001/recording.wav").is_file());
    assert_eq!(left("recording", "session-profile-").len(), 1);
    // Something a conversion was writing when it was stopped.
    std::fs::write(folder.join("003 - Morning mix (track 03).mp3.part"), b"x").unwrap();
    let clean = |extra: &[&str]| {
        let output = sandbox
            .command("youtube-video.json")
            .env("TMPDIR", sandbox.path("tmp"))
            .args(["clean", "-o"])
            .arg(sandbox.out())
            .args(extra)
            .output()
            .unwrap();
        assert_exit(&output, 0);
        text(&output.stdout)
    };
    let preview = clean(&["--dry-run"]);
    assert!(
        preview.contains(&format!("would remove  {}", scratch[0].display())),
        "{preview}"
    );
    assert!(
        preview.contains("3 item(s)") && preview.contains("Nothing was removed (--dry-run)"),
        "{preview}"
    );
    assert!(scratch[0].is_dir());
    let report = clean(&[]);
    assert!(
        report.contains("Scratch folders of interrupted runs")
            && report.contains("Browser profiles of interrupted logins and recordings")
            && report.contains("Half-written files in the output folder")
            && report.contains("Removed 3 item(s)"),
        "{report}"
    );
    assert!(left("tmp", "fincast-").is_empty());
    assert!(left("recording", "session-profile-").is_empty());
    assert!(
        !folder
            .join("003 - Morning mix (track 03).mp3.part")
            .exists()
    );
    // The finished songs and the folder's list are untouched.
    assert!(folder.join("001 - Morning mix (track 01).mp3").is_file());
    assert!(folder.join("002 - Morning mix (track 02).mp3").is_file());
    assert_eq!(
        std::fs::read_to_string(folder.join(".fincast.json")).unwrap(),
        manifest
    );
    let report = clean(&[]);
    assert!(report.contains("Nothing to clean"), "{report}");
}

#[test]
fn a_song_that_began_just_before_the_limit_is_not_part_of_the_one_before() {
    if !ffmpeg_ready() {
        return;
    }
    // A minute of sound arrives at once: a song of 51 seconds (with a pause
    // of its own that the browser does not report), then the start of the
    // next one, cut off by the limit. Firefox only notes the second song
    // two seconds after the limit was reached.
    let sandbox = Sandbox::new(&[]);
    let stream = [
        format(),
        tone(25.0),
        silence(0.3),
        tone(25.9),
        silence(1.2),
        tone(30.0),
    ];
    let bytes: Vec<u8> = stream.iter().flat_map(Message::encode).collect();
    std::fs::write(sandbox.path("stream.bin"), bytes).unwrap();
    executable(
        &sandbox.path("audiotap"),
        &format!(
            "#!/bin/sh\nsleep 1\ncat '{}'\ncat > /dev/null\n",
            sandbox.path("stream.bin").display()
        ),
    );
    std::fs::create_dir_all(sandbox.path("sessions")).unwrap();
    for songs in 1..=3 {
        // The stand-in shows a third page after four seconds; by then
        // fincast has stopped looking.
        std::fs::write(
            sandbox.path(&format!("sessions/{songs}")),
            session_after(songs),
        )
        .unwrap();
    }
    executable(&sandbox.path("firefox"), FAKE_FIREFOX_WITH_SESSION);
    let output = sandbox
        .command("youtube-video.json")
        .env("FAKE_SESSIONS", sandbox.path("sessions"))
        .env("FINCAST_RECORD_SETTLE_SECS", "2")
        .env("FINCAST_RECORD_OVERTIME_SECS", "0")
        .args(["record", MIX, "--tracks", "--max-minutes", "1", "-o"])
        .arg(sandbox.out())
        .arg("--browser")
        .arg(sandbox.path("firefox"))
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("recorded 1:00 (the length limit was reached)"),
        "{stderr}"
    );
    assert!(
        stderr.contains("the song that was playing when the limit was reached is left out"),
        "{stderr}"
    );
    assert!(
        stderr.contains("1 song(s), cut where the page moved on"),
        "{stderr}"
    );
    let file = sandbox.out().join("01 YouTube/001 - First Song.mp3");
    assert!(file.is_file(), "{stderr}");
    let seconds = seconds_of(&file);
    assert!(
        (seconds - 51.7).abs() < 0.3,
        "the whole first song: {seconds}"
    );
    assert!(
        !sandbox
            .out()
            .join("01 YouTube/002 - Second Song.mp3")
            .exists()
    );
}

#[test]
fn tracks_are_for_recording_only() {
    let sandbox = Sandbox::new(&a_video());
    let output = sandbox
        .command("youtube-video.json")
        .args(["convert", "https://youtu.be/fixtureVid1", "--tracks", "-o"])
        .arg(sandbox.out())
        .output()
        .unwrap();
    assert_exit(&output, 1);
    assert!(
        text(&output.stderr).contains("--tracks is for recording"),
        "{}",
        text(&output.stderr)
    );
    let output = sandbox.record(
        "youtube-video.json",
        MIX,
        &["--tracks", "--track-gap", "0.05"],
    );
    assert_exit(&output, 2);
    assert!(
        text(&output.stderr).contains("a number of seconds between 0.2 and 30"),
        "{}",
        text(&output.stderr)
    );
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
