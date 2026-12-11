//! `scripts/fincast-docker.sh` against a stand-in container engine.
//!
//! The stand-in records every call, so these tests check what the script
//! would ask Docker to do (mounts, rewritten paths, build on first use)
//! without Docker and without the network.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const FAKE_ENGINE: &str = r#"#!/bin/sh
# Logs one line per call, arguments separated by tabs.
{
  printf 'CALL'
  for arg in "$@"; do printf '\t%s' "$arg"; done
  printf '\n'
} >> "$FAKE_ENGINE_LOG"
case "$1" in
  info) [ -z "${FAKE_ENGINE_DOWN:-}" ] ;;
  image) [ -e "$FAKE_ENGINE_IMAGE" ] ;;
  build) : > "$FAKE_ENGINE_IMAGE" ;;
  run) exit "${FAKE_ENGINE_RUN_STATUS:-0}" ;;
esac
"#;

fn script() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scripts/fincast-docker.sh")
        .canonicalize()
        .unwrap()
}

struct Host {
    dir: tempfile::TempDir,
}

impl Host {
    fn new() -> Host {
        let dir = tempfile::tempdir().unwrap();
        let engine = dir.path().join("engine");
        std::fs::write(&engine, FAKE_ENGINE).unwrap();
        std::fs::set_permissions(&engine, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::create_dir(dir.path().join("work")).unwrap();
        Host { dir }
    }

    /// Where the script is run from; canonical, because the script reports `$PWD`.
    fn work(&self) -> PathBuf {
        self.dir.path().join("work").canonicalize().unwrap()
    }

    fn image_marker(&self) -> PathBuf {
        self.dir.path().join("image-exists")
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new("bash");
        command
            .arg(script())
            .args(args)
            .current_dir(self.work())
            .env_remove("FINCAST_OUT")
            .env_remove("FINCAST_IMAGE")
            .env_remove("FINCAST_DOCKER_ARGS")
            .env_remove("FINCAST_BUILD_ARGS")
            .env_remove("FINCAST_COOKIES")
            .env("FINCAST_ENGINE", self.dir.path().join("engine"))
            .env("FAKE_ENGINE_LOG", self.dir.path().join("engine.log"))
            .env("FAKE_ENGINE_IMAGE", self.image_marker());
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// The recorded calls, each as its list of arguments.
    fn calls(&self) -> Vec<Vec<String>> {
        std::fs::read_to_string(self.dir.path().join("engine.log"))
            .unwrap_or_default()
            .lines()
            .map(|line| line.split('\t').skip(1).map(str::to_owned).collect())
            .collect()
    }

    /// The single `run` call the script made.
    fn run_call(&self) -> Vec<String> {
        let mut runs: Vec<_> = self
            .calls()
            .into_iter()
            .filter(|call| call.first().is_some_and(|verb| verb == "run"))
            .collect();
        assert_eq!(runs.len(), 1, "expected one run call: {runs:?}");
        runs.remove(0)
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Position of `needle` as consecutive arguments in `call`.
fn find(call: &[String], needle: &[&str]) -> Option<usize> {
    call.windows(needle.len())
        .position(|window| window.iter().map(String::as_str).eq(needle.iter().copied()))
}

fn has(call: &[String], needle: &[&str]) -> bool {
    find(call, needle).is_some()
}

#[test]
fn first_convert_builds_the_image_and_mounts_the_output_folder() {
    let host = Host::new();
    let output = host
        .command(&["convert", "https://example.org/feed.xml", "--limit", "2"])
        .env("FAKE_ENGINE_RUN_STATUS", "2")
        .output()
        .unwrap();
    // fincast's exit code comes through.
    assert_eq!(output.status.code(), Some(2), "{}", text(&output.stderr));

    let verbs: Vec<String> = host.calls().iter().map(|call| call[0].clone()).collect();
    // The tools image first, then the image that adds fincast to it.
    assert_eq!(verbs, ["info", "image", "build", "build", "run"]);
    let calls = host.calls();
    assert!(has(&calls[2], &["-t", "fincast-tools:local"]), "{calls:?}");
    assert!(
        calls[2]
            .iter()
            .any(|arg| arg.ends_with("crates/fincast-cli/tools.Dockerfile")),
        "{calls:?}"
    );
    assert!(
        has(
            &calls[3],
            &["--build-arg", "TOOLS_IMAGE=fincast-tools:local"]
        ),
        "{calls:?}"
    );
    assert!(has(&calls[3], &["-t", "fincast:local"]), "{calls:?}");

    let out = host.work().join("fincast-out");
    assert!(out.is_dir(), "the output folder is created on the host");
    let run = host.run_call();
    let mount = format!("type=bind,source={},target=/out", out.display());
    assert!(has(&run, &["--mount", &mount]), "{run:?}");
    assert!(has(&run, &["--user"]), "{run:?}");
    assert!(
        has(
            &run,
            &[
                "fincast:local",
                "convert",
                "https://example.org/feed.xml",
                "--limit",
                "2"
            ]
        ),
        "{run:?}"
    );
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains(&format!("MP3s are in {}", out.display())),
        "{stderr}"
    );

    // The second time the image is there, so nothing is built.
    let output = host.run(&["convert", "https://example.org/feed.xml"]);
    assert_eq!(output.status.code(), Some(0));
    let builds = host
        .calls()
        .iter()
        .filter(|call| call[0] == "build")
        .count();
    assert_eq!(builds, 2);
}

#[test]
fn host_paths_become_mounts() {
    let host = Host::new();
    std::fs::write(host.image_marker(), "").unwrap();
    std::fs::write(host.work().join("my feeds.txt"), "https://example.org/a\n").unwrap();
    std::fs::write(host.work().join("cookies.txt"), "# Netscape\n").unwrap();

    let output = host.run(&[
        "-v",
        "convert",
        "--from-file",
        "my feeds.txt",
        "--cookies=cookies.txt",
        "-o",
        "my music",
        "--profile",
        "music",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let run = host.run_call();
    let work = host.work();

    let out = format!(
        "type=bind,source={},target=/out",
        work.join("my music").display()
    );
    assert!(has(&run, &["--mount", &out]), "{run:?}");
    assert!(work.join("my music").is_dir());
    let feeds = format!(
        "type=bind,source={},target=/in/urls.txt,readonly",
        work.join("my feeds.txt").display()
    );
    assert!(has(&run, &["--mount", &feeds]), "{run:?}");
    let cookies = format!(
        "type=bind,source={},target=/in/cookies.txt,readonly",
        work.join("cookies.txt").display()
    );
    assert!(has(&run, &["--mount", &cookies]), "{run:?}");

    // Inside the container fincast sees container paths, and no -o at all.
    let image = find(&run, &["fincast:local"]).unwrap();
    assert_eq!(
        run[image + 1..],
        [
            "-v",
            "convert",
            "--from-file",
            "/in/urls.txt",
            "--cookies",
            "/in/cookies.txt",
            "--profile",
            "music"
        ]
    );
}

#[test]
fn missing_host_files_stop_before_anything_runs() {
    let host = Host::new();
    std::fs::write(host.image_marker(), "").unwrap();
    let output = host.run(&["convert", "--from-file", "nope.txt"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        text(&output.stderr).contains("--from-file: nope.txt is not a file"),
        "{}",
        text(&output.stderr)
    );
    assert!(host.calls().iter().all(|call| call[0] != "run"));
}

#[test]
fn sync_mounts_the_output_folder_and_the_device() {
    let host = Host::new();
    std::fs::write(host.image_marker(), "").unwrap();
    let device = host.work().join("SWIM PRO");
    std::fs::create_dir(&device).unwrap();

    let output = host.run(&["sync", "--from", "library", "--to", "SWIM PRO", "--dry-run"]);
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let run = host.run_call();
    let from = format!(
        "type=bind,source={},target=/out",
        host.work().join("library").display()
    );
    let to = format!("type=bind,source={},target=/device", device.display());
    assert!(has(&run, &["--mount", &from]), "{run:?}");
    assert!(has(&run, &["--mount", &to]), "{run:?}");
    assert!(
        has(
            &run,
            &["fincast:local", "sync", "--dry-run", "--to", "/device"]
        ),
        "{run:?}"
    );

    let output = host.run(&["sync", "--to", "not-there"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(text(&output.stderr).contains("is not a folder"));
}

#[test]
fn plan_and_doctor_touch_nothing_on_the_host() {
    let host = Host::new();
    std::fs::write(host.image_marker(), "").unwrap();
    let output = host.run(&["plan", "https://example.org/feed.xml", "--json"]);
    assert_eq!(output.status.code(), Some(0));
    let run = host.run_call();
    assert!(!has(&run, &["--mount"]), "{run:?}");
    assert!(!host.work().join("fincast-out").exists());
}

#[test]
fn update_rebuilds_with_a_fresh_ytdlp_layer() {
    let host = Host::new();
    std::fs::write(host.image_marker(), "").unwrap();
    let output = host
        .command(&["update"])
        .env("FINCAST_IMAGE", "fincast:test")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", text(&output.stderr));
    let calls = host.calls();
    let build = calls.iter().find(|call| call[0] == "build").unwrap();
    assert!(has(build, &["--pull"]), "{build:?}");
    let refresh = find(build, &["--build-arg"]).unwrap();
    assert!(
        build[refresh + 1].starts_with("YTDLP_REFRESH=20"),
        "{build:?}"
    );
    assert!(has(build, &["-t", "fincast-tools:local"]), "{build:?}");
    let full = calls
        .iter()
        .filter(|call| call[0] == "build")
        .nth(1)
        .unwrap();
    assert!(has(full, &["-t", "fincast:test"]), "{full:?}");
    assert!(
        !has(full, &["--pull"]),
        "a local base image cannot be pulled: {full:?}"
    );
    // Then it reports the yt-dlp version from the new image.
    let version = calls.iter().find(|call| call[0] == "run").unwrap();
    assert!(
        has(
            version,
            &["--entrypoint", "yt-dlp", "fincast:test", "--version"]
        ),
        "{version:?}"
    );
}

#[test]
fn cookies_content_is_passed_by_name_only() {
    let host = Host::new();
    std::fs::write(host.image_marker(), "").unwrap();
    let secret = "SECRET-COOKIE-VALUE";
    let output = host
        .command(&["plan", "https://example.org/feed.xml"])
        .env("FINCAST_COOKIES", secret)
        .env("FINCAST_DOCKER_ARGS", "--network host")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let run = host.run_call();
    assert!(has(&run, &["-e", "FINCAST_COOKIES"]), "{run:?}");
    assert!(has(&run, &["--network", "host"]), "{run:?}");
    assert!(run.iter().all(|arg| !arg.contains(secret)), "{run:?}");
    assert!(!text(&output.stderr).contains(secret));
    assert!(!text(&output.stdout).contains(secret));
}

#[test]
fn explains_when_the_engine_is_not_running() {
    let host = Host::new();
    let output = host
        .command(&["doctor"])
        .env("FAKE_ENGINE_DOWN", "1")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(
        text(&output.stderr).contains("is installed but not running"),
        "{}",
        text(&output.stderr)
    );

    // Help needs no engine at all.
    let output = host
        .command(&["--help"])
        .env("FINCAST_ENGINE", "/nonexistent")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(text(&output.stdout).contains("fincast-docker.sh convert URL"));
}
