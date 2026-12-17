//! What a release needs: every crate ready for crates.io, and
//! `scripts/publish-crates.sh` publishing them in an order that works.
//!
//! The script is run against stand-ins for `cargo` and `curl` that record
//! what they were asked, so nothing here touches the network or crates.io.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The folders in `crates/`.
fn crate_folders() -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = std::fs::read_dir(repo().join("crates"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.join("Cargo.toml").is_file())
        .collect();
    folders.sort();
    folders
}

fn manifest(folder: &Path) -> toml::Table {
    read(&folder.join("Cargo.toml")).parse().unwrap()
}

fn package_name(manifest: &toml::Table) -> String {
    manifest["package"]["name"].as_str().unwrap().to_owned()
}

/// The crates of this workspace that a manifest depends on, whatever the
/// kind of dependency: crates.io wants all of them to be there first.
fn workspace_dependencies(manifest: &toml::Table) -> Vec<String> {
    fn collect(table: &toml::Table, found: &mut Vec<String>) {
        for (key, value) in table {
            let Some(inner) = value.as_table() else {
                continue;
            };
            if key.ends_with("dependencies") {
                found.extend(
                    inner
                        .keys()
                        .filter(|name| name.starts_with("fincast"))
                        .cloned(),
                );
            } else if key == "target" {
                for platform in inner.values().filter_map(toml::Value::as_table) {
                    collect(platform, found);
                }
            }
        }
    }
    let mut found = Vec::new();
    collect(manifest, &mut found);
    found.sort();
    found.dedup();
    found
}

/// The crates `scripts/publish-crates.sh` publishes, in its order.
fn publish_order() -> Vec<String> {
    let script = read(&repo().join("scripts/publish-crates.sh"));
    let list = script
        .split_once("CRATES=(")
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(list, _)| list)
        .expect("CRATES=( … ) in scripts/publish-crates.sh");
    list.split_whitespace().map(str::to_owned).collect()
}

#[test]
fn the_tool_is_installed_under_the_name_fincast() {
    let cli = manifest(&repo().join("crates/fincast-cli"));
    assert_eq!(package_name(&cli), "fincast");
    let bins = cli["bin"].as_array().unwrap();
    assert_eq!(bins.len(), 1);
    assert_eq!(bins[0]["name"].as_str(), Some("fincast"));
}

#[test]
fn every_crate_is_published_after_the_crates_it_depends_on() {
    let order = publish_order();
    let mut names = Vec::new();
    for folder in crate_folders() {
        let manifest = manifest(&folder);
        let name = package_name(&manifest);
        let place = order
            .iter()
            .position(|listed| *listed == name)
            .unwrap_or_else(|| panic!("{name} is not in scripts/publish-crates.sh"));
        for dependency in workspace_dependencies(&manifest) {
            let before = order.iter().position(|listed| *listed == dependency);
            assert!(
                before.is_some_and(|before| before < place),
                "scripts/publish-crates.sh must publish {dependency} before {name}"
            );
        }
        names.push(name);
    }
    let mut listed = order.clone();
    listed.sort();
    names.sort();
    assert_eq!(
        listed, names,
        "scripts/publish-crates.sh and crates/ differ"
    );
    assert_eq!(order.last().map(String::as_str), Some("fincast"));
}

#[test]
fn every_crate_has_what_crates_io_shows() {
    let workspace: toml::Table = read(&repo().join("Cargo.toml")).parse().unwrap();
    let shared = workspace["workspace"]["package"].as_table().unwrap();
    for key in ["license", "repository", "homepage"] {
        assert!(
            shared.contains_key(key),
            "Cargo.toml: workspace.package.{key}"
        );
    }
    for folder in crate_folders() {
        let manifest = manifest(&folder);
        let name = package_name(&manifest);
        let package = manifest["package"].as_table().unwrap();
        assert!(
            package["description"]
                .as_str()
                .is_some_and(|text| !text.is_empty()),
            "{name}: description"
        );
        assert_eq!(
            package["readme"].as_str(),
            Some("README.md"),
            "{name}: readme"
        );
        for key in ["version", "license", "repository", "homepage"] {
            assert_eq!(
                package[key]["workspace"].as_bool(),
                Some(true),
                "{name}: {key}.workspace = true"
            );
        }
        assert!(folder.join("README.md").is_file(), "{name}: README.md");
    }
}

/// A dependency on another crate of the workspace needs a version next to
/// its path, or crates.io refuses the crate; and every crate carries the
/// same version, so that one tag names them all.
#[test]
fn the_crates_depend_on_each_other_by_version() {
    let workspace: toml::Table = read(&repo().join("Cargo.toml")).parse().unwrap();
    let version = workspace["workspace"]["package"]["version"]
        .as_str()
        .unwrap();
    let dependencies = workspace["workspace"]["dependencies"].as_table().unwrap();
    let mut versions = BTreeMap::new();
    for (name, dependency) in dependencies {
        if dependency.get("path").is_some() {
            versions.insert(
                name.clone(),
                dependency.get("version").and_then(|v| v.as_str()),
            );
        }
    }
    assert!(!versions.is_empty());
    for (name, found) in versions {
        assert_eq!(
            found,
            Some(version),
            "Cargo.toml: {name} needs version = \"{version}\""
        );
    }
}

/// The licence texts sit at the top of the repository; each crate folder
/// links to them, so that they are part of what is uploaded.
#[cfg(unix)]
#[test]
fn every_crate_carries_the_licence_texts() {
    for folder in crate_folders() {
        for file in ["LICENSE-MIT", "LICENSE-APACHE"] {
            assert_eq!(
                read(&folder.join(file)),
                read(&repo().join(file)),
                "{}/{file}",
                folder.display()
            );
        }
    }
}

#[cfg(unix)]
mod script {
    use super::{publish_order, repo};
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::process::{Command, Output};

    /// Stands in for cargo: knows the version, records each `publish`, and
    /// can be told to refuse a crate once the way crates.io does when too
    /// many new crates arrive, or to fail for another reason.
    const FAKE_CARGO: &str = r#"#!/bin/sh
case "$1" in
  pkgid) echo "path+file:///somewhere/crates/fincast-cli#fincast@9.8.7" ;;
  publish)
    crate=""; previous=""; locked=no
    for arg in "$@"; do
      [ "$previous" = "-p" ] && crate="$arg"
      [ "$arg" = "--locked" ] && locked=yes
      previous="$arg"
    done
    echo "PUBLISH $crate locked=$locked" >> "$FAKE_DIR/log"
    if [ "$crate" = "${FAKE_LIMITED:-}" ] && [ ! -e "$FAKE_DIR/limited" ]; then
      : > "$FAKE_DIR/limited"
      echo "error: failed to publish to registry at https://crates.io" >&2
      echo "the remote server responded with an error (status 429 Too Many Requests): You have published too many new crates in a short period of time. Please try again after a while." >&2
      exit 101
    fi
    if [ "$crate" = "${FAKE_BROKEN:-}" ]; then
      echo "error: failed to verify package tarball" >&2
      exit 101
    fi
    echo "$crate" >> "$FAKE_DIR/published"
    ;;
  *) echo "unexpected: cargo $*" >&2; exit 2 ;;
esac
"#;

    /// Stands in for curl asking crates.io whether a version exists: the
    /// address is the last argument, the answer is the status code.
    const FAKE_CURL: &str = r#"#!/bin/sh
for arg in "$@"; do url="$arg"; done
echo "ASK $url" >> "$FAKE_DIR/log"
if [ -n "${FAKE_API_STATUS:-}" ]; then printf '%s' "$FAKE_API_STATUS"; exit 0; fi
crate="$(basename "$(dirname "$url")")"
if grep -qx "$crate" "$FAKE_DIR/published" 2>/dev/null; then printf 200; else printf 404; fi
"#;

    struct Registry {
        dir: tempfile::TempDir,
    }

    impl Registry {
        fn new() -> Registry {
            let dir = tempfile::tempdir().unwrap();
            for (name, text) in [("cargo", FAKE_CARGO), ("curl", FAKE_CURL)] {
                let program = dir.path().join(name);
                std::fs::write(&program, text).unwrap();
                std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            Registry { dir }
        }

        fn path(&self) -> &Path {
            self.dir.path()
        }

        /// Crates whose version is on the registry already.
        fn already_has(&self, crates: &[String]) {
            std::fs::write(self.path().join("published"), crates.join("\n") + "\n").unwrap();
        }

        fn run(&self, settings: &[(&str, &str)]) -> Output {
            let path = std::env::var("PATH").unwrap_or_default();
            let mut command = Command::new("bash");
            command
                .arg(repo().join("scripts/publish-crates.sh"))
                .env("PATH", format!("{}:{path}", self.path().display()))
                .env("FAKE_DIR", self.path())
                .env(
                    "FINCAST_PUBLISH_API",
                    "https://registry.invalid/api/v1/crates",
                )
                .env("FINCAST_PUBLISH_WAIT", "0")
                .env("CARGO_REGISTRY_TOKEN", "a-token-that-must-not-be-printed")
                .env_remove("FAKE_LIMITED")
                .env_remove("FAKE_BROKEN")
                .env_remove("FAKE_API_STATUS");
            for (key, value) in settings {
                command.env(key, value);
            }
            command.output().unwrap()
        }

        fn log(&self, kind: &str) -> Vec<String> {
            std::fs::read_to_string(self.path().join("log"))
                .unwrap_or_default()
                .lines()
                .filter_map(|line| line.strip_prefix(kind))
                .map(|rest| rest.trim().to_owned())
                .collect()
        }

        /// The crates `cargo publish` was called for, in order.
        fn published(&self) -> Vec<String> {
            self.log("PUBLISH")
                .iter()
                .map(|line| line.split(' ').next().unwrap().to_owned())
                .collect()
        }
    }

    fn text(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }

    #[test]
    fn publishes_every_crate_in_order_with_the_lock_file() {
        let registry = Registry::new();
        let output = registry.run(&[]);
        assert!(output.status.success(), "{}", text(&output.stderr));
        assert_eq!(registry.published(), publish_order());
        assert!(
            registry
                .log("PUBLISH")
                .iter()
                .all(|line| line.ends_with("locked=yes"))
        );
        // It asks about the version cargo reports, crate by crate.
        let asked = registry.log("ASK");
        assert_eq!(asked.len(), publish_order().len());
        assert_eq!(
            asked[0],
            "https://registry.invalid/api/v1/crates/fincast-core/9.8.7"
        );
        let said = text(&output.stdout) + &text(&output.stderr);
        assert!(said.contains("fincast 9.8.7 is on crates.io"), "{said}");
        assert!(!said.contains("a-token-that-must-not-be-printed"));
    }

    #[test]
    fn leaves_alone_what_is_already_published() {
        let registry = Registry::new();
        let order = publish_order();
        registry.already_has(&order[..3]);
        let output = registry.run(&[]);
        assert!(output.status.success(), "{}", text(&output.stderr));
        assert_eq!(registry.published(), order[3..]);
        assert!(
            text(&output.stdout).contains("fincast-core 9.8.7 is already on crates.io, skipped")
        );
    }

    #[test]
    fn waits_and_tries_again_when_crates_io_wants_a_pause() {
        let registry = Registry::new();
        let output = registry.run(&[("FAKE_LIMITED", "fincast")]);
        assert!(output.status.success(), "{}", text(&output.stderr));
        let published = registry.published();
        assert_eq!(
            published.iter().filter(|name| *name == "fincast").count(),
            2
        );
        assert_eq!(published.len(), publish_order().len() + 1);
        assert!(text(&output.stdout).contains("waiting 0 seconds"));
    }

    #[test]
    fn stops_at_a_crate_that_fails_and_says_how_to_carry_on() {
        let registry = Registry::new();
        let output = registry.run(&[("FAKE_BROKEN", "fincast-sources")]);
        assert!(!output.status.success());
        let order = publish_order();
        let at = order
            .iter()
            .position(|name| name == "fincast-sources")
            .unwrap();
        // Tried once, and nothing after it.
        assert_eq!(registry.published(), order[..=at]);
        assert!(
            text(&output.stderr).contains("run this again"),
            "{}",
            text(&output.stderr)
        );
    }

    #[test]
    fn publishes_nothing_when_crates_io_gives_no_clear_answer() {
        let registry = Registry::new();
        let output = registry.run(&[("FAKE_API_STATUS", "503")]);
        assert!(!output.status.success());
        assert!(registry.published().is_empty());
        assert!(
            text(&output.stderr).contains("answered 503"),
            "{}",
            text(&output.stderr)
        );
    }
}
