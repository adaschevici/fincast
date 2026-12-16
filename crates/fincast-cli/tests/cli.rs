//! End-to-end tests of the `fincast` binary.
//!
//! yt-dlp is replaced by `fixtures/bin/fake-yt-dlp.sh` (a shell script, hence
//! Unix only) so nothing touches the network. Each test copies the script
//! into its scratch area and marks the copy executable, so the checked-in
//! file needs no executable bit. Conversion tests need a real
//! `ffmpeg`; without it they skip, unless `FINCAST_REQUIRE_FFMPEG` is set.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use id3::TagLike;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn fixture(relative: &str) -> PathBuf {
    repo().join("fixtures").join(relative)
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

/// A scratch area with an output directory, a yt-dlp call log and no config.
struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Sandbox {
        let dir = tempfile::tempdir().unwrap();
        let ytdlp = dir.path().join("yt-dlp");
        std::fs::copy(fixture("bin/fake-yt-dlp.sh"), &ytdlp).unwrap();
        std::fs::set_permissions(&ytdlp, std::fs::Permissions::from_mode(0o755)).unwrap();
        Sandbox { dir }
    }

    /// The executable copy of the stand-in yt-dlp.
    fn ytdlp(&self) -> PathBuf {
        self.dir.path().join("yt-dlp")
    }

    fn out(&self) -> PathBuf {
        self.dir.path().join("out")
    }

    fn log(&self) -> PathBuf {
        self.dir.path().join("ytdlp.log")
    }

    /// Lines the fake yt-dlp logged that were downloads (not resolves).
    fn downloads(&self) -> usize {
        std::fs::read_to_string(self.log())
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains("--output"))
            .count()
    }

    fn command(&self, json_fixture: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_fincast"));
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.dir.path())
            .env("FINCAST_CONFIG", self.dir.path().join("no-config.toml"))
            .env("FINCAST_YTDLP", self.ytdlp())
            .env("FAKE_YTDLP_JSON", fixture("ytdlp").join(json_fixture))
            .env("FAKE_YTDLP_MEDIA_DIR", fixture("audio"))
            .env("FAKE_YTDLP_LOG", self.log())
            // Anything that slipped through to the network would fail fast:
            // nothing listens where the lookups and every other host go.
            .env("FINCAST_ITUNES_URL", "http://127.0.0.1:9")
            .env("HTTP_PROXY", "http://127.0.0.1:9")
            .env("HTTPS_PROXY", "http://127.0.0.1:9")
            .env("NO_PROXY", "127.0.0.1,localhost");
        command
    }

    fn convert(&self, json_fixture: &str, url: &str, extra: &[&str]) -> Output {
        self.command(json_fixture)
            .args(["convert", url, "-o"])
            .arg(self.out())
            .args(extra)
            .output()
            .unwrap()
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("{}: {err}", dir.display()))
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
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

const FEED_URL: &str = "https://feeds.example.org/feed.xml";
const PLAYLIST_URL: &str =
    "https://www.youtube.com/playlist?list=PLfixture0000000000000000000000001";

#[test]
fn podcast_feed_becomes_an_ordered_tagged_folder_and_reruns_are_incremental() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new();
    let output = sandbox.convert("rss-feed.json", FEED_URL, &[]);
    assert_exit(&output, 0);
    assert!(
        text(&output.stdout).contains("Converted 3, already there 0, failed 0"),
        "{}",
        text(&output.stdout)
    );

    let folder = sandbox.out().join("01 Fincast Fixture Show");
    assert_eq!(
        files_in(&folder),
        [
            ".fincast.json",
            "001 - Episode 1 Hello World.mp3",
            "002 - Episode 2 Already small.mp3",
            "003 - Episode 3 Uber Wasser - Finale.mp3",
        ],
        "oldest episode first, FAT-safe ASCII names"
    );

    let tag =
        id3::Tag::read_from_path(folder.join("003 - Episode 3 Uber Wasser - Finale.mp3")).unwrap();
    assert_eq!(tag.version(), id3::Version::Id3v23);
    assert_eq!(
        tag.title(),
        Some("Episode 3: Über Wasser – \"Finale\"?"),
        "tags keep the real title"
    );
    assert_eq!(tag.album(), Some("Fincast Fixture Show"));
    assert_eq!(
        tag.artist(),
        Some("Fincast Fixture Show"),
        "falls back to the show when no author is known"
    );
    assert_eq!((tag.track(), tag.total_tracks()), (Some(3), Some(3)));
    assert_eq!(tag.year(), Some(2024));
    assert_eq!(
        tag.get("TDAT").and_then(|frame| frame.content().text()),
        Some("0301")
    );
    assert_eq!(
        tag.comments().next().unwrap().text,
        "https://feeds.example.org/audio/tone-3s.m4a"
    );
    assert!(tag.pictures().next().is_none(), "no cover art by default");

    // Episode 1 was a 128 kbps stereo MP3 with its own tags: re-encoded and retagged.
    let tag = id3::Tag::read_from_path(folder.join("001 - Episode 1 Hello World.mp3")).unwrap();
    assert_eq!(tag.title(), Some("Episode 1: Hello/World"));
    assert_eq!(tag.frames().count(), 7, "only fincast's frames");

    let manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(folder.join(".fincast.json")).unwrap())
            .unwrap();
    assert_eq!(
        manifest["collection"]["id"],
        "feed:https://feeds.example.org/feed.xml"
    );
    let ids: Vec<&str> = manifest["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "guid:fixture-ep-1",
            "guid:fixture-ep-2",
            "guid:fixture-ep-3"
        ]
    );
    assert_eq!(sandbox.downloads(), 3);

    // Second run: nothing new, nothing downloaded, same folder.
    let output = sandbox.convert("rss-feed.json", FEED_URL, &[]);
    assert_exit(&output, 0);
    assert!(
        text(&output.stdout).contains("Converted 0, already there 3, failed 0"),
        "{}",
        text(&output.stdout)
    );
    assert_eq!(sandbox.downloads(), 3, "no new downloads");
    assert_eq!(files_in(&sandbox.out()), ["01 Fincast Fixture Show"]);

    // Listened-to episodes that were deleted do not come back...
    std::fs::remove_file(folder.join("001 - Episode 1 Hello World.mp3")).unwrap();
    assert_exit(&sandbox.convert("rss-feed.json", FEED_URL, &[]), 0);
    assert!(!folder.join("001 - Episode 1 Hello World.mp3").exists());
    // ...unless forced.
    assert_exit(
        &sandbox.convert("rss-feed.json", FEED_URL, &["--force", "--limit", "3"]),
        0,
    );
    assert!(folder.join("001 - Episode 1 Hello World.mp3").exists());
    assert_eq!(
        files_in(&folder).len(),
        4,
        "same names and numbers as before"
    );
}

#[test]
fn limit_keeps_the_most_recent_episodes_and_later_runs_append() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new();
    assert_exit(
        &sandbox.convert("rss-feed.json", FEED_URL, &["--limit", "2"]),
        0,
    );
    let folder = sandbox.out().join("01 Fincast Fixture Show");
    assert_eq!(
        files_in(&folder),
        [
            ".fincast.json",
            "001 - Episode 2 Already small.mp3",
            "002 - Episode 3 Uber Wasser - Finale.mp3"
        ]
    );

    // A wider run adds the older episode after the existing ones and says so.
    let output = sandbox.convert("rss-feed.json", FEED_URL, &[]);
    assert_exit(&output, 0);
    assert!(
        text(&output.stderr).contains("older than ones already in this folder"),
        "{}",
        text(&output.stderr)
    );
    assert!(folder.join("003 - Episode 1 Hello World.mp3").exists());
}

#[test]
fn since_and_newest_order() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new();
    let output = sandbox.convert(
        "rss-feed.json",
        FEED_URL,
        &["--since", "2024-01-02", "--order", "newest"],
    );
    assert_exit(&output, 0);
    assert_eq!(
        files_in(&sandbox.out().join("01 Fincast Fixture Show")),
        [
            ".fincast.json",
            "001 - Episode 3 Uber Wasser - Finale.mp3",
            "002 - Episode 2 Already small.mp3"
        ]
    );
}

#[test]
fn youtube_playlist_keeps_playlist_order_with_the_music_profile() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new();
    let output = sandbox.convert("youtube-playlist.json", PLAYLIST_URL, &[]);
    assert_exit(&output, 0);
    assert!(
        text(&output.stderr).contains("profile music"),
        "{}",
        text(&output.stderr)
    );
    let folder = sandbox.out().join("01 Swim Set Long & Steady");
    assert_eq!(
        files_in(&folder),
        [
            ".fincast.json",
            "001 - Opening Theme (Live).mp3",
            "002 - Zweites Stuck Wellen.mp3",
            "003 - Closing Track.mp3",
        ],
        "private entry skipped, order kept"
    );
    let tag = id3::Tag::read_from_path(folder.join("002 - Zweites Stuck Wellen.mp3")).unwrap();
    assert_eq!(tag.title(), Some("Zweites Stück: “Wellen”"));
    assert_eq!(tag.artist(), Some("Künstler Zwei"));
    assert_eq!(tag.album(), Some("Swim Set: Long & Steady"));
    assert_eq!(
        tag.comments().next().unwrap().text,
        "https://www.youtube.com/watch?v=ccccccccc_3"
    );
    assert_eq!(tag.year(), None, "flat playlists carry no dates");
}

#[test]
fn one_failing_item_gives_exit_code_2_and_the_rest_still_convert() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new();
    let output = sandbox
        .command("youtube-playlist.json")
        .env("FAKE_YTDLP_FAIL_MATCH", "ccccccccc_3")
        .args(["convert", PLAYLIST_URL, "-o"])
        .arg(sandbox.out())
        .output()
        .unwrap();
    assert_exit(&output, 2);
    let stdout = text(&output.stdout);
    assert!(
        stdout.contains("Converted 2, already there 0, failed 1"),
        "{stdout}"
    );
    assert!(
        stdout.contains("Zweites Stück"),
        "failure is named: {stdout}"
    );
    let folder = sandbox.out().join("01 Swim Set Long & Steady");
    assert_eq!(
        files_in(&folder),
        [
            ".fincast.json",
            "001 - Opening Theme (Live).mp3",
            "002 - Closing Track.mp3"
        ]
    );

    // The failed item is retried on the next run and appended.
    assert_exit(
        &sandbox.convert("youtube-playlist.json", PLAYLIST_URL, &[]),
        0,
    );
    assert!(folder.join("003 - Zweites Stuck Wellen.mp3").exists());
}

#[test]
fn single_video_and_linkedin_post_are_filed_under_channel_and_author() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new();
    assert_exit(
        &sandbox.convert(
            "youtube-video.json",
            "https://youtu.be/fixtureVid1",
            &["--profile", "speech"],
        ),
        0,
    );
    let linkedin =
        "https://www.linkedin.com/posts/janeexample_build-times-activity-7123456789012345678-AbCd";
    let output = sandbox.convert("linkedin-post.json", linkedin, &[]);
    assert_exit(&output, 0);
    assert!(
        text(&output.stderr).contains("profile speech"),
        "LinkedIn defaults to speech"
    );

    assert_eq!(
        files_in(&sandbox.out()),
        ["01 Fixture Talks", "02 Jane Example"]
    );
    assert_eq!(
        files_in(&sandbox.out().join("01 Fixture Talks")),
        [
            ".fincast.json",
            "001 - Why Swimmers Count Strokes A Short Talk.mp3"
        ]
    );
    let post = "001 - How we cut our build times in half.mp3";
    assert_eq!(
        files_in(&sandbox.out().join("02 Jane Example")),
        [".fincast.json", post]
    );
    let tag = id3::Tag::read_from_path(sandbox.out().join("02 Jane Example").join(post)).unwrap();
    assert_eq!(tag.artist(), Some("Jane Example"));
    assert_eq!(tag.comments().next().unwrap().text, linkedin);
}

#[test]
fn linkedin_event_links_are_read_from_their_comments_page() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new();
    // The address the browser shows; yt-dlp can only read the /comments/ page.
    let output = sandbox.convert(
        "linkedin-event.json",
        "https://www.linkedin.com/events/7000000000000000001/",
        &["--collection", "Design Talks"],
    );
    assert_exit(&output, 0);
    let log = std::fs::read_to_string(sandbox.log()).unwrap();
    let resolves: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("--dump-single-json"))
        .collect();
    assert_eq!(resolves.len(), 1, "{log}");
    assert!(
        resolves[0].ends_with("https://www.linkedin.com/events/7000000000000000001/comments/"),
        "{log}"
    );
    assert!(
        text(&output.stderr).contains("profile speech"),
        "LinkedIn defaults to speech"
    );
    assert_eq!(
        files_in(&sandbox.out().join("01 Design Talks")),
        [
            ".fincast.json",
            "001 - Fixture Talks Live Opening Session Part 1 of 4.mp3"
        ]
    );
}

#[test]
fn collection_option_gathers_everything_in_one_folder() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new();
    assert_exit(
        &sandbox.convert(
            "youtube-video.json",
            "https://youtu.be/fixtureVid1",
            &["--collection", "Monday Swim"],
        ),
        0,
    );
    let linkedin =
        "https://www.linkedin.com/posts/janeexample_build-times-activity-7123456789012345678-AbCd";
    assert_exit(
        &sandbox.convert(
            "linkedin-post.json",
            linkedin,
            &["--collection", "Monday Swim"],
        ),
        0,
    );
    assert_eq!(files_in(&sandbox.out()), ["01 Monday Swim"]);
    let files = files_in(&sandbox.out().join("01 Monday Swim"));
    assert_eq!(files.len(), 3);
    assert!(files[1].starts_with("001 - Why Swimmers"));
    assert!(files[2].starts_with("002 - How we cut"));
}

#[test]
fn long_items_can_be_split_into_parts() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new();
    let media = sandbox.dir.path().join("media");
    std::fs::create_dir(&media).unwrap();
    let status = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
        ])
        .arg("sine=frequency=440:duration=130:sample_rate=44100")
        .args(["-c:a", "aac", "-b:a", "32k"])
        .arg(media.join("long.m4a"))
        .status()
        .unwrap();
    assert!(status.success());

    let output = sandbox
        .command("youtube-video.json")
        .env("FAKE_YTDLP_MEDIA_DIR", &media)
        .env("FAKE_YTDLP_DEFAULT_MEDIA", "long.m4a")
        .args([
            "convert",
            "https://youtu.be/fixtureVid1",
            "--split",
            "1",
            "--profile",
            "speech",
            "-o",
        ])
        .arg(sandbox.out())
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let folder = sandbox.out().join("01 Fixture Talks");
    assert_eq!(
        files_in(&folder),
        [
            ".fincast.json",
            "001 - Why Swimmers Count Strokes A Short Talk (part 01 of 03).mp3",
            "001 - Why Swimmers Count Strokes A Short Talk (part 02 of 03).mp3",
            "001 - Why Swimmers Count Strokes A Short Talk (part 03 of 03).mp3",
        ]
    );
    let tag = id3::Tag::read_from_path(
        folder.join("001 - Why Swimmers Count Strokes A Short Talk (part 02 of 03).mp3"),
    )
    .unwrap();
    assert_eq!(
        tag.title(),
        Some("Why Swimmers Count Strokes: A Short Talk (part 2 of 3)")
    );
    let manifest = std::fs::read_to_string(folder.join(".fincast.json")).unwrap();
    assert_eq!(
        manifest.matches("(part 0").count(),
        3,
        "all parts recorded for the one item"
    );
}

/// Serves one iTunes-lookup-shaped answer on a local port.
fn serve_lookup_once(body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    format!("http://{address}")
}

/// A local web server: for each path, the status line, extra header lines
/// and body it answers with. Other paths answer 404.
fn serve_pages(pages: Vec<(&'static str, &'static str, String)>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut request = [0u8; 4096];
            let read = stream.read(&mut request).unwrap_or(0);
            let request = String::from_utf8_lossy(&request[..read]).into_owned();
            let asked = request.split_whitespace().nth(1).unwrap_or("/");
            let path = asked.split('?').next().unwrap_or(asked);
            let (head, body) = pages
                .iter()
                .find(|(page, _, _)| *page == path)
                .map_or(("404 Not Found\r\n", String::new()), |(_, head, body)| {
                    (*head, body.clone())
                });
            let response = format!(
                "HTTP/1.1 {head}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    format!("http://{address}")
}

#[test]
fn a_feed_that_moved_or_ended_is_looked_for_elsewhere() {
    let sandbox = Sandbox::new();
    let lookup = include_str!("../../../fixtures/itunes/lookup-show.json");
    let site = serve_pages(vec![
        // A show that changed its host left a forward behind.
        (
            "/moved.xml",
            "302 Found\r\nLocation: /new-home.xml\r\n",
            String::new(),
        ),
        ("/new-home.xml", "200 OK\r\n", "<rss/>".to_owned()),
        // Apple's directory knows where another show is now.
        (
            "/lookup",
            "200 OK\r\nContent-Type: text/javascript\r\n",
            lookup.to_owned(),
        ),
    ]);
    // yt-dlp finds nothing at the old addresses.
    let run = |args: &[&str]| {
        sandbox
            .command("rss-feed.json")
            .env("FINCAST_ITUNES_URL", &site)
            .env(
                "FAKE_YTDLP_ERROR",
                "[generic] feed: Unable to download webpage: HTTP Error 404: Not Found",
            )
            .env("FAKE_YTDLP_ERROR_MATCH", "moved.xml")
            .args(args)
            .output()
            .unwrap()
    };

    let moved = format!("{site}/moved.xml");
    let output = run(&["plan", &moved]);
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(&format!("note: {moved} has moved to {site}/new-home.xml")),
        "{stderr}"
    );
    assert!(text(&output.stdout).contains("Fincast Fixture Show"));

    // Nothing forwards and nobody knows better: said plainly.
    let ended = format!("{site}/ended-moved.xml");
    let output = run(&["plan", &ended]);
    assert_exit(&output, 1);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("there is no feed at this address any more"),
        "{stderr}"
    );
    assert!(stderr.contains("HTTP Error 404"), "{stderr}");

    // With the show's page at Apple on the same line of the links file,
    // Apple's directory is asked where the show is now.
    let links = sandbox.dir.path().join("links.txt");
    std::fs::write(
        &links,
        format!("# A show\n{ended} https://podcasts.apple.com/podcast/id1200361736\n"),
    )
    .unwrap();
    let _ = std::fs::remove_file(sandbox.log());
    let output = run(&["plan", "--from-file", links.to_str().unwrap()]);
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(&format!(
            "note: {ended} no longer works; \"Fixture Publisher Daily\" was found through \
             https://podcasts.apple.com/podcast/id1200361736 instead"
        )),
        "{stderr}"
    );
    let log = std::fs::read_to_string(sandbox.log()).unwrap();
    assert!(log.contains("https://feeds.example.org/daily.xml"), "{log}");
    assert!(text(&output.stdout).contains("Fixture Publisher Daily"));
}

#[test]
fn apple_show_goes_through_its_public_feed() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new();
    let lookup = serve_lookup_once(include_str!("../../../fixtures/itunes/lookup-show.json"));
    let output = sandbox
        .command("rss-feed.json")
        .env("FINCAST_ITUNES_URL", &lookup)
        .args([
            "convert",
            "https://podcasts.apple.com/us/podcast/fixture-publisher-daily/id1200361736",
            "--limit",
            "1",
            "-o",
        ])
        .arg(sandbox.out())
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let log = std::fs::read_to_string(sandbox.log()).unwrap();
    assert!(
        log.contains("https://feeds.example.org/daily.xml"),
        "yt-dlp was given the public feed: {log}"
    );

    let folder = sandbox.out().join("01 Fixture Publisher Daily");
    let file = folder.join("001 - Episode 3 Uber Wasser - Finale.mp3");
    let tag = id3::Tag::read_from_path(file).unwrap();
    assert_eq!(tag.album(), Some("Fixture Publisher Daily"));
    assert_eq!(tag.artist(), Some("Fixture Publisher"));
    let manifest = std::fs::read_to_string(folder.join(".fincast.json")).unwrap();
    assert!(
        manifest.contains("\"id\": \"apple:show:1200361736\""),
        "{manifest}"
    );
}

#[test]
fn apple_show_without_public_feed_is_refused_with_exit_code_3() {
    let sandbox = Sandbox::new();
    let lookup = serve_lookup_once(include_str!("../../../fixtures/itunes/lookup-no-feed.json"));
    let output = sandbox
        .command("rss-feed.json")
        .env("FINCAST_ITUNES_URL", &lookup)
        .args([
            "convert",
            "https://podcasts.apple.com/us/podcast/members-only-stories/id1555555555",
            "-o",
        ])
        .arg(sandbox.out())
        .output()
        .unwrap();
    assert_exit(&output, 3);
    assert!(
        text(&output.stdout).contains("no public RSS feed"),
        "{}",
        text(&output.stdout)
    );
    assert!(
        !sandbox.log().exists(),
        "yt-dlp is never asked to try anyway"
    );
}

#[test]
fn spotify_is_refused_with_exit_code_3_and_never_reaches_a_backend() {
    let sandbox = Sandbox::new();
    for url in [
        "https://open.spotify.com/show/4rOoJ6Egrf8K2IrywzwOMk",
        "spotify:episode:0abc",
        "https://open.spotify.com/track/1",
    ] {
        let output = sandbox.convert("rss-feed.json", url, &[]);
        assert_exit(&output, 3);
        assert!(
            text(&output.stdout).contains("never downloads from Spotify"),
            "{}",
            text(&output.stdout)
        );
    }
    assert!(
        !sandbox.log().exists(),
        "yt-dlp must not be run for Spotify links"
    );
    assert!(!sandbox.out().exists() || files_in(&sandbox.out()).is_empty());
}

#[test]
fn drm_reported_by_the_backend_is_exit_code_3() {
    let sandbox = Sandbox::new();
    let output = sandbox
        .command("youtube-video.json")
        .env(
            "FAKE_YTDLP_ERROR",
            "[youtube] fixtureDrm1: This video is DRM protected",
        )
        .args(["convert", "https://youtu.be/fixtureDrm1", "-o"])
        .arg(sandbox.out())
        .output()
        .unwrap();
    assert_exit(&output, 3);
    assert!(
        text(&output.stdout).contains("never circumvents DRM"),
        "{}",
        text(&output.stdout)
    );
}

#[test]
fn drm_flagged_in_the_plan_is_refused_before_any_download() {
    let sandbox = Sandbox::new();
    let output = sandbox.convert(
        "youtube-video-drm.json",
        "https://youtu.be/fixtureDrm1",
        &[],
    );
    assert_exit(&output, 3);
    assert_eq!(sandbox.downloads(), 0);
}

#[test]
fn bot_check_is_reported_not_evaded() {
    let sandbox = Sandbox::new();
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
        text(&output.stdout).contains("does not work around bot checks"),
        "{}",
        text(&output.stdout)
    );
}

#[test]
fn plan_prints_a_table_or_json_and_writes_nothing() {
    let sandbox = Sandbox::new();
    let output = sandbox
        .command("rss-feed.json")
        .args(["plan", FEED_URL])
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let stdout = text(&output.stdout);
    assert!(
        stdout.starts_with("Fincast Fixture Show\n  3 item(s), feed"),
        "{stdout}"
    );
    let first = stdout.find("Episode 1: Hello/World").unwrap();
    let last = stdout.find("Episode 3:").unwrap();
    assert!(first < last, "oldest first: {stdout}");

    let output = sandbox
        .command("rss-feed.json")
        .args(["plan", "--json", "--limit", "1", FEED_URL])
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let plans: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(plans[0]["collection"]["kind"], "feed");
    assert_eq!(plans[0]["backend"], "ytdlp");
    assert_eq!(plans[0]["items"].as_array().unwrap().len(), 1);
    assert_eq!(plans[0]["items"][0]["id"], "guid:fixture-ep-3");
    assert_eq!(sandbox.downloads(), 0);
    assert!(!sandbox.out().exists());
}

#[test]
fn native_backend_is_not_available_yet() {
    let sandbox = Sandbox::new();
    let output = sandbox
        .command("rss-feed.json")
        .args(["plan", "--backend", "native", FEED_URL])
        .output()
        .unwrap();
    assert_exit(&output, 3);
    assert!(
        text(&output.stderr).contains("--backend auto"),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn cookies_are_passed_as_a_private_temp_file_and_never_printed() {
    let sandbox = Sandbox::new();
    let secret = "# Netscape HTTP Cookie File\n.example.org\tTRUE\t/\tTRUE\t0\tSESSION\tsuper-secret-value\n";
    let output = sandbox
        .command("rss-feed.json")
        .env("FINCAST_COOKIES", secret)
        .args(["-vv", "plan", FEED_URL])
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let log = std::fs::read_to_string(sandbox.log()).unwrap();
    assert!(
        log.contains("--cookies "),
        "yt-dlp got a cookies file: {log}"
    );
    let everything = format!("{}{}{log}", text(&output.stdout), text(&output.stderr));
    assert!(
        !everything.contains("super-secret-value"),
        "cookie content leaked"
    );

    let cookie_path = log
        .split("--cookies ")
        .nth(1)
        .unwrap()
        .split(' ')
        .next()
        .unwrap();
    assert!(
        !Path::new(cookie_path).exists(),
        "temporary cookies file is removed on exit"
    );
}

#[test]
fn missing_ytdlp_is_exit_code_1_with_install_advice() {
    let sandbox = Sandbox::new();
    let output = sandbox
        .command("rss-feed.json")
        .env("FINCAST_YTDLP", "fincast-no-such-yt-dlp")
        .args(["plan", FEED_URL])
        .output()
        .unwrap();
    assert_exit(&output, 1);
    assert!(
        text(&output.stderr).contains("yt-dlp was not found"),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn several_links_are_looked_up_at_the_same_time_and_stay_in_order() {
    let sandbox = Sandbox::new();
    let links: Vec<String> = (1..=4)
        .map(|number| format!("https://feeds.example.org/show-{number}.xml"))
        .collect();
    // What the stand-in yt-dlp logged: a line per start, "done URL" per end.
    let starts_before_the_first_end = |lookups: Option<&str>| {
        let _ = std::fs::remove_file(sandbox.log());
        let mut command = sandbox.command("rss-feed.json");
        if let Some(lookups) = lookups {
            command.env("FINCAST_LOOKUPS", lookups);
        }
        let output = command
            .env("FAKE_YTDLP_RESOLVE_SECONDS", "1")
            .arg("plan")
            .args(&links)
            .output()
            .unwrap();
        assert_exit(&output, 0);
        assert_eq!(
            text(&output.stdout).matches("Fincast Fixture Show").count(),
            4
        );
        let log = std::fs::read_to_string(sandbox.log()).unwrap();
        assert_eq!(log.matches("done ").count(), 4, "{log}");
        log.lines()
            .take_while(|line| !line.starts_with("done "))
            .count()
    };
    assert_eq!(starts_before_the_first_end(None), 4, "all four at once");
    assert_eq!(starts_before_the_first_end(Some("2")), 2);
    assert_eq!(
        starts_before_the_first_end(Some("1")),
        1,
        "one after another"
    );

    // Whatever finishes first, the results come in the order of the links.
    let output = sandbox
        .command("rss-feed.json")
        .env("FAKE_YTDLP_ERROR", "Unable to download webpage")
        .arg("plan")
        .args(&links)
        .output()
        .unwrap();
    let stderr = text(&output.stderr);
    let places: Vec<usize> = links
        .iter()
        .map(|link| {
            stderr
                .find(&format!("error: {link}"))
                .unwrap_or_else(|| panic!("{stderr}"))
        })
        .collect();
    assert!(places.is_sorted(), "{stderr}");
}

#[test]
fn a_missing_tool_stops_the_run_at_the_first_link() {
    let sandbox = Sandbox::new();
    let other = "https://feeds.example.org/other.xml";
    // Said once, not for every link, and with the way that needs no install.
    for command in [
        vec!["convert", FEED_URL, other],
        vec!["convert", "--pick", FEED_URL, other],
    ] {
        let output = sandbox
            .command("rss-feed.json")
            .env("FINCAST_YTDLP", "fincast-no-such-yt-dlp")
            .env("FINCAST_PICK", "all")
            .args(&command)
            .arg("-o")
            .arg(sandbox.out())
            .output()
            .unwrap();
        assert_exit(&output, 1);
        let stderr = text(&output.stderr);
        assert_eq!(
            stderr.matches("yt-dlp was not found").count(),
            1,
            "{stderr}"
        );
        assert!(stderr.contains("--tools container"), "{stderr}");
        assert!(!stderr.contains("other.xml"), "{stderr}");
    }
    let output = sandbox
        .command("rss-feed.json")
        .env("FINCAST_YTDLP", "fincast-no-such-yt-dlp")
        .args(["plan", FEED_URL, other])
        .output()
        .unwrap();
    assert_exit(&output, 1);
    let stderr = text(&output.stderr);
    assert_eq!(
        stderr.matches("yt-dlp was not found").count(),
        1,
        "{stderr}"
    );
    assert!(stderr.contains("FINCAST_TOOLS=container"), "{stderr}");

    // The same when the converter is the one that is missing: the first
    // episode says so, the other two are not tried.
    let output = sandbox
        .command("rss-feed.json")
        .env("FINCAST_FFMPEG", "fincast-no-such-ffmpeg")
        .env("FINCAST_FFPROBE", "fincast-no-such-ffprobe")
        .args(["convert", FEED_URL, "-o"])
        .arg(sandbox.out())
        .output()
        .unwrap();
    assert_exit(&output, 1);
    let stderr = text(&output.stderr);
    assert_eq!(stderr.matches("was not found").count(), 1, "{stderr}");
    assert!(stderr.contains("--tools container"), "{stderr}");
    assert_eq!(sandbox.downloads(), 1, "{stderr}");
}

#[test]
fn bad_input_is_exit_code_1() {
    let sandbox = Sandbox::new();
    assert_exit(
        &sandbox
            .command("rss-feed.json")
            .args(["plan", "not a url"])
            .output()
            .unwrap(),
        1,
    );
    assert_exit(
        &sandbox
            .command("rss-feed.json")
            .args(["plan", FEED_URL, "--since", "soon"])
            .output()
            .unwrap(),
        1,
    );
    assert_exit(
        &sandbox
            .command("rss-feed.json")
            .args(["convert"])
            .output()
            .unwrap(),
        1,
    );
    let output = sandbox.convert(
        "rss-feed.json",
        FEED_URL,
        &["--normalize", "--profile", "source"],
    );
    assert_exit(&output, 1);
}

#[test]
fn urls_can_come_from_a_file() {
    let sandbox = Sandbox::new();
    let feeds = sandbox.dir.path().join("feeds.txt");
    std::fs::write(
        &feeds,
        format!("# saved feeds\n{FEED_URL}  # the fixture show\n\n"),
    )
    .unwrap();
    let output = sandbox
        .command("rss-feed.json")
        .args(["plan", "--from-file"])
        .arg(&feeds)
        .output()
        .unwrap();
    assert_exit(&output, 0);
    assert!(text(&output.stdout).contains("Fincast Fixture Show"));
}

#[test]
fn convert_then_sync_puts_files_on_the_device_in_order() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new();
    assert_exit(&sandbox.convert("rss-feed.json", FEED_URL, &[]), 0);
    assert_exit(
        &sandbox.convert("youtube-playlist.json", PLAYLIST_URL, &[]),
        0,
    );
    let device = sandbox.dir.path().join("SWIM PRO");
    std::fs::create_dir(&device).unwrap();

    let output = sandbox
        .command("rss-feed.json")
        .args(["sync", "--from"])
        .arg(sandbox.out())
        .arg("--to")
        .arg(&device)
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let stdout = text(&output.stdout);
    let copies: Vec<&str> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("copy     "))
        .collect();
    assert_eq!(
        copies,
        [
            "01 Fincast Fixture Show/001 - Episode 1 Hello World.mp3",
            "01 Fincast Fixture Show/002 - Episode 2 Already small.mp3",
            "01 Fincast Fixture Show/003 - Episode 3 Uber Wasser - Finale.mp3",
            "02 Swim Set Long & Steady/001 - Opening Theme (Live).mp3",
            "02 Swim Set Long & Steady/002 - Zweites Stuck Wellen.mp3",
            "02 Swim Set Long & Steady/003 - Closing Track.mp3",
        ]
    );
    assert_eq!(
        files_in(&device.join("01 Fincast Fixture Show")).len(),
        3,
        "no manifest on the device"
    );

    // Nothing to do the second time.
    let output = sandbox
        .command("rss-feed.json")
        .args(["sync", "--from"])
        .arg(sandbox.out())
        .arg("--to")
        .arg(&device)
        .output()
        .unwrap();
    assert_exit(&output, 0);
    assert!(
        text(&output.stdout).contains("Copied 0 file(s)"),
        "{}",
        text(&output.stdout)
    );
}

/// A stand-in for the library of the Podcasts app.
fn podcasts_library(dir: &Path) -> PathBuf {
    let path = dir.join("MTLibrary.sqlite");
    let connection = rusqlite::Connection::open(&path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE ZMTPODCAST (Z_PK INTEGER PRIMARY KEY, ZTITLE VARCHAR, ZAUTHOR VARCHAR, \
             ZFEEDURL VARCHAR, ZSTORECOLLECTIONID INTEGER, ZSUBSCRIBED INTEGER);
             INSERT INTO ZMTPODCAST VALUES
               (1, 'Morning Laps', 'Pool Radio', 'https://example.org/laps.xml', 1234567890, 1),
               (2, 'A Quiet Hour', NULL, 'https://example.org/quiet.xml', NULL, 1),
               (3, 'Played Once', 'Somebody', 'https://example.org/once.xml', 1234567891, 0),
               (4, 'Nowhere', NULL, NULL, NULL, 1);",
        )
        .unwrap();
    path
}

#[test]
fn the_shows_followed_in_apple_podcasts_are_listed_and_converted() {
    let sandbox = Sandbox::new();
    let library = podcasts_library(sandbox.dir.path());
    let run = |args: &[&str]| {
        sandbox
            .command("rss-feed.json")
            .env("FINCAST_APPLE_PODCASTS_LIBRARY", &library)
            .args(args)
            .output()
            .unwrap()
    };

    let output = run(&["shows"]);
    assert_exit(&output, 0);
    let stdout = text(&output.stdout);
    assert!(
        stdout.starts_with(
            "Shows you follow in Apple Podcasts (3):\n  A Quiet Hour\n    https://example.org/quiet.xml\n  Morning Laps (Pool Radio)\n    https://example.org/laps.xml\n  Nowhere\n    no public feed address in the library\n"
        ),
        "{stdout}"
    );
    assert!(!stdout.contains("Played Once"), "{stdout}");
    assert!(
        stdout.contains(
            "1 more is in the library without being followed: `fincast shows --all` lists it too."
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains("fincast convert --followed --since 7d"),
        "{stdout}"
    );

    // A copy of the library can be named instead of the app's own file.
    let named = sandbox
        .command("rss-feed.json")
        .args(["shows", "--library"])
        .arg(&library)
        .output()
        .unwrap();
    assert_exit(&named, 0);
    assert_eq!(text(&named.stdout), stdout);

    let output = run(&["shows", "--all"]);
    assert_exit(&output, 0);
    let stdout = text(&output.stdout);
    assert!(
        stdout.contains("Shows in the Apple Podcasts library (4):"),
        "{stdout}"
    );
    assert!(
        stdout.contains("  Played Once (Somebody) [not followed]\n"),
        "{stdout}"
    );

    // The list as a file that --from-file reads.
    let output = run(&["shows", "--links"]);
    assert_exit(&output, 0);
    let links = sandbox.dir.path().join("podcasts.txt");
    std::fs::write(&links, &output.stdout).unwrap();
    let output = sandbox
        .command("rss-feed.json")
        .args(["plan", "--limit", "1", "--from-file"])
        .arg(&links)
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let asked = std::fs::read_to_string(sandbox.log()).unwrap();
    assert!(asked.contains("https://example.org/quiet.xml"), "{asked}");
    assert!(asked.contains("https://example.org/laps.xml"), "{asked}");
    assert!(!asked.contains("once.xml"), "{asked}");
    std::fs::remove_file(sandbox.log()).unwrap();

    // --followed takes the same shows without a file, read once.
    let output = run(&["plan", "--followed", "--limit", "1"]);
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert_eq!(
        stderr
            .matches(
                "2 shows you follow in Apple Podcasts (1 more has no public feed and is left out)."
            )
            .count(),
        1,
        "{stderr}"
    );
    let asked = std::fs::read_to_string(sandbox.log()).unwrap();
    assert!(asked.contains("https://example.org/quiet.xml"), "{asked}");
    assert!(asked.contains("https://example.org/laps.xml"), "{asked}");
    assert!(!asked.contains("once.xml"), "{asked}");

    // The library itself is untouched, and nothing is left next to it.
    let beside: Vec<String> = files_in(sandbox.dir.path())
        .into_iter()
        .filter(|name| name.starts_with("MTLibrary"))
        .collect();
    assert_eq!(beside, ["MTLibrary.sqlite"]);

    // No library: a clear word instead of a guess.
    let output = sandbox
        .command("rss-feed.json")
        .env(
            "FINCAST_APPLE_PODCASTS_LIBRARY",
            sandbox.dir.path().join("missing.sqlite"),
        )
        .args(["convert", "--followed"])
        .output()
        .unwrap();
    assert_exit(&output, 1);
    assert!(text(&output.stderr).contains("is not there"));
}

/// `sync --pick` and `--wipe`: the device holds what was picked, and with
/// `--wipe` nothing else that plays.
#[test]
fn sync_puts_what_is_picked_on_an_emptied_device() {
    let sandbox = Sandbox::new();
    for (name, bytes) in [
        ("01 Talks/001 - One.mp3", "one"),
        ("01 Talks/002 - Two.mp3", "two"),
        ("02 Swim Set/001 - Warm up.mp3", "warm up"),
    ] {
        let path = sandbox.out().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    let device = sandbox.dir.path().join("SWIM PRO");
    std::fs::create_dir_all(device.join("Old Mix")).unwrap();
    std::fs::write(device.join("Old Mix/Song.mp3"), b"old").unwrap();
    std::fs::write(device.join("loose.wav"), b"loose").unwrap();
    std::fs::write(device.join("manual.pdf"), b"manual").unwrap();
    let sync = |choice: Option<&str>, extra: &[&str]| {
        let mut command = sandbox.command("rss-feed.json");
        if let Some(choice) = choice {
            command.env("FINCAST_PICK", choice);
        }
        command
            .args(["sync", "--from"])
            .arg(sandbox.out())
            .arg("--to")
            .arg(&device)
            .args(extra)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    };
    let on_device = || {
        let mut names = Vec::new();
        for folder in ["01 Talks", "02 Swim Set", "Old Mix"] {
            if device.join(folder).is_dir() {
                for file in files_in(&device.join(folder)) {
                    names.push(format!("{folder}/{file}"));
                }
            }
        }
        names
    };

    // No terminal and no picks given: said before anything is touched.
    let output = sync(None, &["--pick"]);
    assert_exit(&output, 1);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("--pick shows its list in a terminal, and this is not one"),
        "{stderr}"
    );

    // Files 1 and 3 down the list; what else is on the device stays.
    let output = sync(Some("1,3"), &["--pick"]);
    assert_exit(&output, 0);
    let stdout = text(&output.stdout);
    assert!(
        stdout.contains("Picked 2 of 3 file(s) for the device."),
        "{stdout}"
    );
    assert!(stdout.contains("Copied 2 file(s)"), "{stdout}");
    assert_eq!(
        on_device(),
        [
            "01 Talks/001 - One.mp3",
            "02 Swim Set/001 - Warm up.mp3",
            "Old Mix/Song.mp3"
        ]
    );

    // Another pick: what is no longer picked leaves the device.
    let output = sync(Some("2"), &["--pick"]);
    assert_exit(&output, 0);
    let stdout = text(&output.stdout);
    assert!(
        stdout.contains("Removed 2 file(s) from the device that are not picked or had to move."),
        "{stdout}"
    );
    assert_eq!(on_device(), ["01 Talks/002 - Two.mp3", "Old Mix/Song.mp3"]);

    // --wipe names what it would delete that fincast did not copy, and
    // without a terminal it wants --yes for that.
    let output = sync(Some("1,2"), &["--pick", "--wipe"]);
    assert_exit(&output, 1);
    let stdout = text(&output.stdout);
    assert!(
        stdout.contains("--wipe deletes 2 files from") && stdout.contains("  Old Mix/Song.mp3"),
        "{stdout}"
    );
    assert!(stdout.contains("  loose.wav"), "{stdout}");
    assert!(text(&output.stderr).contains("pass --yes"));
    assert_eq!(on_device(), ["01 Talks/002 - Two.mp3", "Old Mix/Song.mp3"]);

    // A dry run does not ask and does not touch.
    let output = sync(Some("1,2"), &["--pick", "--wipe", "--dry-run"]);
    assert_exit(&output, 0);
    let stdout = text(&output.stdout);
    assert!(stdout.contains("remove   Old Mix/Song.mp3"), "{stdout}");
    assert!(stdout.contains("Would copy 2 file(s)"), "{stdout}");
    assert!(
        stdout.contains("Would remove 3 file(s) from the device to start from an empty device."),
        "{stdout}"
    );
    assert_eq!(on_device(), ["01 Talks/002 - Two.mp3", "Old Mix/Song.mp3"]);

    let output = sync(Some("1,2"), &["--pick", "--wipe", "--yes"]);
    assert_exit(&output, 0);
    assert_eq!(
        on_device(),
        ["01 Talks/001 - One.mp3", "01 Talks/002 - Two.mp3"]
    );
    assert!(!device.join("Old Mix").exists());
    assert!(!device.join("loose.wav").exists());
    assert!(device.join("manual.pdf").exists(), "not audio: it stays");

    // `wipe = true` in the config file does the same for every sync;
    // nothing foreign is left, so nothing is asked.
    let config = sandbox.dir.path().join("config.toml");
    std::fs::write(&config, "wipe = true\n").unwrap();
    let output = sandbox
        .command("rss-feed.json")
        .env("FINCAST_CONFIG", &config)
        .args(["sync", "--from"])
        .arg(sandbox.out())
        .arg("--to")
        .arg(&device)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let stdout = text(&output.stdout);
    assert!(stdout.contains("Copied 3 file(s)"), "{stdout}");
    assert!(stdout.contains("Removed 2 file(s) from the device to start from an empty device."));
}

/// `sync --eject` with a stand-in for the system's eject program.
#[test]
fn only_the_picked_episodes_are_downloaded() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new();
    let pick = |choice: Option<&str>, extra: &[&str]| {
        let mut command = sandbox.command("rss-feed.json");
        if let Some(choice) = choice {
            command.env("FINCAST_PICK", choice);
        }
        command
            .args(["convert", "--pick", FEED_URL, "-o"])
            .arg(sandbox.out())
            .args(extra)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    };

    // No terminal and no picks given: said at once, before anything is looked up.
    let output = pick(None, &[]);
    assert_exit(&output, 1);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("--pick shows its list in a terminal, and this is not one"),
        "{stderr}"
    );
    assert!(stderr.contains("FINCAST_PICK"), "{stderr}");
    assert!(!sandbox.log().exists(), "nothing was asked of yt-dlp");

    // The list has the latest episode on top: number 2 is episode 2.
    let output = pick(Some("2"), &[]);
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(stderr.contains("Picked 1 of the 3 listed."), "{stderr}");
    let folder = sandbox.out().join("01 Fincast Fixture Show");
    assert_eq!(
        files_in(&folder),
        [".fincast.json", "001 - Episode 2 Already small.mp3"]
    );
    assert_eq!(sandbox.downloads(), 1, "only the picked episode is fetched");

    // What is in the folder is not offered again.
    let output = pick(Some("all"), &[]);
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("1 episode is in the output folder already and is not listed."),
        "{stderr}"
    );
    assert!(stderr.contains("Picked 2 of the 2 listed."), "{stderr}");
    assert_eq!(files_in(&folder).len(), 4);
    assert_eq!(sandbox.downloads(), 3);

    let output = pick(Some("all"), &[]);
    assert_exit(&output, 0);
    assert!(
        text(&output.stderr).contains("There is nothing new to pick from."),
        "{}",
        text(&output.stderr)
    );

    // Leaving without a pick downloads nothing.
    let output = pick(Some("none"), &["--force"]);
    assert_exit(&output, 0);
    assert!(
        text(&output.stdout).contains("Nothing picked, nothing downloaded."),
        "{}",
        text(&output.stdout)
    );
    assert_eq!(sandbox.downloads(), 3);

    // A number the list does not have is an error, not a guess.
    let output = pick(Some("7"), &["--force"]);
    assert_exit(&output, 1);
    assert!(
        text(&output.stderr).contains("`7` is not a number from 1 to 3"),
        "{}",
        text(&output.stderr)
    );

    // Songs of a recording are not known before they play.
    let output = pick(Some("all"), &["--tracks"]);
    assert_exit(&output, 2);
}

#[test]
fn a_podcast_lists_its_ten_latest_episodes_unless_told_otherwise() {
    let sandbox = Sandbox::new();
    // The fixture feed, grown to twelve episodes.
    let mut feed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(fixture("ytdlp/rss-feed.json")).unwrap())
            .unwrap();
    let first = feed["entries"][0].clone();
    let entries: Vec<serde_json::Value> = (1..=12)
        .rev()
        .map(|number| {
            let mut entry = first.clone();
            let url = entry["url"].as_str().unwrap();
            entry["url"] = url
                .replace("fixture-ep-3", &format!("grown-ep-{number}"))
                .into();
            entry["title"] = format!("Grown episode {number}").into();
            entry["timestamp"] = (1_704_000_000 + number * 86_400).into();
            entry
        })
        .collect();
    feed["entries"] = entries.into();
    let grown = sandbox.dir.path().join("grown-feed.json");
    std::fs::write(&grown, serde_json::to_string(&feed).unwrap()).unwrap();
    // A number the list does not have tells how long the list is.
    let pick = |choice: &str, extra: &[&str]| {
        let output = sandbox
            .command(grown.to_str().unwrap())
            .env("FINCAST_PICK", choice)
            .args(["convert", "--pick", FEED_URL, "-o"])
            .arg(sandbox.out())
            .args(extra)
            .output()
            .unwrap();
        text(&output.stderr)
    };

    let stderr = pick("99", &[]);
    assert!(
        stderr.contains("Listing the 10 latest episodes of each podcast"),
        "{stderr}"
    );
    assert!(stderr.contains("not a number from 1 to 10"), "{stderr}");

    let stderr = pick("99", &["--limit", "12"]);
    assert!(!stderr.contains("Listing the 10 latest"), "{stderr}");
    assert!(stderr.contains("not a number from 1 to 12"), "{stderr}");

    let stderr = pick("99", &["--since", "2024-01-08"]);
    assert!(!stderr.contains("Listing the 10 latest"), "{stderr}");
    assert!(stderr.contains("not a number from 1 to 5"), "{stderr}");
}

#[test]
fn a_playlist_is_picked_from_in_its_own_order() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new();
    let output = sandbox
        .command("youtube-playlist.json")
        .env("FINCAST_PICK", "1,3")
        .args(["convert", "--pick", PLAYLIST_URL, "-o"])
        .arg(sandbox.out())
        .output()
        .unwrap();
    assert_exit(&output, 0);
    assert_eq!(
        files_in(&sandbox.out().join("01 Swim Set Long & Steady")),
        [
            ".fincast.json",
            "001 - Opening Theme (Live).mp3",
            "002 - Closing Track.mp3",
        ]
    );
}

#[test]
fn episodes_carry_their_description_as_plain_text() {
    let sandbox = Sandbox::new();
    let output = sandbox
        .command("rss-feed.json")
        .args(["plan", "--json", FEED_URL])
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let plans: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let items = plans[0]["items"].as_array().unwrap();
    // Oldest first: the first episode has no description in the feed.
    assert!(items[0].get("description").is_none(), "{}", items[0]);
    assert_eq!(items[1]["description"], "A short one about small files.");
    assert_eq!(
        items[2]["description"],
        "The last lap: what the water taught us & what comes next.\n\nWith two guests.\n\nBreathing\nTurns"
    );
}

#[test]
fn sync_ejects_the_device_when_asked() {
    let sandbox = Sandbox::new();
    let folder = sandbox.out().join("01 Talks");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("001 - One.mp3"), b"not really audio").unwrap();
    let device = sandbox.dir.path().join("SWIM PRO");
    std::fs::create_dir(&device).unwrap();
    let log = sandbox.dir.path().join("eject.log");
    let eject = sandbox.dir.path().join("eject.sh");
    std::fs::write(
        &eject,
        format!("#!/bin/sh\nprintf '%s\\n' \"$1\" >> '{}'\n", log.display()),
    )
    .unwrap();
    std::fs::set_permissions(&eject, std::fs::Permissions::from_mode(0o755)).unwrap();
    let ejected = || std::fs::read_to_string(&log).unwrap_or_default();
    let sync = |config: &str, program: &Path, extra: &[&str]| {
        let file = sandbox.dir.path().join("config.toml");
        std::fs::write(&file, config).unwrap();
        sandbox
            .command("rss-feed.json")
            .env("FINCAST_CONFIG", &file)
            .env("FINCAST_EJECT", program)
            .env("FINCAST_EJECT_PAUSE_MS", "20")
            .args(["sync", "--from"])
            .arg(sandbox.out())
            .arg("--to")
            .arg(&device)
            .args(extra)
            .output()
            .unwrap()
    };

    // Not asked for: the reminder, and how to have it done.
    let output = sync("", &eject, &[]);
    assert_exit(&output, 0);
    let stdout = text(&output.stdout);
    assert!(stdout.contains("Copied 1 file(s)"), "{stdout}");
    assert!(stdout.contains("fincast sync --eject"), "{stdout}");
    assert_eq!(ejected(), "");

    // A dry run only says so.
    let output = sync("", &eject, &["--eject", "--dry-run"]);
    assert_exit(&output, 0);
    assert!(text(&output.stdout).contains("Would eject"));
    assert_eq!(ejected(), "");

    // Asked for: after the copying, with the mount point, also when there
    // was nothing left to copy.
    let output = sync("", &eject, &["--eject"]);
    assert_exit(&output, 0);
    let stdout = text(&output.stdout);
    assert!(stdout.contains("it can be unplugged now"), "{stdout}");
    assert!(!stdout.contains("Eject the device before"), "{stdout}");
    assert_eq!(ejected(), format!("{}\n", device.display()));

    // From the config file, and switched off for one run.
    assert_exit(&sync("eject = true\n", &eject, &[]), 0);
    assert_eq!(ejected().lines().count(), 2);
    let output = sync("eject = true\n", &eject, &["--no-eject"]);
    assert_exit(&output, 0);
    assert_eq!(ejected().lines().count(), 2);

    // A drive that is busy at first (right after copying it often is) is
    // tried again until it lets go.
    let busy = sandbox.dir.path().join("busy.sh");
    let tries = sandbox.dir.path().join("tries.log");
    std::fs::write(
        &busy,
        format!(
            "#!/bin/sh\nprintf 'x\\n' >> '{tries}'\n\
             if [ \"$(wc -l < '{tries}')\" -lt 3 ]; then\n\
             echo 'Volume failed to unmount: in use'\nexit 1\nfi\n",
            tries = tries.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&busy, std::fs::Permissions::from_mode(0o755)).unwrap();
    let output = sync("", &busy, &["--eject"]);
    assert_exit(&output, 0);
    let stdout = text(&output.stdout);
    assert!(
        stdout.contains("The drive is still busy (Volume failed to unmount: in use)"),
        "{stdout}"
    );
    assert!(stdout.contains("it can be unplugged now"), "{stdout}");
    assert_eq!(std::fs::read_to_string(&tries).unwrap().lines().count(), 3);

    // An eject that keeps failing does not undo the sync, but it is not a
    // success.
    let output = sync("", Path::new("false"), &["--eject"]);
    assert_exit(&output, 2);
    assert_eq!(text(&output.stdout).matches("still busy").count(), 1);
    let stderr = text(&output.stderr);
    assert!(stderr.contains("could not eject"), "{stderr}");
    assert!(stderr.contains("Eject the drive yourself"), "{stderr}");
    assert!(device.join("01 Talks/001 - One.mp3").is_file());
}

#[test]
fn sync_without_a_device_fails_clearly() {
    let sandbox = Sandbox::new();
    std::fs::create_dir(sandbox.out()).unwrap();
    let output = sandbox
        .command("rss-feed.json")
        .args(["sync", "--from"])
        .arg(sandbox.out())
        .args(["--to", "/definitely/not/mounted"])
        .output()
        .unwrap();
    assert_exit(&output, 1);
    assert!(
        text(&output.stderr).contains("Is the device connected"),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn the_output_folder_can_be_arranged_and_the_device_follows() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new();
    assert_exit(&sandbox.convert("rss-feed.json", FEED_URL, &[]), 0);
    assert_exit(
        &sandbox.convert("youtube-playlist.json", PLAYLIST_URL, &[]),
        0,
    );
    let device = sandbox.dir.path().join("SWIM PRO");
    std::fs::create_dir(&device).unwrap();
    let run = |args: &[&str]| {
        sandbox
            .command("rss-feed.json")
            .args(args)
            .arg("-o")
            .arg(sandbox.out())
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap()
    };
    let sync = || {
        let output = sandbox
            .command("rss-feed.json")
            .args(["sync", "--from"])
            .arg(sandbox.out())
            .arg("--to")
            .arg(&device)
            .output()
            .unwrap();
        assert_exit(&output, 0);
        text(&output.stdout)
    };
    let list = || {
        let output = sandbox
            .command("rss-feed.json")
            .args(["list", "-o"])
            .arg(sandbox.out())
            .arg("--to")
            .arg(&device)
            .output()
            .unwrap();
        assert_exit(&output, 0);
        text(&output.stdout)
    };

    // Before the first sync everything is still to come.
    let listing = list();
    assert!(
        listing.contains("  1  01 Fincast Fixture Show") && listing.contains("3 files"),
        "{listing}"
    );
    assert_eq!(listing.matches("3 files to copy").count(), 2, "{listing}");
    assert!(
        listing.contains("copies 6 files to") && listing.contains("takes 0 files off it"),
        "{listing}"
    );
    sync();
    let listing = list();
    assert_eq!(listing.matches("on the device").count(), 2, "{listing}");
    assert!(listing.contains("is up to date"), "{listing}");

    // The playlist should play first.
    let output = run(&["move", "swim", "1"]);
    assert_exit(&output, 0);
    assert_eq!(
        files_in(&sandbox.out()),
        ["01 Swim Set Long & Steady", "02 Fincast Fixture Show"]
    );
    // Its last track should open it.
    assert_exit(&run(&["move", "1/3", "1"]), 0);
    assert_eq!(
        files_in(&sandbox.out().join("01 Swim Set Long & Steady"))[1..],
        [
            "001 - Closing Track.mp3",
            "002 - Opening Theme (Live).mp3",
            "003 - Zweites Stuck Wellen.mp3"
        ]
    );
    // One episode has been listened to. Nobody is there to ask, so --yes.
    let output = run(&["remove", "fixture/1"]);
    assert_exit(&output, 1);
    assert!(text(&output.stderr).contains("--yes"));
    assert_eq!(
        files_in(&sandbox.out().join("02 Fincast Fixture Show")).len(),
        4
    );
    assert_exit(&run(&["remove", "fixture/1", "--yes"]), 0);
    assert_exit(&run(&["rename", "fixture", "Morning: Show?"]), 0);
    assert_eq!(
        files_in(&sandbox.out()),
        ["01 Swim Set Long & Steady", "02 Morning Show"]
    );

    let listing = list();
    assert!(
        listing.contains("copies 5 files to") && listing.contains("takes 6 files off it"),
        "{listing}"
    );
    let output = run(&["list", "2"]);
    assert_exit(&output, 0);
    let listing = text(&output.stdout);
    assert!(
        listing.starts_with("02 Morning Show\n")
            && listing.contains("   1 ")
            && listing.contains("002 - Episode 2 Already small.mp3"),
        "{listing}"
    );

    // The device ends up exactly like the folder, written in play order.
    let stdout = sync();
    let copies: Vec<&str> = stdout
        .lines()
        .filter_map(|line| line.strip_prefix("copy     "))
        .collect();
    assert_eq!(
        copies,
        [
            "01 Swim Set Long & Steady/001 - Closing Track.mp3",
            "01 Swim Set Long & Steady/002 - Opening Theme (Live).mp3",
            "01 Swim Set Long & Steady/003 - Zweites Stuck Wellen.mp3",
            "02 Morning Show/002 - Episode 2 Already small.mp3",
            "02 Morning Show/003 - Episode 3 Uber Wasser - Finale.mp3",
        ]
    );
    assert_eq!(
        files_in(&device),
        [
            ".fincast-sync.json",
            "01 Swim Set Long & Steady",
            "02 Morning Show"
        ]
    );
    assert_eq!(files_in(&device.join("02 Morning Show")).len(), 2);

    // The removed episode is remembered: converting the feed again leaves it out.
    let before = sandbox.downloads();
    let output = sandbox.convert("rss-feed.json", FEED_URL, &[]);
    assert_exit(&output, 0);
    assert!(
        text(&output.stdout).contains("Converted 0, already there 3"),
        "{}",
        text(&output.stdout)
    );
    assert_eq!(sandbox.downloads(), before);
    assert_eq!(files_in(&sandbox.out()).len(), 2, "no third folder appears");
}

#[test]
fn doctor_reports_tools() {
    let sandbox = Sandbox::new();
    let output = sandbox
        .command("rss-feed.json")
        .arg("doctor")
        .output()
        .unwrap();
    let stdout = text(&output.stdout);
    assert!(stdout.contains("yt-dlp 2099.01.01"), "{stdout}");
    assert!(stdout.contains("cookies: not set"), "{stdout}");
    if ffmpeg_ready() {
        assert_exit(&output, 0);
        assert!(stdout.contains("ffmpeg can encode MP3"), "{stdout}");
    }

    // A Deno on PATH is reported; FINCAST_OUTPUT sets the default output directory.
    let bin = sandbox.dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let deno = bin.join("deno");
    std::fs::write(
        &deno,
        "#!/bin/sh\necho 'deno 9.8.7 (stable, release, test)'\n",
    )
    .unwrap();
    std::fs::set_permissions(&deno, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut path = bin.into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let output = sandbox
        .command("rss-feed.json")
        .env("PATH", path)
        .env("FINCAST_OUTPUT", "/somewhere/else")
        .arg("doctor")
        .output()
        .unwrap();
    let stdout = text(&output.stdout);
    assert!(
        stdout.contains("[ok]    JavaScript runtime for YouTube: deno 9.8.7"),
        "{stdout}"
    );
    assert!(
        stdout.contains("output directory: /somewhere/else"),
        "{stdout}"
    );

    let output = sandbox
        .command("rss-feed.json")
        .env("FINCAST_YTDLP", "fincast-no-such-yt-dlp")
        .env("FINCAST_FFMPEG", "fincast-no-such-ffmpeg")
        .arg("doctor")
        .output()
        .unwrap();
    assert!(
        matches!(output.status.code(), Some(1 | 2)),
        "{:?}",
        output.status
    );
    let stdout = text(&output.stdout);
    assert!(stdout.contains("[error] yt-dlp was not found"), "{stdout}");
    assert!(stdout.contains("install ffmpeg"), "{stdout}");
}

// ---- --tools container ------------------------------------------------------

/// Stand-in for Docker. `run` executes the tool on the host instead: the
/// scratch directory is mounted under its own path, so the tools see the same
/// files either way. Every call is logged, one per line.
const FAKE_ENGINE: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$FAKE_ENGINE_LOG"
case "$1" in
  --version) echo "fake engine" ;;
  info) [ -z "${FAKE_ENGINE_DOWN:-}" ] ;;
  image) [ -e "$FAKE_ENGINE_IMAGE" ] ;;
  build) : > "$FAKE_ENGINE_IMAGE" ;;
  run)
    while [ $# -gt 0 ] && [ "$1" != "fincast-tools:local" ]; do shift; done
    shift
    tool=$1
    shift
    case "$tool" in
      yt-dlp) exec "$FAKE_ENGINE_YTDLP" "$@" ;;
      deno) echo "deno 9.8.7 (stable, release, test)" ;;
      *) exec "$tool" "$@" ;;
    esac
    ;;
esac
"#;

impl Sandbox {
    /// A command that runs the tools through the stand-in engine. The host's
    /// yt-dlp setting points nowhere, so only the engine can have run it.
    fn container_command(&self, json_fixture: &str) -> Command {
        let engine = self.dir.path().join("engine");
        if !engine.exists() {
            std::fs::write(&engine, FAKE_ENGINE).unwrap();
            std::fs::set_permissions(&engine, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut command = self.command(json_fixture);
        command
            .env("FINCAST_YTDLP", "fincast-no-such-yt-dlp")
            .env("FINCAST_ENGINE", &engine)
            .env("FAKE_ENGINE_YTDLP", self.ytdlp())
            .env("FAKE_ENGINE_LOG", self.dir.path().join("engine.log"))
            .env("FAKE_ENGINE_IMAGE", self.dir.path().join("image-exists"))
            .args(["--tools", "container"]);
        command
    }

    fn engine_calls(&self) -> Vec<String> {
        std::fs::read_to_string(self.dir.path().join("engine.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

#[test]
fn container_mode_runs_every_tool_through_the_engine() {
    if !ffmpeg_ready() {
        return;
    }
    let sandbox = Sandbox::new();
    let output = sandbox
        .container_command("rss-feed.json")
        .args(["convert", FEED_URL, "-o"])
        .arg(sandbox.out())
        .output()
        .unwrap();
    assert_exit(&output, 0);
    assert!(
        text(&output.stderr).contains("Building the fincast-tools:local image"),
        "{}",
        text(&output.stderr)
    );
    assert_eq!(
        files_in(&sandbox.out().join("01 Fincast Fixture Show")),
        [
            ".fincast.json",
            "001 - Episode 1 Hello World.mp3",
            "002 - Episode 2 Already small.mp3",
            "003 - Episode 3 Uber Wasser - Finale.mp3",
        ]
    );

    let calls = sandbox.engine_calls();
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.starts_with("build "))
            .count(),
        1,
        "the image is built once: {calls:#?}"
    );
    let runs: Vec<&String> = calls
        .iter()
        .filter(|call| call.starts_with("run "))
        .collect();
    let of = |tool: &str| -> Vec<&String> {
        let marker = format!(" fincast-tools:local {tool} ");
        runs.iter()
            .copied()
            .filter(|call| call.contains(&marker))
            .collect()
    };
    assert!(
        of("yt-dlp").len() >= 4,
        "one resolve and three downloads: {runs:#?}"
    );
    assert!(
        !of("ffmpeg").is_empty() && !of("ffprobe").is_empty(),
        "{runs:#?}"
    );
    for call in &runs {
        // Only the scratch directory is mounted, under its own path.
        let mount = call.split("--mount ").nth(1).unwrap();
        let mount = mount.split(' ').next().unwrap();
        let source = mount.strip_prefix("type=bind,source=").unwrap();
        let (source, target) = source.split_once(",target=").unwrap();
        assert_eq!(source, target, "{call}");
        assert!(source.contains("fincast-"), "{call}");
        assert_eq!(call.matches("--mount").count(), 1, "{call}");
        assert!(!call.contains(sandbox.out().to_str().unwrap()), "{call}");
    }
    for call in of("ffmpeg").iter().chain(of("ffprobe").iter()) {
        assert!(call.contains("--network none"), "{call}");
    }
    for call in of("yt-dlp") {
        assert!(!call.contains("--network"), "{call}");
    }

    // A second run finds the image and everything already converted.
    let output = sandbox
        .container_command("rss-feed.json")
        .args(["convert", FEED_URL, "-o"])
        .arg(sandbox.out())
        .output()
        .unwrap();
    assert_exit(&output, 0);
    assert!(
        text(&output.stdout).contains("Converted 0, already there 3"),
        "{}",
        text(&output.stdout)
    );
    let builds = sandbox
        .engine_calls()
        .iter()
        .filter(|call| call.starts_with("build "))
        .count();
    assert_eq!(builds, 1);
}

#[test]
fn container_mode_shares_a_private_copy_of_the_cookies() {
    let sandbox = Sandbox::new();
    let cookies = sandbox.dir.path().join("my-cookies.txt");
    let secret = "SECRET-COOKIE-VALUE";
    std::fs::write(&cookies, format!("# Netscape HTTP Cookie File\n{secret}\n")).unwrap();
    let output = sandbox
        .container_command("rss-feed.json")
        .args(["plan", FEED_URL, "--cookies"])
        .arg(&cookies)
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let calls = sandbox.engine_calls();
    let resolve = calls
        .iter()
        .find(|call| call.contains(" yt-dlp ") && call.contains("--cookies "))
        .unwrap_or_else(|| panic!("yt-dlp got cookies: {calls:#?}"));
    let passed = resolve.split("--cookies ").nth(1).unwrap();
    let passed = passed.split(' ').next().unwrap();
    assert!(passed.ends_with("/cookies.txt"), "{passed}");
    assert!(
        passed.contains("fincast-"),
        "the copy is in the scratch directory: {passed}"
    );
    assert!(!resolve.contains("my-cookies.txt"), "{resolve}");
    assert!(!Path::new(passed).exists(), "the copy is removed on exit");
    assert!(calls.iter().all(|call| !call.contains(secret)));
    assert!(!text(&output.stdout).contains(secret));
    assert!(!text(&output.stderr).contains(secret));
}

#[test]
fn doctor_and_update_work_in_container_mode() {
    let sandbox = Sandbox::new();
    // The config file selects the container; no flag needed.
    let config = sandbox.dir.path().join("config.toml");
    std::fs::write(&config, "tools = \"container\"\n").unwrap();
    let mut command = sandbox.container_command("rss-feed.json");
    let output = command
        .env("FINCAST_CONFIG", &config)
        .arg("doctor")
        .output()
        .unwrap();
    let stdout = text(&output.stdout);
    assert!(
        stdout.contains(
            "[ok]    yt-dlp, ffmpeg and Deno run in the container image fincast-tools:local"
        ),
        "{stdout}"
    );
    assert!(
        stdout.contains("[ok]    yt-dlp 2099.01.01 (in fincast-tools:local)"),
        "{stdout}"
    );
    assert!(
        stdout.contains("JavaScript runtime for YouTube: deno 9.8.7"),
        "{stdout}"
    );
    if ffmpeg_ready() {
        assert_exit(&output, 0);
    }

    let output = sandbox
        .container_command("rss-feed.json")
        .arg("update-ytdlp")
        .output()
        .unwrap();
    assert_exit(&output, 0);
    assert!(
        text(&output.stdout).contains("yt-dlp in the fincast-tools:local image is now 2099.01.01"),
        "{}",
        text(&output.stdout)
    );
    let calls = sandbox.engine_calls();
    let rebuild = calls
        .iter()
        .rfind(|call| call.starts_with("build "))
        .unwrap();
    assert!(
        rebuild.contains("--pull --build-arg YTDLP_REFRESH="),
        "{rebuild}"
    );

    // An engine that is not running is explained, not a stack of tool errors.
    let output = sandbox
        .container_command("rss-feed.json")
        .env("FAKE_ENGINE_DOWN", "1")
        .arg("doctor")
        .output()
        .unwrap();
    assert!(matches!(output.status.code(), Some(1 | 2)));
    assert!(
        text(&output.stdout).contains("is installed but not running"),
        "{}",
        text(&output.stdout)
    );
    let output = sandbox
        .container_command("rss-feed.json")
        .env("FINCAST_ENGINE", "/nonexistent/docker")
        .args(["plan", FEED_URL])
        .output()
        .unwrap();
    assert_exit(&output, 1);
    assert!(
        text(&output.stderr).contains("Install Docker Desktop"),
        "{}",
        text(&output.stderr)
    );
}

// ---- fincast login ----------------------------------------------------------

/// Stand-in for Firefox: "logs in" by putting a prepared cookie database into
/// the profile it was started on, then runs until it is asked to quit.
const FAKE_FIREFOX: &str = r#"#!/bin/sh
profile=""
page=""
while [ $# -gt 0 ]; do
  case "$1" in
    --profile) shift; profile=$1 ;;
    -*) ;;
    *) page=$1 ;;
  esac
  shift
done
[ -f "$profile/user.js" ] || exit 9
printf '%s\n' "$profile" > "$FAKE_FIREFOX_PROFILE_LOG"
printf '%s\n' "$page" > "$FAKE_FIREFOX_PROFILE_LOG.page"
cp "$FAKE_FIREFOX_DB" "$profile/cookies.sqlite"
trap 'exit 0' TERM
while :; do sleep 1; done
"#;

/// A Firefox cookie database with the given (host, name, value) rows.
fn firefox_database(path: &Path, rows: &[(&str, &str, &str)]) {
    let connection = rusqlite::Connection::open(path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE moz_cookies (id INTEGER PRIMARY KEY, originAttributes TEXT NOT NULL \
             DEFAULT '', name TEXT, value TEXT, host TEXT, path TEXT, expiry INTEGER, \
             isSecure INTEGER, isHttpOnly INTEGER);",
        )
        .unwrap();
    for (host, name, value) in rows {
        connection
            .execute(
                "INSERT INTO moz_cookies (name, value, host, path, expiry, isSecure, isHttpOnly) \
                 VALUES (?1, ?2, ?3, '/', 1900000000, 1, 0)",
                rusqlite::params![name, value, host],
            )
            .unwrap();
    }
}

impl Sandbox {
    /// `fincast login youtube` with the stand-in Firefox and `answer` typed on the terminal.
    fn login(&self, rows: &[(&str, &str, &str)], answer: &str) -> Output {
        self.login_with(rows, answer, &[])
    }

    /// The page the stand-in browser was asked to open.
    fn opened_page(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("profile.log.page"))
            .unwrap()
            .trim()
            .to_owned()
    }

    fn login_with(&self, rows: &[(&str, &str, &str)], answer: &str, extra: &[&str]) -> Output {
        use std::io::Write;
        let firefox = self.dir.path().join("firefox");
        std::fs::write(&firefox, FAKE_FIREFOX).unwrap();
        std::fs::set_permissions(&firefox, std::fs::Permissions::from_mode(0o755)).unwrap();
        let database = self.dir.path().join("prepared-cookies.sqlite");
        let _ = std::fs::remove_file(&database);
        firefox_database(&database, rows);
        let mut child = self
            .command("youtube-playlist.json")
            .args(["login", "youtube", "--browser"])
            .arg(&firefox)
            .args(extra)
            .env("FAKE_FIREFOX_DB", &database)
            .env(
                "FAKE_FIREFOX_PROFILE_LOG",
                self.dir.path().join("profile.log"),
            )
            .env("FINCAST_LOGIN_SETTLE_SECS", "2")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        // Give the "browser" a moment to start before "pressing Enter".
        std::thread::sleep(std::time::Duration::from_millis(700));
        child
            .stdin
            .take()
            .unwrap()
            .write_all(answer.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    }

    fn login_file(&self) -> PathBuf {
        self.dir.path().join("logins/youtube.cookies.txt")
    }

    /// The temporary browser profile the last login used.
    fn login_profile(&self) -> PathBuf {
        PathBuf::from(
            std::fs::read_to_string(self.dir.path().join("profile.log"))
                .unwrap()
                .trim(),
        )
    }

    fn ytdlp_log(&self) -> String {
        std::fs::read_to_string(self.log()).unwrap_or_default()
    }
}

#[test]
fn login_keeps_only_the_new_sessions_site_cookies_and_uses_them_per_site() {
    let sandbox = Sandbox::new();
    let output = sandbox.login(
        &[
            (".youtube.com", "SAPISID", "YT-SECRET-1"),
            (".youtube.com", "LOGIN_INFO", "YT-SECRET-2"),
            (".google.com", "SID", "GOOGLE-ACCOUNT-SECRET"),
            ("accounts.google.com", "LSID", "GOOGLE-ACCOUNT-SECRET"),
        ],
        "\n",
    );
    assert_exit(&output, 0);
    let stdout = text(&output.stdout);
    assert!(stdout.contains("with a new, empty profile"), "{stdout}");
    assert!(
        stdout.contains("Saved a YouTube login for fincast: 2 cookies"),
        "{stdout}"
    );
    assert!(
        !stdout.contains("SECRET"),
        "cookie values are never printed: {stdout}"
    );
    assert!(!text(&output.stderr).contains("SECRET"));

    let saved = std::fs::read_to_string(sandbox.login_file()).unwrap();
    assert!(saved.starts_with("# Netscape HTTP Cookie File"), "{saved}");
    assert!(saved.contains("\tSAPISID\tYT-SECRET-1"), "{saved}");
    assert!(saved.contains("\tLOGIN_INFO\tYT-SECRET-2"), "{saved}");
    assert!(
        !saved.contains("google.com") && !saved.contains("GOOGLE-ACCOUNT-SECRET"),
        "the Google account's own cookies are not kept: {saved}"
    );
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&sandbox.login_file()), 0o600);
    assert_eq!(mode(sandbox.login_file().parent().unwrap()), 0o700);

    // The temporary profile lived in fincast's own folder and is gone.
    let profile = sandbox.login_profile();
    assert!(
        profile.starts_with(sandbox.dir.path().join("logins")),
        "{profile:?}"
    );
    assert!(!profile.exists(), "the temporary profile is deleted");

    // YouTube links get the login; other links do not; --no-login skips it.
    let login_arg = format!("--cookies {}", sandbox.login_file().display());
    let plan = |arguments: &[&str]| {
        let _ = std::fs::remove_file(sandbox.log());
        let output = sandbox
            .command(if arguments.contains(&FEED_URL) {
                "rss-feed.json"
            } else {
                "youtube-playlist.json"
            })
            .arg("plan")
            .args(arguments)
            .output()
            .unwrap();
        assert_exit(&output, 0);
        sandbox.ytdlp_log()
    };
    assert!(plan(&[PLAYLIST_URL]).contains(&login_arg));
    assert!(!plan(&[FEED_URL]).contains("--cookies"));
    assert!(!plan(&[PLAYLIST_URL, "--no-login"]).contains("--cookies"));

    let doctor = sandbox
        .command("rss-feed.json")
        .arg("doctor")
        .output()
        .unwrap();
    assert!(
        text(&doctor.stdout).contains("[info]  logins: YouTube"),
        "{}",
        text(&doctor.stdout)
    );

    // In container mode the tool gets a private copy, not the saved file.
    let output = sandbox
        .container_command("youtube-playlist.json")
        .args(["plan", PLAYLIST_URL])
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let calls = sandbox.engine_calls().join("\n");
    assert!(calls.contains("/cookies-login-0.txt"), "{calls}");
    assert!(!calls.contains("youtube.cookies.txt"), "{calls}");

    let output = sandbox
        .command("rss-feed.json")
        .args(["logout", "youtube"])
        .output()
        .unwrap();
    assert_exit(&output, 0);
    assert!(!sandbox.login_file().exists());
    assert!(!plan(&[PLAYLIST_URL]).contains("--cookies"));
    let doctor = sandbox
        .command("rss-feed.json")
        .arg("doctor")
        .output()
        .unwrap();
    assert!(text(&doctor.stdout).contains("[info]  logins: none"));
}

#[test]
fn login_saves_nothing_when_the_window_is_not_logged_in() {
    let sandbox = Sandbox::new();
    // Cookies of a visitor, not of a signed-in account; then the terminal closes.
    let output = sandbox.login(&[(".youtube.com", "VISITOR_INFO1_LIVE", "anonymous")], "\n");
    assert_exit(&output, 1);
    let stdout = text(&output.stdout);
    assert!(stdout.contains("not logged in to YouTube yet"), "{stdout}");
    assert!(
        text(&output.stderr).contains("nothing was saved"),
        "{}",
        text(&output.stderr)
    );
    assert!(!sandbox.login_file().exists());
    assert!(
        !sandbox.login_profile().exists(),
        "the temporary profile is deleted"
    );

    // YouTube's home page is opened; its own "Sign in" button does the rest.
    assert_eq!(sandbox.opened_page(), "https://www.youtube.com/");

    // Cancelling works the same way, and another start page can be chosen.
    let output = sandbox.login_with(
        &[(".youtube.com", "SAPISID", "x")],
        "q\n",
        &["--start-url", "https://www.youtube.com/account"],
    );
    assert_exit(&output, 1);
    assert!(!sandbox.login_file().exists());
    assert_eq!(sandbox.opened_page(), "https://www.youtube.com/account");
}

#[test]
fn an_interrupted_login_leaves_no_signed_in_profile_behind() {
    let sandbox = Sandbox::new();
    let logins = sandbox.dir.path().join("logins");
    let stale = logins.join("browser-profile-stale");
    let leave_one_behind = || {
        std::fs::create_dir_all(&stale).unwrap();
        std::fs::write(stale.join("cookies.sqlite"), "a signed-in session").unwrap();
    };

    // The next login deletes what an interrupted one could not.
    leave_one_behind();
    let output = sandbox.login(&[(".youtube.com", "SAPISID", "x")], "\n");
    assert_exit(&output, 0);
    assert!(!stale.exists(), "the next login deletes the leftover");
    assert!(
        text(&output.stdout).contains("an interrupted login left behind"),
        "{}",
        text(&output.stdout)
    );

    // So does logging out, also of one site only.
    leave_one_behind();
    let output = sandbox
        .command("rss-feed.json")
        .args(["logout", "linkedin"])
        .output()
        .unwrap();
    assert_exit(&output, 0);
    assert!(!stale.exists(), "logout deletes the leftover");
    assert!(
        sandbox.login_file().exists(),
        "the other site's login stays"
    );
    assert_eq!(files_in(&logins), ["youtube.cookies.txt"]);
}

#[test]
fn the_login_page_has_to_be_an_address() {
    let sandbox = Sandbox::new();
    let firefox = sandbox.dir.path().join("firefox");
    std::fs::write(&firefox, FAKE_FIREFOX).unwrap();
    std::fs::set_permissions(&firefox, std::fs::Permissions::from_mode(0o755)).unwrap();
    let output = sandbox
        .command("youtube-playlist.json")
        .args(["login", "youtube", "--browser"])
        .arg(&firefox)
        .arg("--start-url=--remote-debugging-port=9222")
        .env(
            "FAKE_FIREFOX_PROFILE_LOG",
            sandbox.dir.path().join("profile.log"),
        )
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    assert_exit(&output, 1);
    assert!(
        text(&output.stderr).contains("--start-url expects an http or https address"),
        "{}",
        text(&output.stderr)
    );
    assert!(!sandbox.login_file().exists());
    assert!(
        !sandbox.dir.path().join("profile.log").exists(),
        "no browser was started"
    );
}

#[test]
fn a_run_only_gets_the_logins_its_links_are_for() {
    let sandbox = Sandbox::new();
    let logins = sandbox.dir.path().join("logins");
    std::fs::create_dir_all(&logins).unwrap();
    for site in ["youtube", "linkedin"] {
        std::fs::write(
            logins.join(format!("{site}.cookies.txt")),
            "# Netscape HTTP Cookie File\n",
        )
        .unwrap();
    }
    // In container mode a login is copied into the folder the tools can see:
    // a YouTube run must not bring the LinkedIn login along.
    let output = sandbox
        .container_command("youtube-playlist.json")
        .args(["-v", "plan", PLAYLIST_URL])
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("fincast login for YouTube links"),
        "{stderr}"
    );
    assert!(!stderr.contains("LinkedIn"), "{stderr}");
    let calls = sandbox.engine_calls().join("\n");
    assert!(calls.contains("/cookies-login-0.txt"), "{calls}");
    assert!(!calls.contains("/cookies-login-1.txt"), "{calls}");

    // A podcast run gets none of them.
    let output = sandbox
        .command("rss-feed.json")
        .args(["-v", "plan", FEED_URL])
        .output()
        .unwrap();
    assert_exit(&output, 0);
    assert!(
        !text(&output.stderr).contains("fincast login for"),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn the_cookie_secret_is_not_handed_on_to_the_tools() {
    let sandbox = Sandbox::new();
    // A stand-in yt-dlp that would give the secret away if it could see it.
    let tool = sandbox.dir.path().join("yt-dlp-env");
    std::fs::write(
        &tool,
        format!(
            "#!/bin/sh\nprintf 'FINCAST_COOKIES=[%s]\\n' \"${{FINCAST_COOKIES:-}}\" >> \"{}\"\nexec \"{}\" \"$@\"\n",
            sandbox.dir.path().join("env.log").display(),
            sandbox.ytdlp().display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let output = sandbox
        .command("rss-feed.json")
        .env("FINCAST_YTDLP", &tool)
        .env(
            "FINCAST_COOKIES",
            "# Netscape HTTP Cookie File\nSECRET-COOKIE-VALUE\n",
        )
        .args(["plan", FEED_URL])
        .output()
        .unwrap();
    assert_exit(&output, 0);
    let seen = std::fs::read_to_string(sandbox.dir.path().join("env.log")).unwrap();
    assert!(seen.contains("FINCAST_COOKIES=[]"), "{seen}");
    assert!(!seen.contains("SECRET"), "{seen}");
    // It still reaches yt-dlp the intended way, as a private file.
    assert!(sandbox.ytdlp_log().contains("--cookies "));
}

/// The Chromium route against a real browser: `cargo test -- --ignored real_chrome`.
/// A local page plays the site and sets the cookies a login would.
#[test]
#[ignore = "needs Google Chrome on this machine"]
fn login_with_a_real_chrome_reads_the_cookies_over_the_pipe() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 10\r\n\
                  Set-Cookie: session=FRESH-SESSION; Max-Age=86400; Path=/; HttpOnly\r\n\
                  Set-Cookie: prefs=dark; Path=/\r\nConnection: close\r\n\r\nlogged in\n",
            );
        }
    });

    let sandbox = Sandbox::new();
    let mut child = sandbox
        .command("rss-feed.json")
        .args(["login", "youtube", "--browser", "chrome"])
        .env(
            "FINCAST_LOGIN_TEST_URL",
            format!("http://127.0.0.1:{port}/login"),
        )
        .env("FINCAST_LOGIN_BROWSER_ARGS", "--headless=new --no-sandbox")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // Time for the browser to start and load the page before "pressing Enter".
    std::thread::sleep(std::time::Duration::from_secs(8));
    child.stdin.take().unwrap().write_all(b"\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert_exit(&output, 0);
    assert!(!text(&output.stdout).contains("FRESH-SESSION"));

    let saved = std::fs::read_to_string(sandbox.login_file()).unwrap();
    assert!(
        saved.contains("#HttpOnly_127.0.0.1\tFALSE\t/\tFALSE\t"),
        "{saved}"
    );
    assert!(saved.contains("\tsession\tFRESH-SESSION"), "{saved}");
    assert!(saved.contains("\tprefs\tdark"), "{saved}");
    let leftovers: Vec<String> = files_in(&sandbox.dir.path().join("logins"))
        .into_iter()
        .filter(|name| name.starts_with("browser-profile-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}
