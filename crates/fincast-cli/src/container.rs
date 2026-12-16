//! Running the third-party tools (yt-dlp, ffmpeg, ffprobe, Deno) inside a
//! container while fincast itself runs on the host.
//!
//! Each tool call becomes `docker run --rm ... IMAGE tool args...`. The only
//! thing the container sees of the host is the session's scratch directory,
//! mounted under the same path, so the paths fincast passes to the tools mean
//! the same on both sides. ffmpeg and ffprobe get no network at all.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, bail};

/// Name of the locally built image.
pub const DEFAULT_IMAGE: &str = "fincast-tools:local";

/// The image's recipe, embedded so that an installed binary can build it anywhere.
const DOCKERFILE: &str = include_str!("../tools.Dockerfile");

/// A container engine (Docker or Podman) and the tools image.
#[derive(Debug, Clone)]
pub struct Engine {
    program: PathBuf,
    image: String,
    run_args: Vec<OsString>,
    build_args: Vec<OsString>,
}

fn env_words(name: &str) -> Vec<OsString> {
    std::env::var(name)
        .unwrap_or_default()
        .split_whitespace()
        .map(OsString::from)
        .collect()
}

fn starts(program: &str) -> bool {
    Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
}

impl Engine {
    /// `FINCAST_ENGINE`, else Docker, else Podman. `FINCAST_TOOLS_IMAGE` names
    /// the image; `FINCAST_DOCKER_ARGS` and `FINCAST_BUILD_ARGS` add arguments
    /// (separated by spaces) to every `run` and `build`.
    pub fn from_env() -> Engine {
        let program = std::env::var_os("FINCAST_ENGINE")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                if !starts("docker") && starts("podman") {
                    PathBuf::from("podman")
                } else {
                    PathBuf::from("docker")
                }
            });
        let image = std::env::var("FINCAST_TOOLS_IMAGE")
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| DEFAULT_IMAGE.to_owned());
        Engine {
            program,
            image,
            run_args: env_words("FINCAST_DOCKER_ARGS"),
            build_args: env_words("FINCAST_BUILD_ARGS"),
        }
    }

    pub fn image(&self) -> &str {
        &self.image
    }

    pub fn program(&self) -> &Path {
        &self.program
    }

    fn is_podman(&self) -> bool {
        self.program
            .file_stem()
            .is_some_and(|name| name.eq_ignore_ascii_case("podman"))
    }

    fn quiet(&self, args: &[&str]) -> std::io::Result<bool> {
        Command::new(&self.program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
    }

    /// Checks that the engine runs, and builds the image when it is not there yet.
    pub fn ensure_ready(&self) -> anyhow::Result<()> {
        if cfg!(windows) {
            bail!(
                "running the tools in a container is not supported on Windows yet; use --tools host"
            );
        }
        match self.quiet(&["info"]) {
            Ok(true) => {}
            Ok(false) => bail!(
                "'{}' is installed but not running (or not reachable). Start it and try again.",
                self.program.display()
            ),
            Err(error) => bail!(
                "the tools are set to run in a container, but '{}' could not be started ({error}). \
                 Install Docker Desktop (https://docs.docker.com/get-started/get-docker/) or Podman \
                 and start it, or use --tools host with yt-dlp and ffmpeg installed on this computer.",
                self.program.display()
            ),
        }
        if !self
            .quiet(&["image", "inspect", &self.image])
            .unwrap_or(false)
        {
            eprintln!(
                "Building the {} image with yt-dlp, ffmpeg and Deno. This happens once and takes a few minutes.",
                self.image
            );
            self.build(false)?;
        }
        Ok(())
    }

    /// Builds the image. `refresh` also pulls newer base images and installs
    /// the newest yt-dlp instead of reusing the cached layer.
    pub fn build(&self, refresh: bool) -> anyhow::Result<()> {
        let context = tempfile::TempDir::with_prefix("fincast-image-")
            .context("could not create a directory for the image recipe")?;
        crate::clean::mark_in_use(context.path());
        std::fs::write(context.path().join("Dockerfile"), DOCKERFILE)
            .context("could not write the image recipe")?;
        let mut command = Command::new(&self.program);
        command.arg("build").args(&self.build_args);
        if refresh {
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|elapsed| elapsed.as_secs())
                .unwrap_or_default();
            command
                .arg("--pull")
                .arg("--build-arg")
                .arg(format!("YTDLP_REFRESH={stamp}"));
        }
        command
            .arg("-t")
            .arg(&self.image)
            .arg(context.path())
            .stdin(Stdio::null())
            // Build progress is not a result: keep stdout for fincast's own output.
            .stdout(Stdio::from(std::io::stderr()));
        let status = command
            .status()
            .with_context(|| format!("could not start '{}'", self.program.display()))?;
        if !status.success() {
            bail!(
                "building the {} image failed (see the output above)",
                self.image
            );
        }
        Ok(())
    }

    /// The program and leading arguments that start a tool in the container:
    /// `docker run --rm ... IMAGE`, to be followed by the tool and its arguments.
    ///
    /// `work` is mounted under its own path and is all the tool can see of the
    /// host. Without `network` the container has none.
    pub fn launcher(&self, work: &Path, network: bool) -> (PathBuf, Vec<OsString>) {
        let mut args: Vec<OsString> = vec![
            "run".into(),
            "--rm".into(),
            "--init".into(),
            // The tools only read and write files in the scratch directory.
            "--cap-drop=ALL".into(),
            "--security-opt=no-new-privileges".into(),
        ];
        let network_chosen = self
            .run_args
            .iter()
            .any(|arg| arg.to_string_lossy().starts_with("--net"));
        if !network && !network_chosen {
            args.push("--network".into());
            args.push("none".into());
        }
        // Files the tools write must belong to the user, who reads them afterwards.
        if self.is_podman() {
            args.push("--userns=keep-id".into());
        } else if let Some(owner) = owner_of(work) {
            args.push("--user".into());
            args.push(owner.into());
        }
        let mut mount = OsString::from("type=bind,source=");
        mount.push(work);
        mount.push(",target=");
        mount.push(work);
        args.push("--mount".into());
        args.push(mount);
        args.push("--workdir".into());
        args.push(work.into());
        args.extend(self.run_args.iter().cloned());
        args.push((&self.image).into());
        (self.program.clone(), args)
    }
}

/// `uid:gid` of the directory's owner.
#[cfg(unix)]
fn owner_of(dir: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let metadata = std::fs::metadata(dir).ok()?;
    Some(format!("{}:{}", metadata.uid(), metadata.gid()))
}

#[cfg(not(unix))]
fn owner_of(_dir: &Path) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(program: &str, run_args: &[&str]) -> Engine {
        Engine {
            program: PathBuf::from(program),
            image: "fincast-tools:test".to_owned(),
            run_args: run_args.iter().map(OsString::from).collect(),
            build_args: Vec::new(),
        }
    }

    fn words(args: &[OsString]) -> Vec<String> {
        args.iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn launcher_mounts_only_the_work_directory() {
        let work = tempfile::tempdir().unwrap();
        let path = work.path().display().to_string();
        let (program, args) = engine("docker", &[]).launcher(work.path(), true);
        assert_eq!(program, PathBuf::from("docker"));
        let args = words(&args);
        assert_eq!(args[..3], ["run", "--rm", "--init"]);
        assert!(args.contains(&"--cap-drop=ALL".to_owned()), "{args:?}");
        assert!(
            args.contains(&"--security-opt=no-new-privileges".to_owned()),
            "{args:?}"
        );
        assert_eq!(args.last().unwrap(), "fincast-tools:test");
        let mounts: Vec<_> = args
            .iter()
            .filter(|arg| arg.contains("type=bind"))
            .collect();
        assert_eq!(mounts, [&format!("type=bind,source={path},target={path}")]);
        assert!(!args.contains(&"none".to_owned()), "{args:?}");
        #[cfg(unix)]
        assert!(args.contains(&"--user".to_owned()), "{args:?}");
    }

    #[test]
    fn tools_without_network_get_none() {
        let work = tempfile::tempdir().unwrap();
        let (_, args) = engine("docker", &[]).launcher(work.path(), false);
        let args = words(&args);
        let at = args.iter().position(|arg| arg == "--network").unwrap();
        assert_eq!(args[at + 1], "none");

        // An explicit network choice from FINCAST_DOCKER_ARGS wins.
        let (_, args) = engine("docker", &["--network", "host"]).launcher(work.path(), false);
        let args = words(&args);
        assert!(!args.contains(&"none".to_owned()), "{args:?}");
        assert!(args.contains(&"host".to_owned()), "{args:?}");
    }

    #[test]
    fn podman_keeps_the_user_id() {
        let work = tempfile::tempdir().unwrap();
        let (_, args) = engine("/usr/bin/podman", &[]).launcher(work.path(), true);
        let args = words(&args);
        assert!(args.contains(&"--userns=keep-id".to_owned()), "{args:?}");
        assert!(!args.contains(&"--user".to_owned()), "{args:?}");
    }

    #[test]
    fn the_embedded_recipe_installs_all_tools() {
        for needle in [
            "ffmpeg",
            "yt-dlp[default]",
            "deno",
            "sha256sum -c",
            "YTDLP_REFRESH",
        ] {
            assert!(DOCKERFILE.contains(needle), "{needle}");
        }
        // No build context: the recipe must not copy anything from it.
        assert!(!DOCKERFILE.lines().any(|line| line.starts_with("COPY")));
    }
}
