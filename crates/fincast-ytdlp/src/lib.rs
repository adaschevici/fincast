//! The yt-dlp backend: resolves and fetches by running the user's own
//! `yt-dlp` program. Native targets only.
//!
//! fincast never passes options that defeat protection (for example
//! `--allow-unplayable-formats`) and never works around bot checks. Cookies
//! are used only when the user opts in with a cookies file.

mod errors;
mod parse;

use std::cell::Cell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use async_trait::async_trait;
use fincast_core::{
    Acquirer, BackendKind, DrmStatus, Error, Item, Media, MediaData, Plan, Resolver, Result,
    Unsupported, source,
};
use tokio::process::Command;

pub use errors::map_failure;
pub use parse::parse_dump;

/// Default program name looked up on `PATH`.
pub const DEFAULT_PROGRAM: &str = "yt-dlp";

/// Where to get yt-dlp.
pub const INSTALL_HINT: &str = "install it from https://github.com/yt-dlp/yt-dlp#installation \
     (for example `pipx install yt-dlp`), then run `fincast doctor`";

/// The environment variable that carries cookies.txt *content* (how a CI
/// secret arrives). fincast turns it into a private file; no program it
/// starts needs the variable itself, so it is taken out of their environment.
pub const COOKIES_ENV: &str = "FINCAST_COOKIES";

/// Whether `url` points at one of `hosts` or at a subdomain of one.
pub fn host_matches(url: &str, hosts: &[String]) -> bool {
    let Some(host) = url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_ascii_lowercase))
    else {
        return false;
    };
    hosts
        .iter()
        .any(|site| host == *site || host.ends_with(&format!(".{site}")))
}

/// Handle to a yt-dlp installation.
#[derive(Debug)]
pub struct YtDlp {
    program: PathBuf,
    launcher: Option<(PathBuf, Vec<OsString>)>,
    cookies: Option<PathBuf>,
    site_cookies: Vec<(Vec<String>, PathBuf)>,
    work_dir: PathBuf,
    downloads: Cell<u32>,
}

/// Captured result of one yt-dlp run.
struct RunOutput {
    success: bool,
    stdout: String,
    stderr: String,
}

impl YtDlp {
    /// Uses `program` (a name on `PATH` or a path) and downloads into `work_dir`.
    pub fn new(program: impl Into<PathBuf>, work_dir: impl Into<PathBuf>) -> YtDlp {
        YtDlp {
            program: program.into(),
            launcher: None,
            cookies: None,
            site_cookies: Vec::new(),
            work_dir: work_dir.into(),
            downloads: Cell::new(0),
        }
    }

    /// Opts in to the user's own cookies file (Netscape format).
    pub fn with_cookies(mut self, cookies: Option<PathBuf>) -> YtDlp {
        self.cookies = cookies;
        self
    }

    /// Cookies files that are only used for links to certain hosts: each entry
    /// lists hosts (subdomains included) and the file for them. A file given
    /// with [`YtDlp::with_cookies`] wins for every link.
    pub fn with_site_cookies(mut self, site_cookies: Vec<(Vec<String>, PathBuf)>) -> YtDlp {
        self.site_cookies = site_cookies;
        self
    }

    /// The cookies file yt-dlp gets for `url`, if any.
    fn cookies_for(&self, url: Option<&str>) -> Option<&Path> {
        if let Some(cookies) = &self.cookies {
            return Some(cookies);
        }
        let url = url?;
        self.site_cookies
            .iter()
            .find(|(hosts, _)| host_matches(url, hosts))
            .map(|(_, file)| file.as_path())
    }

    /// Starts yt-dlp through another program instead of directly: the command
    /// becomes `launcher args... yt-dlp ...`. This is how yt-dlp runs inside a
    /// container (`docker run ... IMAGE yt-dlp ...`); the work directory has to
    /// be visible to the launched program under the same path.
    pub fn with_launcher(mut self, launcher: impl Into<PathBuf>, args: Vec<OsString>) -> YtDlp {
        self.launcher = Some((launcher.into(), args));
        self
    }

    /// The program this handle runs.
    pub fn program(&self) -> &Path {
        &self.program
    }

    /// `yt-dlp --version`, e.g. `2026.12.06`.
    pub async fn version(&self) -> Result<String> {
        let output = self.run(vec!["--version".into()], None).await?;
        if !output.success {
            return Err(Error::Tool(format!(
                "{} --version failed: {}",
                self.program.display(),
                errors::last_error_line(&output.stderr)
            )));
        }
        Ok(output.stdout.trim().to_owned())
    }

    /// Runs yt-dlp's own updater (`yt-dlp -U`) and returns what it printed.
    pub async fn self_update(&self) -> Result<String> {
        let output = self.run(vec!["-U".into()], None).await?;
        let text = format!("{}{}", output.stdout, output.stderr)
            .trim()
            .to_owned();
        if output.success {
            Ok(text)
        } else {
            Err(Error::Tool(text))
        }
    }

    fn base_args(&self, url: &str) -> Vec<OsString> {
        // Ignore the user's yt-dlp config so runs are reproducible.
        let mut args: Vec<OsString> = vec![
            "--ignore-config".into(),
            "--no-warnings".into(),
            "--no-progress".into(),
        ];
        if let Some(cookies) = self.cookies_for(Some(url)) {
            args.push("--cookies".into());
            args.push(cookies.into());
        }
        args
    }

    /// Runs yt-dlp. `url` is the link the run is about; it selects the base
    /// arguments and the cookies. Without one, yt-dlp gets `args` only.
    async fn run(&self, args: Vec<OsString>, url: Option<&str>) -> Result<RunOutput> {
        let mut command = match &self.launcher {
            Some((launcher, launcher_args)) => {
                let mut command = Command::new(launcher);
                command.args(launcher_args).arg(&self.program);
                command
            }
            None => Command::new(&self.program),
        };
        if let Some(url) = url {
            command.args(self.base_args(url));
        }
        command
            .args(&args)
            // yt-dlp gets cookies as a file, and only for the links they are for.
            .env_remove(COOKIES_ENV)
            .stdin(Stdio::null())
            .kill_on_drop(true);
        // The cookies path is not secret but there is no reason to log it.
        tracing::debug!(program = %self.program.display(), args = ?args, "running yt-dlp");
        let output = command.output().await.map_err(|err| {
            let missing = err.kind() == std::io::ErrorKind::NotFound;
            if let Some((launcher, _)) = &self.launcher {
                let text = format!(
                    "could not start yt-dlp through '{}': {err}",
                    launcher.display()
                );
                if missing {
                    Error::ToolMissing(text)
                } else {
                    Error::Tool(text)
                }
            } else if missing {
                Error::ToolMissing(format!(
                    "yt-dlp was not found (looked for '{}'); {INSTALL_HINT}",
                    self.program.display()
                ))
            } else {
                Error::Tool(format!("could not run '{}': {err}", self.program.display()))
            }
        })?;
        Ok(RunOutput {
            success: output.status.success(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }
}

#[async_trait(?Send)]
impl Resolver for YtDlp {
    fn backend(&self) -> BackendKind {
        BackendKind::YtDlp
    }

    async fn resolve(&self, url: &str) -> Result<Plan> {
        let source = source::classify(url)?;
        let args: Vec<OsString> = vec![
            "--flat-playlist".into(),
            "--dump-single-json".into(),
            "--".into(),
            source.url.clone().into(),
        ];
        let output = self.run(args, Some(&source.url)).await?;
        if !output.success {
            return Err(map_failure(&output.stderr));
        }
        parse_dump(&output.stdout, &source)
    }
}

#[async_trait(?Send)]
impl Acquirer for YtDlp {
    fn backend(&self) -> BackendKind {
        BackendKind::YtDlp
    }

    async fn acquire(&self, item: &Item) -> Result<Media> {
        if item.drm == DrmStatus::Protected {
            return Err(Unsupported::Drm(errors::DRM_MESSAGE.to_owned()).into());
        }
        let number = self.downloads.get() + 1;
        self.downloads.set(number);
        let dir = self.work_dir.join(format!("download-{number:04}"));
        std::fs::create_dir_all(&dir)
            .map_err(|err| Error::Io(format!("could not create {}: {err}", dir.display())))?;

        let mut template = dir.join("media").into_os_string();
        template.push(".%(ext)s");
        let args: Vec<OsString> = vec![
            "--no-playlist".into(),
            "--format".into(),
            "bestaudio/best".into(),
            "--output".into(),
            template,
            "--".into(),
            item.media_url.clone().into(),
        ];
        let output = self.run(args, Some(&item.media_url)).await?;
        if !output.success {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(map_failure(&output.stderr));
        }
        let file = downloaded_file(&dir)?;
        let format = file
            .extension()
            .map(|ext| ext.to_string_lossy().to_ascii_lowercase());
        Ok(Media {
            data: MediaData::Stored(file.to_string_lossy().into_owned()),
            format,
        })
    }
}

/// The finished download in `dir` (ignoring partial files).
fn downloaded_file(dir: &Path) -> Result<PathBuf> {
    let io_error =
        |err: std::io::Error| Error::Io(format!("could not read {}: {err}", dir.display()));
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(io_error)? {
        let path = entry.map_err(io_error)?.path();
        let partial = path.extension().is_some_and(|ext| {
            ext.eq_ignore_ascii_case("part") || ext.eq_ignore_ascii_case("ytdl")
        });
        if path.is_file() && !partial {
            files.push(path);
        }
    }
    files.sort();
    files.into_iter().next().ok_or_else(|| Error::Backend {
        backend: BackendKind::YtDlp,
        message: "yt-dlp reported success but left no file".to_owned(),
    })
}
