//! Completion with the Tab key.
//!
//! The shell asks fincast itself what can come next, so what it offers always
//! matches the fincast that is installed. It is switched on by loading a
//! short script when the shell starts:
//!
//! ```text
//! COMPLETE=fish fincast | source        # fish
//! source <(COMPLETE=bash fincast)       # bash, zsh
//! ```
//!
//! `fincast completions SHELL` prints the same script.

use std::ffi::OsStr;
use std::io::Write as _;

use anyhow::Context;
use clap::CommandFactory;
use clap_complete::engine::{
    ArgValueCompleter, CompletionCandidate, PathCompleter, ValueCompleter,
};
use clap_complete::env::{CompleteEnv, Shells};

use crate::args::{Cli, CompletionsArgs};
use crate::outcome::Outcome;

/// The environment variable that switches a run to completion.
const VARIABLE: &str = "COMPLETE";

/// The names `--browser` takes besides a path, as in `login::browser`.
const BROWSERS: &[(&str, &str)] = &[
    ("firefox", "Firefox"),
    ("chrome", "Google Chrome"),
    ("chromium", "Chromium"),
    ("brave", "Brave"),
    ("edge", "Microsoft Edge"),
];

/// With `COMPLETE=SHELL` in the environment: prints the script for that
/// shell (no further words), or what can follow the words the shell passes,
/// and ends the process. Does nothing otherwise. Must run before anything is
/// written to stdout.
pub fn answer_the_shell() {
    CompleteEnv::with_factory(Cli::command)
        .var(VARIABLE)
        .complete();
}

/// What `--browser` offers: the browsers fincast knows by name, and paths.
pub fn browser() -> ArgValueCompleter {
    ArgValueCompleter::new(|current: &OsStr| {
        let typed = current.to_string_lossy();
        let mut candidates: Vec<CompletionCandidate> = BROWSERS
            .iter()
            .filter(|(key, _)| key.starts_with(typed.as_ref()))
            .map(|(key, name)| CompletionCandidate::new(*key).help(Some((*name).into())))
            .collect();
        candidates.extend(PathCompleter::any().complete(current));
        candidates
    })
}

/// The script that switches completion on in one shell, as
/// `COMPLETE=SHELL fincast` prints it.
pub fn script(shell: clap_complete::Shell) -> anyhow::Result<Vec<u8>> {
    let name = shell.to_string();
    let shells = Shells::builtins();
    let completer = shells
        .completer(&name)
        .with_context(|| format!("no completion for {name}"))?;
    let mut script = Vec::new();
    completer
        .write_registration(VARIABLE, "fincast", "fincast", "fincast", &mut script)
        .context("could not write the completion script")?;
    Ok(script)
}

pub fn run(args: &CompletionsArgs) -> anyhow::Result<Outcome> {
    let script = script(args.shell)?;
    let mut out = std::io::stdout().lock();
    out.write_all(&script)
        .and_then(|()| out.flush())
        .context("could not write the completion script")?;
    Ok(Outcome {
        succeeded: 1,
        ..Outcome::default()
    })
}

#[cfg(test)]
mod tests {
    use clap::ValueEnum;
    use clap_complete::Shell;

    use super::*;

    #[test]
    fn every_shell_gets_a_script_that_asks_fincast() {
        for shell in Shell::value_variants() {
            let script = String::from_utf8(script(*shell).unwrap()).unwrap();
            assert!(script.contains("fincast"), "{shell}");
            assert!(script.contains(VARIABLE), "{shell}");
        }
    }

    #[test]
    fn browsers_are_offered_by_name() {
        let names = |typed: &str| -> Vec<String> {
            browser()
                .complete(OsStr::new(typed))
                .iter()
                .map(|c| c.get_value().to_string_lossy().into_owned())
                .filter(|value| BROWSERS.iter().any(|(key, _)| key == value))
                .collect()
        };
        assert_eq!(names("ch"), ["chrome", "chromium"]);
        assert_eq!(names("fire"), ["firefox"]);
    }

    #[cfg(unix)]
    #[test]
    fn the_browser_names_are_the_ones_fincast_knows() {
        let keys: Vec<&str> = BROWSERS.iter().map(|(key, _)| *key).collect();
        assert_eq!(keys.join(", "), crate::login::browser::known_names());
    }
}
