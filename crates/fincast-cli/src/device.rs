//! Finding the OpenSwim Pro's mount point.
//!
//! In MP3 mode the device appears as a USB drive. Its volume label is taken
//! to be `SWIM PRO` (see docs/device-notes.md: to be confirmed on hardware).

use std::path::PathBuf;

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
