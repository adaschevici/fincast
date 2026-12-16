//! Finding the OpenSwim Pro's mount point, and ejecting it.
//!
//! In MP3 mode the device appears as a USB drive with the volume label
//! `SWIM PRO` (seen on macOS; see docs/device-notes.md).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, bail};

/// Volume label the device is expected to mount under.
pub const VOLUME_LABEL: &str = "SWIM PRO";

/// Places where a volume with that label would be mounted on this system.
fn candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if cfg!(target_os = "macos") {
        paths.push(PathBuf::from("/Volumes").join(VOLUME_LABEL));
    } else if cfg!(unix) {
        for user in ["USER", "LOGNAME"].iter().filter_map(std::env::var_os) {
            paths.push(PathBuf::from("/media").join(&user).join(VOLUME_LABEL));
            paths.push(PathBuf::from("/run/media").join(&user).join(VOLUME_LABEL));
        }
        paths.push(PathBuf::from("/media").join(VOLUME_LABEL));
        paths.push(PathBuf::from("/mnt").join(VOLUME_LABEL));
    }
    // Windows mounts by drive letter; finding the label needs platform APIs,
    // so there the user passes --to.
    paths
}

/// Mount points that exist right now.
pub fn find_mounted() -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = candidates()
        .into_iter()
        .filter(|path| path.is_dir())
        .collect();
    found.dedup();
    found
}

/// The program that ejects a drive, and its arguments.
#[derive(Debug, PartialEq, Eq)]
struct Eject {
    program: OsString,
    args: Vec<OsString>,
}

/// The system this fincast was built for, as far as ejecting goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum System {
    Macos,
    OtherUnix,
    Other,
}

impl System {
    fn current() -> System {
        if cfg!(target_os = "macos") {
            System::Macos
        } else if cfg!(unix) {
            System::OtherUnix
        } else {
            System::Other
        }
    }
}

/// How the drive mounted at `mount` is ejected: `FINCAST_EJECT` (a program
/// that gets the mount point; for tests and unusual systems), `diskutil
/// eject` on macOS, `udisksctl unmount` for `device` elsewhere on Unix.
fn eject_command(
    mount: &Path,
    system: System,
    own: Option<OsString>,
    device: impl FnOnce() -> anyhow::Result<OsString>,
) -> anyhow::Result<Eject> {
    if let Some(program) = own.filter(|program| !program.is_empty()) {
        return Ok(Eject {
            program,
            args: vec![mount.into()],
        });
    }
    match system {
        System::Macos => Ok(Eject {
            program: "diskutil".into(),
            args: vec!["eject".into(), mount.into()],
        }),
        System::OtherUnix => Ok(Eject {
            program: "udisksctl".into(),
            args: vec!["unmount".into(), "--block-device".into(), device()?],
        }),
        System::Other => bail!(
            "fincast cannot eject a drive on this system: use the system's own way \
             (on Windows \"Safely Remove Hardware\")"
        ),
    }
}

/// The block device mounted at `mount`, as `findmnt` reports it.
fn block_device(mount: &Path) -> anyhow::Result<OsString> {
    let output = Command::new("findmnt")
        .args(["--noheadings", "--output", "SOURCE", "--mountpoint"])
        .arg(mount)
        .output()
        .context("could not run findmnt to find the drive")?;
    let device = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if !output.status.success() || device.is_empty() {
        bail!("{} is not where a drive is mounted", mount.display());
    }
    Ok(device.into())
}

/// How often ejecting is tried: right after copying the system is often
/// still busy with the drive (writing out, indexing the new files).
const EJECT_TRIES: u32 = 8;

/// The pause between two tries; `FINCAST_EJECT_PAUSE_MS` shortens it in tests.
fn eject_pause() -> Duration {
    let millis = std::env::var("FINCAST_EJECT_PAUSE_MS")
        .ok()
        .and_then(|text| text.parse::<u64>().ok())
        .unwrap_or(3000);
    Duration::from_millis(millis)
}

/// One try. `Err` holds what the program said.
fn eject_once(command: &Eject) -> anyhow::Result<Result<(), String>> {
    let output = Command::new(&command.program)
        .args(&command.args)
        .output()
        .with_context(|| format!("could not run {}", command.program.to_string_lossy()))?;
    if output.status.success() {
        return Ok(Ok(()));
    }
    // diskutil explains on stdout, udisksctl on stderr.
    let mut said = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if said.is_empty() {
        said = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    }
    if said.is_empty() {
        said = format!("{} failed", command.program.to_string_lossy());
    }
    Ok(Err(said))
}

/// Ejects the drive mounted at `mount`, so that it can be unplugged. The
/// system writes out what it still holds for the drive first. A drive that is
/// busy is tried again for a while; `say` gets a line when that starts.
pub fn eject(mount: &Path, say: &mut dyn FnMut(String)) -> anyhow::Result<()> {
    let command = eject_command(
        mount,
        System::current(),
        std::env::var_os("FINCAST_EJECT"),
        || block_device(mount),
    )?;
    let pause = eject_pause();
    let mut said = String::new();
    for attempt in 1..=EJECT_TRIES {
        match eject_once(&command)? {
            Ok(()) => return Ok(()),
            Err(reason) => said = reason,
        }
        // Gone all the same (the system takes the mount point away).
        if !mount.is_dir() {
            return Ok(());
        }
        if attempt == 1 {
            let wait = pause.as_secs() * u64::from(EJECT_TRIES - 1);
            say(format!(
                "The drive is still busy ({}). Trying again for up to {wait} seconds.",
                said.lines().next().unwrap_or_default()
            ));
        }
        if attempt < EJECT_TRIES {
            std::thread::sleep(pause);
        }
    }
    bail!("{said}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none() -> anyhow::Result<OsString> {
        bail!("not asked for")
    }

    #[test]
    fn each_system_ejects_its_own_way() {
        let mount = Path::new("/Volumes/SWIM PRO");
        let mac = eject_command(mount, System::Macos, None, none).unwrap();
        assert_eq!(mac.program, "diskutil");
        assert_eq!(mac.args, ["eject", "/Volumes/SWIM PRO"]);

        let linux =
            eject_command(mount, System::OtherUnix, None, || Ok("/dev/sdb1".into())).unwrap();
        assert_eq!(linux.program, "udisksctl");
        assert_eq!(linux.args, ["unmount", "--block-device", "/dev/sdb1"]);
        assert!(eject_command(mount, System::OtherUnix, None, none).is_err());

        let err = eject_command(mount, System::Other, None, none).unwrap_err();
        assert!(err.to_string().contains("Safely Remove Hardware"));

        // A program of the user's own choice gets the mount point.
        for system in [System::Macos, System::OtherUnix, System::Other] {
            let own = eject_command(mount, system, Some("my-eject".into()), none).unwrap();
            assert_eq!(own.program, "my-eject");
            assert_eq!(own.args, ["/Volumes/SWIM PRO"]);
        }
        let empty = eject_command(mount, System::Macos, Some(OsString::new()), none).unwrap();
        assert_eq!(empty.program, "diskutil");
    }
}
