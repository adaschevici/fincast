//! Finding a browser to log in with.

use std::path::{Path, PathBuf};

use anyhow::bail;

/// How a browser hands over its cookies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// Firefox and its relatives: cookies are read from the profile's database.
    Firefox,
    /// Chrome, Chromium, Brave, Edge: cookies are asked for over the debugging pipe.
    Chromium,
}

/// A browser installed on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Browser {
    pub name: String,
    pub program: PathBuf,
    pub family: Family,
}

struct Known {
    key: &'static str,
    name: &'static str,
    family: Family,
    /// App bundle paths on macOS, relative to an Applications folder.
    mac: &'static [&'static str],
    /// Program names on PATH elsewhere.
    path: &'static [&'static str],
}

/// In the order they are tried when the user names none.
const KNOWN: &[Known] = &[
    Known {
        key: "firefox",
        name: "Firefox",
        family: Family::Firefox,
        mac: &["Firefox.app/Contents/MacOS/firefox"],
        path: &["firefox", "firefox-esr"],
    },
    Known {
        key: "chrome",
        name: "Google Chrome",
        family: Family::Chromium,
        mac: &["Google Chrome.app/Contents/MacOS/Google Chrome"],
        path: &["google-chrome", "google-chrome-stable"],
    },
    Known {
        key: "chromium",
        name: "Chromium",
        family: Family::Chromium,
        mac: &["Chromium.app/Contents/MacOS/Chromium"],
        path: &["chromium", "chromium-browser"],
    },
    Known {
        key: "brave",
        name: "Brave",
        family: Family::Chromium,
        mac: &["Brave Browser.app/Contents/MacOS/Brave Browser"],
        path: &["brave-browser", "brave"],
    },
    Known {
        key: "edge",
        name: "Microsoft Edge",
        family: Family::Chromium,
        mac: &["Microsoft Edge.app/Contents/MacOS/Microsoft Edge"],
        path: &["microsoft-edge", "microsoft-edge-stable"],
    },
];

/// Names accepted by `--browser`, for messages.
pub fn known_names() -> String {
    KNOWN
        .iter()
        .map(|known| known.key)
        .collect::<Vec<_>>()
        .join(", ")
}

fn on_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

fn installed(known: &Known) -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        let mut folders = vec![PathBuf::from("/Applications")];
        if let Some(home) = std::env::var_os("HOME") {
            folders.push(PathBuf::from(home).join("Applications"));
        }
        for folder in folders {
            for bundle in known.mac {
                let program = folder.join(bundle);
                if program.is_file() {
                    return Some(program);
                }
            }
        }
    }
    known.path.iter().find_map(|name| on_path(name))
}

/// Firefox relatives are recognised by name; everything else is taken to be
/// Chromium-based, which is true of nearly every other desktop browser.
fn family_of(program: &Path) -> Family {
    let name = program
        .file_name()
        .map(|name| name.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let firefox_like = ["firefox", "librewolf", "waterfox", "zen", "floorp"];
    if firefox_like.iter().any(|needle| name.contains(needle)) {
        Family::Firefox
    } else {
        Family::Chromium
    }
}

/// The browser to log in with: the one the user named (a known name or the
/// path of a program), otherwise the first known one that is installed.
pub fn find(choice: Option<&str>) -> anyhow::Result<Browser> {
    let Some(choice) = choice.map(str::trim).filter(|choice| !choice.is_empty()) else {
        return KNOWN
            .iter()
            .find_map(|known| {
                installed(known).map(|program| Browser {
                    name: known.name.to_owned(),
                    program,
                    family: known.family,
                })
            })
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "no browser was found (looked for {}). Pass --browser with the path of your \
                     browser's program.",
                    known_names()
                )
            });
    };
    if let Some(known) = KNOWN
        .iter()
        .find(|known| known.key.eq_ignore_ascii_case(choice))
    {
        return match installed(known) {
            Some(program) => Ok(Browser {
                name: known.name.to_owned(),
                program,
                family: known.family,
            }),
            None => bail!(
                "{} was not found on this computer. Pass --browser with the path of its program, \
                 or pick another of: {}.",
                known.name,
                known_names()
            ),
        };
    }
    let program = PathBuf::from(choice);
    let program = if program.is_file() {
        program
    } else if let Some(found) = on_path(choice) {
        found
    } else {
        bail!(
            "--browser {choice}: not one of {} and not the path of a program",
            known_names()
        );
    };
    Ok(Browser {
        name: program
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| choice.to_owned()),
        family: family_of(&program),
        program,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firefox_relatives_are_recognised_by_name() {
        assert_eq!(
            family_of(Path::new("/usr/bin/firefox-esr")),
            Family::Firefox
        );
        assert_eq!(
            family_of(Path::new(
                "/Applications/LibreWolf.app/Contents/MacOS/librewolf"
            )),
            Family::Firefox
        );
        assert_eq!(family_of(Path::new("/usr/bin/vivaldi")), Family::Chromium);
        assert_eq!(
            family_of(Path::new("/Applications/Arc.app/Contents/MacOS/Arc")),
            Family::Chromium
        );
    }

    #[test]
    fn a_path_is_taken_as_given() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("my-firefox");
        std::fs::write(&program, "").unwrap();
        let browser = find(Some(program.to_str().unwrap())).unwrap();
        assert_eq!(browser.family, Family::Firefox);
        assert_eq!(browser.program, program);

        let error = find(Some("/nonexistent/browser")).unwrap_err().to_string();
        assert!(error.contains("not the path of a program"), "{error}");
    }

    #[test]
    fn firefox_is_tried_first() {
        assert_eq!(KNOWN[0].key, "firefox");
        assert!(known_names().starts_with("firefox, chrome"));
    }
}
