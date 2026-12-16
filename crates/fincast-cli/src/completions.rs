//! `fincast completions SHELL`: the script that teaches a shell fincast's
//! commands, options and their values.
//!
//! The script comes from the command line definition, so it cannot fall
//! behind it. For fish a few lines are added for what the generator leaves
//! out there: the values of a command's first word (`login youtube`), the
//! browser names, and `--tools` in front of the command.

use std::fmt::Write as _;
use std::io::Write as _;

use anyhow::Context;
use clap::{CommandFactory, ValueEnum};
use clap_complete::Shell;

use crate::args::{Cli, CompletionsArgs};
use crate::config::ToolsMode;
use crate::login::Site;
use crate::outcome::Outcome;

/// The names `--browser` takes besides a path, as in `login::browser`.
const BROWSERS: &[&str] = &["firefox", "chrome", "chromium", "brave", "edge"];

/// The functions the added fish lines use. `__fish_fincast_needs_command`
/// and `__fish_fincast_using_subcommand` are the generator's own.
const FISH_FUNCTIONS: &str = r#"
# Added by fincast to what the generator above writes.

# True between `fincast SUBCOMMAND` and its first word that is not an option.
# After the subcommand's name come the options of it that take a value.
function __fish_fincast_first_word_of
    __fish_fincast_using_subcommand $argv[1]
    or return 1
    set -l cmd (commandline -opc)
    set -l at (contains -i -- $argv[1] $cmd)
    or return 1
    set -l skip 0
    for word in $cmd[(math $at + 1)..-1]
        if test $skip -eq 1
            set skip 0
        else if contains -- $word $argv[2..-1]
            set skip 1
        else if not string match -q -- '-*' $word
            return 1
        end
    end
    return 0
end

# True right after `--tools` when no subcommand has been typed yet.
function __fish_fincast_tools_first
    set -l cmd (commandline -opc)
    test "$cmd[-1]" = --tools
    or return 1
    set -l sub (__fish_fincast_needs_command)
    test -z "$sub"
end
"#;

fn fish_values<T: ValueEnum>() -> String {
    let mut values = Vec::new();
    for variant in T::value_variants() {
        if let Some(value) = variant.to_possible_value() {
            values.push(value.get_name().to_owned());
        }
    }
    values.join(" ")
}

/// The lines added to the fish script.
fn fish_extra() -> String {
    let mut text = FISH_FUNCTIONS.to_owned();
    let sites = fish_values::<Site>();
    let mut first_word = |command: &str, takes_value: &str, values: &str, what: &str| {
        // Writing to a String cannot fail.
        let _ = writeln!(
            text,
            "complete -c fincast -n \"__fish_fincast_first_word_of {command} --tools{takes_value}\" -f -a \"{values}\" -d '{what}'"
        );
    };
    first_word("login", " --browser --start-url", &sites, "Site");
    first_word("logout", "", &sites, "Site");
    first_word("completions", "", &fish_values::<Shell>(), "Shell");
    first_word(
        "examples",
        "",
        &crate::examples::commands().join(" "),
        "Command",
    );
    let _ = writeln!(
        text,
        "complete -c fincast -n \"__fish_fincast_using_subcommand convert record login\" -l browser -r -a \"{}\" -d 'Browser'",
        BROWSERS.join(" ")
    );
    let _ = writeln!(
        text,
        "complete -c fincast -n \"__fish_fincast_tools_first\" -l tools -x -a \"{}\"",
        fish_values::<ToolsMode>()
    );
    text
}

/// The completion script for one shell.
pub fn script(shell: Shell) -> Vec<u8> {
    let mut command = Cli::command();
    let mut script = Vec::new();
    clap_complete::generate(shell, &mut command, "fincast", &mut script);
    if shell == Shell::Fish {
        script.extend_from_slice(fish_extra().as_bytes());
    }
    script
}

pub fn run(args: &CompletionsArgs) -> anyhow::Result<Outcome> {
    let mut out = std::io::stdout().lock();
    out.write_all(&script(args.shell))
        .and_then(|()| out.flush())
        .context("could not write the completion script")?;
    Ok(Outcome {
        succeeded: 1,
        ..Outcome::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(shell: Shell) -> String {
        String::from_utf8(script(shell)).unwrap()
    }

    #[test]
    fn every_shell_gets_a_script_that_knows_the_commands() {
        for shell in Shell::value_variants() {
            let script = text(*shell);
            for word in ["convert", "record", "sync", "clean", "tracks", "dry-run"] {
                assert!(script.contains(word), "{shell}: {word}");
            }
        }
    }

    #[test]
    fn the_fish_script_offers_values_and_folders() {
        let script = text(Shell::Fish);
        // The values of an option with a fixed set of them.
        assert!(script.contains("speech") && script.contains("music"));
        // Folders where a folder is wanted.
        assert!(script.contains("__fish_complete_directories"));
        // What fincast adds: sites, shells, commands with examples, browsers.
        assert!(script.contains("-f -a \"youtube linkedin\""));
        assert!(script.contains("-a \"bash elvish fish powershell zsh\""));
        assert!(script.contains("-a \"firefox chrome chromium brave edge\""));
        assert!(script.contains("-x -a \"host container\""));
        assert!(script.contains("first_word_of examples --tools\" -f -a \"doctor plan convert"));
    }

    #[cfg(unix)]
    #[test]
    fn the_browser_names_are_the_ones_fincast_knows() {
        assert_eq!(BROWSERS.join(", "), crate::login::browser::known_names());
    }
}
