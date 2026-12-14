//! Where the helper program comes from.
//!
//! On macOS the helper is compiled together with fincast (see `build.rs`)
//! and carried inside the fincast program, which unpacks it on first use.
//! `FINCAST_AUDIOTAP` names another program to use instead; the tests use
//! that to put a stand-in in its place.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::{Error, Result};

/// The environment variable that names a helper to use instead.
pub const ENV: &str = "FINCAST_AUDIOTAP";

/// File name of the unpacked helper.
pub const FILE_NAME: &str = "fincast-audiotap";

/// The oldest macOS the helper runs on (Core Audio process taps).
pub const MIN_MACOS: (u32, u32) = (14, 2);

#[cfg(audiotap)]
const BUILT_IN: Option<&[u8]> = Some(include_bytes!(env!("FINCAST_AUDIOTAP_BIN")));
#[cfg(not(audiotap))]
const BUILT_IN: Option<&[u8]> = None;

/// Whether this build of fincast carries the helper.
pub fn is_built_in() -> bool {
    BUILT_IN.is_some()
}

/// Why this build carries no helper; empty when it does.
pub fn build_note() -> &'static str {
    env!("FINCAST_AUDIOTAP_NOTE")
}

/// The helper to run, unpacked into `install_dir` if need be.
pub fn locate(install_dir: &Path) -> Result<PathBuf> {
    let named = std::env::var_os(ENV).filter(|value| !value.is_empty());
    locate_with(named.map(PathBuf::from), BUILT_IN, install_dir)
}

fn locate_with(
    named: Option<PathBuf>,
    built_in: Option<&[u8]>,
    install_dir: &Path,
) -> Result<PathBuf> {
    if let Some(program) = named {
        if !program.is_file() {
            return Err(Error::Unavailable(format!(
                "{ENV} names {}, which does not exist",
                program.display()
            )));
        }
        return Ok(program);
    }
    let Some(bytes) = built_in else {
        return Err(Error::Unavailable(format!(
            "this build of fincast cannot record: {}",
            build_note()
        )));
    };
    let program = install_dir.join(FILE_NAME);
    // Unpacked again whenever it differs, so an updated fincast replaces it.
    if std::fs::read(&program).is_ok_and(|existing| existing == bytes) {
        return Ok(program);
    }
    let context = || {
        format!(
            "could not unpack the recorder into {}",
            install_dir.display()
        )
    };
    std::fs::create_dir_all(install_dir).map_err(Error::io(context()))?;
    let unpacking = install_dir.join(format!("{FILE_NAME}.new"));
    std::fs::write(&unpacking, bytes).map_err(Error::io(context()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&unpacking, std::fs::Permissions::from_mode(0o700))
            .map_err(Error::io(context()))?;
    }
    std::fs::rename(&unpacking, &program).map_err(Error::io(context()))?;
    Ok(program)
}

/// Asks the helper whether it can run here. Returns the macOS version it saw.
pub fn check(helper: &Path) -> Result<String> {
    let output = Command::new(helper)
        .arg("--check")
        .stdin(Stdio::null())
        .output()
        .map_err(|err| Error::Helper(format!("the recorder could not be started: {err}")))?;
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !output.status.success() || text.is_empty() {
        let reason = String::from_utf8_lossy(&output.stderr);
        let reason = reason.lines().next().unwrap_or("no reason given").trim();
        return Err(Error::Unavailable(format!(
            "the recorder does not run on this computer; it needs macOS {}.{} or later ({reason})",
            MIN_MACOS.0, MIN_MACOS.1
        )));
    }
    Ok(text)
}

/// Whether a macOS version such as `14.6.1` is new enough to record.
pub fn macos_can_record(version: &str) -> Option<bool> {
    let mut parts = version.trim().split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next().map_or(Some(0), |part| part.parse().ok())?;
    Some((major, minor) >= MIN_MACOS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_named_helper_wins_and_must_exist() {
        let dir = tempfile::tempdir().unwrap();
        let named = dir.path().join("mine");
        let error = locate_with(Some(named.clone()), Some(b"x"), dir.path()).unwrap_err();
        assert!(error.to_string().contains("does not exist"), "{error}");
        std::fs::write(&named, "").unwrap();
        assert_eq!(
            locate_with(Some(named.clone()), Some(b"x"), dir.path()).unwrap(),
            named
        );
    }

    #[test]
    fn the_built_in_helper_is_unpacked_and_kept_current() {
        let dir = tempfile::tempdir().unwrap();
        let install = dir.path().join("recording");
        let program = locate_with(None, Some(b"version one"), &install).unwrap();
        assert_eq!(program, install.join(FILE_NAME));
        assert_eq!(std::fs::read(&program).unwrap(), b"version one");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&program).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        locate_with(None, Some(b"version two"), &install).unwrap();
        assert_eq!(std::fs::read(&program).unwrap(), b"version two");
        assert!(!install.join(format!("{FILE_NAME}.new")).exists());
    }

    #[test]
    fn a_build_without_helper_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let error = locate_with(None, None, dir.path()).unwrap_err();
        assert!(matches!(error, Error::Unavailable(_)));
        assert!(error.to_string().contains("cannot record"), "{error}");
        if !is_built_in() {
            assert!(!build_note().is_empty());
        }
    }

    /// On a Mac a failed build of the recorder is only a warning, so that
    /// fincast still builds. The test run is where it becomes a failure.
    #[test]
    #[cfg(target_os = "macos")]
    fn the_recorder_is_built_on_macos() {
        assert!(is_built_in(), "{}", build_note());
    }

    #[test]
    fn knows_which_macos_versions_can_record() {
        assert_eq!(macos_can_record("14.2"), Some(true));
        assert_eq!(macos_can_record("14.6.1\n"), Some(true));
        assert_eq!(macos_can_record("15"), Some(true));
        assert_eq!(macos_can_record("26.1"), Some(true));
        assert_eq!(macos_can_record("14.1.2"), Some(false));
        assert_eq!(macos_can_record("13.6"), Some(false));
        assert_eq!(macos_can_record("Sonoma"), None);
    }
}
