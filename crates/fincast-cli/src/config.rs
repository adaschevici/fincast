//! Optional configuration file.
//!
//! `config.toml` in the platform config directory (see `fincast doctor`), or
//! the file named by `FINCAST_CONFIG`. Secrets never go in here.

use std::path::PathBuf;

use anyhow::Context;
use serde::Deserialize;

/// Where the third-party tools run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum ToolsMode {
    /// yt-dlp, ffmpeg and Deno installed on this computer.
    #[default]
    Host,
    /// The same tools inside a container image that fincast builds itself.
    Container,
}

/// Settings read from `config.toml`. Every key is optional.
#[derive(Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Default `--profile`: `speech`, `music` or `source`.
    pub profile: Option<String>,
    /// Default output directory for `convert` and source for `sync`
    /// (the `FINCAST_OUTPUT` environment variable wins over it).
    pub output: Option<PathBuf>,
    /// Where the tools run: `host` (default) or `container`.
    pub tools: Option<ToolsMode>,
    /// Browser for `fincast login`: a known name or the path of its program.
    pub browser: Option<String>,
    /// `true`: `fincast sync` ejects the device when it is done, as with
    /// `--eject`.
    pub eject: Option<bool>,
    /// `true`: `fincast sync` empties the device before it writes, as with
    /// `--wipe`.
    pub wipe: Option<bool>,
    /// Path to yt-dlp.
    pub yt_dlp: Option<PathBuf>,
    /// Path to ffmpeg.
    pub ffmpeg: Option<PathBuf>,
    /// Path to ffprobe.
    pub ffprobe: Option<PathBuf>,
}

/// Where the config file lives.
pub fn config_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("FINCAST_CONFIG") {
        return Some(PathBuf::from(path));
    }
    let variable = |name: &str| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    platform_config_dir(variable).map(|dir| dir.join("fincast").join("config.toml"))
}

/// The per-user configuration directory, following each platform's convention:
/// `%APPDATA%` on Windows, `~/Library/Application Support` on macOS, and
/// `$XDG_CONFIG_HOME` or `~/.config` elsewhere.
fn platform_config_dir(variable: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    if cfg!(windows) {
        variable("APPDATA")
    } else if cfg!(target_os = "macos") {
        variable("HOME").map(|home| home.join("Library").join("Application Support"))
    } else {
        variable("XDG_CONFIG_HOME")
            .filter(|path| path.is_absolute())
            .or_else(|| variable("HOME").map(|home| home.join(".config")))
    }
}

impl Config {
    /// Loads the config file, or defaults when there is none.
    pub fn load() -> anyhow::Result<Config> {
        let Some(path) = config_path() else {
            return Ok(Config::default());
        };
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(err) => {
                return Err(err).with_context(|| format!("could not read {}", path.display()));
            }
        };
        Config::parse(&text).with_context(|| format!("{} is not valid", path.display()))
    }

    fn parse(text: &str) -> anyhow::Result<Config> {
        let config: Config = toml::from_str(text)?;
        if let Some(profile) = &config.profile {
            profile.parse::<fincast_core::AudioProfile>()?;
        }
        Ok(config)
    }

    /// The default output directory: `FINCAST_OUTPUT`, then `output` from the
    /// config file, then `./fincast-out`.
    pub fn output_dir(&self) -> PathBuf {
        self.output_dir_with(std::env::var_os("FINCAST_OUTPUT").map(PathBuf::from))
    }

    fn output_dir_with(&self, from_env: Option<PathBuf>) -> PathBuf {
        from_env
            .filter(|path| !path.as_os_str().is_empty())
            .or_else(|| self.output.clone())
            .unwrap_or_else(|| PathBuf::from("fincast-out"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_full_config() {
        let config = Config::parse(
            "profile = \"music\"\noutput = \"/data/swim\"\nyt_dlp = \"/opt/yt-dlp\"\nffmpeg = \"/opt/ffmpeg\"\nffprobe = \"/opt/ffprobe\"\n",
        )
        .unwrap();
        assert_eq!(config.profile.as_deref(), Some("music"));
        assert_eq!(config.output_dir_with(None), PathBuf::from("/data/swim"));
        assert_eq!(
            config.output_dir_with(Some(PathBuf::from("/out"))),
            PathBuf::from("/out")
        );
        assert_eq!(
            config.output_dir_with(Some(PathBuf::new())),
            PathBuf::from("/data/swim")
        );
        assert_eq!(config.yt_dlp, Some(PathBuf::from("/opt/yt-dlp")));
        assert_eq!(config.tools, None);
        let config = Config::parse("tools = \"container\"\n").unwrap();
        assert_eq!(config.tools, Some(ToolsMode::Container));
        assert!(Config::parse("tools = \"cloud\"\n").is_err());
        assert_eq!(config.eject, None);
        assert_eq!(Config::parse("eject = true\n").unwrap().eject, Some(true));
        assert!(Config::parse("eject = \"yes\"\n").is_err());
        assert_eq!(config.wipe, None);
        assert_eq!(Config::parse("wipe = true\n").unwrap().wipe, Some(true));
    }

    #[test]
    fn empty_config_uses_defaults() {
        let config = Config::parse("").unwrap();
        assert_eq!(config, Config::default());
        assert_eq!(config.output_dir_with(None), PathBuf::from("fincast-out"));
    }

    #[test]
    #[cfg(all(unix, not(target_os = "macos")))]
    fn config_dir_follows_xdg() {
        let with = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| PathBuf::from(value))
            }
        };
        assert_eq!(
            platform_config_dir(with(&[("XDG_CONFIG_HOME", "/xdg"), ("HOME", "/home/me")])),
            Some(PathBuf::from("/xdg"))
        );
        assert_eq!(
            platform_config_dir(with(&[("HOME", "/home/me")])),
            Some(PathBuf::from("/home/me/.config"))
        );
        assert_eq!(
            platform_config_dir(with(&[
                ("XDG_CONFIG_HOME", "relative"),
                ("HOME", "/home/me")
            ])),
            Some(PathBuf::from("/home/me/.config")),
            "relative XDG paths are invalid and ignored"
        );
        assert_eq!(platform_config_dir(with(&[])), None);
    }

    #[test]
    fn rejects_typos_and_bad_profiles() {
        assert!(Config::parse("profle = \"music\"").is_err());
        assert!(Config::parse("profile = \"flac\"").is_err());
    }
}
