//! Examples for every command: shown at the end of each `--help` and, all
//! together, by `fincast examples`.
//!
//! Every link, name and number here is made up. A test parses each example
//! with the real command line definition, so an example cannot outlive the
//! option it shows.

use std::fmt::Write as _;

use crate::args::ExamplesArgs;
use crate::outcome::Outcome;

/// One command line and what it is for.
pub struct Example {
    pub what: &'static str,
    pub line: &'static str,
}

/// The examples of one command.
pub struct Topic {
    /// The command's name on the command line.
    pub command: &'static str,
    /// The task, as the heading in `fincast examples`.
    pub task: &'static str,
    pub examples: &'static [Example],
}

const fn ex(what: &'static str, line: &'static str) -> Example {
    Example { what, line }
}

/// All topics, in the order a new user meets them.
pub const TOPICS: &[Topic] = &[
    Topic {
        command: "doctor",
        task: "Check the setup",
        examples: &[
            ex(
                "Check that everything fincast needs is there",
                "fincast doctor",
            ),
            ex(
                "The same, with yt-dlp and ffmpeg in a container",
                "fincast --tools container doctor",
            ),
            ex(
                "Also check that recording works (macOS)",
                "fincast doctor --record-test",
            ),
        ],
    },
    Topic {
        command: "plan",
        task: "Look before you download",
        examples: &[
            ex(
                "What a podcast link would give, in play order, without downloading",
                "fincast plan https://podcasts.apple.com/us/podcast/some-show/id1234567890",
            ),
            ex(
                "Only the five latest episodes of a feed",
                "fincast plan https://example.org/feed.xml --limit 5",
            ),
            ex(
                "The same as JSON, for a script",
                "fincast plan https://example.org/feed.xml --limit 5 --json",
            ),
        ],
    },
    Topic {
        command: "shows",
        task: "Take the shows you follow in Apple Podcasts (macOS)",
        examples: &[
            ex(
                "The shows you follow, with their feed addresses",
                "fincast shows",
            ),
            ex(
                "The same as a file of links, to delete the shows you do not want from",
                "fincast shows --links > podcasts.txt",
            ),
            ex(
                "Everything in the library, also what you do not follow",
                "fincast shows --all",
            ),
            ex(
                "From a copy of the library that you made yourself in Finder",
                "fincast shows --library ~/podcasts-copy/MTLibrary.sqlite --links > podcasts.txt",
            ),
        ],
    },
    Topic {
        command: "convert",
        task: "Download and convert to MP3",
        examples: &[
            ex(
                "The three latest episodes of a podcast",
                "fincast convert https://podcasts.apple.com/us/podcast/some-show/id1234567890 --limit 3",
            ),
            ex(
                "What a feed published in the last seven days",
                "fincast convert https://example.org/feed.xml --since 7d",
            ),
            ex(
                "This week's episodes of every show you follow in Apple Podcasts (macOS)",
                "fincast convert --followed --since 7d",
            ),
            ex(
                "Choose the episodes yourself, from a list with their descriptions",
                "fincast convert --followed --since 7d --pick",
            ),
            ex(
                "A YouTube playlist, into a folder with the name you want",
                "fincast convert \"https://www.youtube.com/playlist?list=PLAYLIST\" --collection \"Evening talks\"",
            ),
            ex(
                "A long talk in pieces of 15 minutes, at an even volume",
                "fincast convert \"https://www.youtube.com/watch?v=VIDEO\" --split 15 --normalize",
            ),
            ex(
                "The links listed in a file, into another output folder",
                "fincast convert --from-file links.txt -o ~/Music/swim",
            ),
            ex(
                "With yt-dlp and ffmpeg in a container",
                "fincast --tools container convert https://example.org/feed.xml --limit 1",
            ),
        ],
    },
    Topic {
        command: "record",
        task: "Record instead of downloading (macOS)",
        examples: &[
            ex(
                "A LinkedIn event replay, with the title and the folder you want",
                "fincast record https://www.linkedin.com/events/1234567890123456789/ --title \"Part 1\" --collection \"Design Talks\"",
            ),
            ex(
                "A YouTube mix: one MP3 per song, for about an hour",
                "fincast record \"https://www.youtube.com/watch?v=VIDEO&list=RDVIDEO\" --tracks --max-minutes 60",
            ),
            ex(
                "In Chrome, and audible while it records",
                "fincast record \"https://www.youtube.com/watch?v=VIDEO\" --browser chrome --listen",
            ),
            ex(
                "In the profile you signed in to with `fincast login youtube --record`",
                "fincast record \"https://www.youtube.com/watch?v=VIDEO\" --keep-profile",
            ),
        ],
    },
    Topic {
        command: "list",
        task: "See what is in the output folder",
        examples: &[
            ex(
                "The folders in play order, and how the device compares",
                "fincast list",
            ),
            ex("The files of folder 2", "fincast list 2"),
            ex(
                "The files of the folder with \"talks\" in its name",
                "fincast list talks",
            ),
            ex("Another output folder", "fincast list -o ~/Music/swim"),
        ],
    },
    Topic {
        command: "move",
        task: "Change the play order",
        examples: &[
            ex("Folder 3 plays first", "fincast move 3 1"),
            ex(
                "File 5 of folder 2 plays first in its folder",
                "fincast move 2/5 1",
            ),
            ex(
                "The folder with \"talks\" in its name plays second",
                "fincast move talks 2",
            ),
        ],
    },
    Topic {
        command: "rename",
        task: "Rename a folder",
        examples: &[ex(
            "Folder 3 gets a new name and keeps its number",
            "fincast rename 3 \"Evening talks\"",
        )],
    },
    Topic {
        command: "remove",
        task: "Delete folders or files",
        examples: &[
            ex("Delete folder 2 (asks first)", "fincast remove 2"),
            ex("Delete files 1 and 4 of folder 2", "fincast remove 2/1 2/4"),
            ex(
                "Delete the folder with \"talks\" in its name without asking",
                "fincast remove talks --yes",
            ),
        ],
    },
    Topic {
        command: "sync",
        task: "Copy to the headphones",
        examples: &[
            ex(
                "See what would be copied, without touching the device",
                "fincast sync --dry-run",
            ),
            ex(
                "Make the device hold what the output folder holds, in play order",
                "fincast sync",
            ),
            ex(
                "Copy, then eject the device so that it can be unplugged",
                "fincast sync --eject",
            ),
            ex(
                "When the device is not found by itself",
                "fincast sync --to \"/Volumes/SWIM PRO\"",
            ),
            ex(
                "Choose from a list which collections and files go on the device",
                "fincast sync --pick",
            ),
            ex(
                "Empty the device first, then put on it what you choose, and eject",
                "fincast sync --pick --wipe --eject",
            ),
            ex(
                "Take off everything fincast copied and copy it again",
                "fincast sync --rebuild",
            ),
        ],
    },
    Topic {
        command: "login",
        task: "Sign in for content that needs an account",
        examples: &[
            ex(
                "A separate YouTube login that only fincast uses",
                "fincast login youtube",
            ),
            ex(
                "LinkedIn, in the browser you choose",
                "fincast login linkedin --browser firefox",
            ),
            ex(
                "Sign in inside the profile kept for `fincast record --keep-profile`",
                "fincast login youtube --record",
            ),
        ],
    },
    Topic {
        command: "logout",
        task: "Sign out again",
        examples: &[
            ex("Forget the YouTube login", "fincast logout youtube"),
            ex(
                "Forget every login, and the profile kept for recording",
                "fincast logout",
            ),
            ex(
                "Only delete the profile kept for recording",
                "fincast logout --recording",
            ),
        ],
    },
    Topic {
        command: "update-ytdlp",
        task: "Keep yt-dlp up to date",
        examples: &[
            ex("Update the yt-dlp on this computer", "fincast update-ytdlp"),
            ex(
                "Rebuild the container image with the newest yt-dlp",
                "fincast --tools container update-ytdlp",
            ),
        ],
    },
    Topic {
        command: "clean",
        task: "Clean up after an interrupted run",
        examples: &[
            ex(
                "See what interrupted runs left behind",
                "fincast clean --dry-run",
            ),
            ex("Remove it", "fincast clean"),
            ex(
                "Remove it and sign out everywhere",
                "fincast clean --logins",
            ),
        ],
    },
    Topic {
        command: "completions",
        task: "Complete commands and options with the Tab key",
        examples: &[
            ex(
                "fish: switch it on now (to keep it, put the line into ~/.config/fish/completions/fincast.fish)",
                "COMPLETE=fish fincast | source",
            ),
            ex(
                "bash: the same, kept in ~/.bashrc (for zsh: COMPLETE=zsh and ~/.zshrc)",
                "eval \"$(COMPLETE=bash fincast)\"",
            ),
            ex("The same script, as a command", "fincast completions fish"),
        ],
    },
    Topic {
        command: "examples",
        task: "Find an example",
        examples: &[
            ex("Examples for every command", "fincast examples"),
            ex("Only those of one command", "fincast examples record"),
        ],
    },
];

/// The commands that have examples, as the values `fincast examples` accepts.
pub fn commands() -> Vec<&'static str> {
    TOPICS.iter().map(|topic| topic.command).collect()
}

fn topic(command: &str) -> Option<&'static Topic> {
    TOPICS.iter().find(|topic| topic.command == command)
}

fn write_examples(text: &mut String, examples: &[Example]) {
    for (index, example) in examples.iter().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        // Writing to a String cannot fail.
        let _ = writeln!(text, "  # {}", example.what);
        let _ = writeln!(text, "  {}", example.line);
    }
}

/// A heading styled like clap's own ("Usage:", "Options:"). clap takes the
/// styling out again when the help does not go to a terminal.
fn heading(text: &str) -> String {
    format!("\u{1b}[1m\u{1b}[4m{text}\u{1b}[0m")
}

/// The end of `fincast COMMAND --help`.
pub fn help(command: &str) -> String {
    let mut text = heading("Examples:");
    text.push('\n');
    if let Some(topic) = topic(command) {
        write_examples(&mut text, topic.examples);
    }
    text.trim_end().to_owned()
}

/// The end of `fincast --help`: the shortest way from a link to the
/// headphones, and where the rest is.
pub fn first_steps() -> String {
    let steps = [
        ex("Check the setup", "fincast doctor"),
        ex(
            "Put the three latest episodes of a podcast into ./fincast-out",
            "fincast convert https://podcasts.apple.com/us/podcast/some-show/id1234567890 --limit 3",
        ),
        ex("See what is there, in play order", "fincast list"),
        ex(
            "Copy it to the headphones and eject them",
            "fincast sync --eject",
        ),
    ];
    let mut text = heading("First steps:");
    text.push('\n');
    write_examples(&mut text, &steps);
    text.push('\n');
    text.push_str(
        "More: `fincast examples` shows examples for every command, and every\n\
         `fincast COMMAND --help` ends with its own. For completion with the Tab\n\
         key see `fincast completions --help`.",
    );
    text
}

/// What `fincast examples [COMMAND]` prints.
pub fn render(command: Option<&str>) -> String {
    let mut text = String::new();
    for topic in TOPICS {
        if command.is_some_and(|wanted| wanted != topic.command) {
            continue;
        }
        if !text.is_empty() {
            text.push('\n');
        }
        let _ = writeln!(text, "{} (fincast {})", topic.task, topic.command);
        write_examples(&mut text, topic.examples);
    }
    if command.is_none() {
        text.push_str(
            "\nEvery link and name above is made up: put your own in its place.\n\
             `fincast COMMAND --help` explains every option of a command.\n",
        );
    }
    text
}

pub fn run(args: &ExamplesArgs) -> Outcome {
    print!("{}", render(args.command.as_deref()));
    Outcome {
        succeeded: 1,
        ..Outcome::default()
    }
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use super::*;
    use crate::args::Cli;

    /// Splits a line the way a shell would for what the examples use: words,
    /// double quotes, and `> FILE` at the end.
    fn words(line: &str) -> Vec<String> {
        let line = line.split(" > ").next().unwrap_or(line);
        let mut words = Vec::new();
        let mut word = String::new();
        let mut quoted = false;
        let mut started = false;
        for c in line.chars() {
            match c {
                '"' => {
                    quoted = !quoted;
                    started = true;
                }
                ' ' if !quoted => {
                    if started {
                        words.push(std::mem::take(&mut word));
                        started = false;
                    }
                }
                c => {
                    word.push(c);
                    started = true;
                }
            }
        }
        assert!(!quoted, "unbalanced quotes in {line:?}");
        if started {
            words.push(word);
        }
        words
    }

    #[test]
    fn every_example_is_a_command_line_fincast_accepts() {
        let mut lines: Vec<(&str, &str)> = Vec::new();
        for topic in TOPICS {
            for example in topic.examples {
                lines.push((topic.command, example.line));
            }
        }
        let steps = first_steps();
        for line in steps.lines().filter_map(|l| l.strip_prefix("  fincast ")) {
            assert!(
                Cli::try_parse_from(words(&format!("fincast {line}"))).is_ok(),
                "{line}"
            );
        }
        for (command, line) in lines {
            if line.contains("COMPLETE=") {
                // A line for the shell around a bare `fincast`: the tests of
                // the completions run these for real.
                assert!(line.contains("fincast"), "{line}");
                continue;
            }
            let words = words(line);
            assert_eq!(words.first().map(String::as_str), Some("fincast"), "{line}");
            let cli = Cli::try_parse_from(&words);
            assert!(
                cli.is_ok(),
                "{line}: {:?}",
                cli.err().map(|e| e.to_string())
            );
            assert!(
                words.iter().any(|word| word == command),
                "{line} is not an example of `{command}`"
            );
        }
    }

    #[test]
    fn every_command_has_examples_in_its_help() {
        let cli = Cli::command();
        let mut seen = 0;
        for sub in cli.get_subcommands() {
            let name = sub.get_name();
            let topic = topic(name).unwrap_or_else(|| panic!("no examples for `{name}`"));
            assert!(!topic.examples.is_empty(), "{name}");
            let after = sub
                .get_after_help()
                .unwrap_or_else(|| panic!("`{name} --help` shows no examples"))
                .to_string();
            for example in topic.examples {
                assert!(after.contains(example.line), "{name}: {}", example.line);
            }
            seen += 1;
        }
        assert_eq!(seen, TOPICS.len(), "a topic without a command");
        assert!(cli.get_after_help().is_some());
    }

    #[test]
    fn examples_hold_nothing_but_made_up_links() {
        for topic in TOPICS {
            for example in topic.examples {
                for word in words(example.line) {
                    let Some(rest) = word.strip_prefix("https://") else {
                        continue;
                    };
                    assert!(
                        rest.starts_with("example.org/")
                            || rest.contains("VIDEO")
                            || rest.contains("PLAYLIST")
                            || rest.contains("1234567890"),
                        "{word}"
                    );
                }
            }
        }
    }

    #[test]
    fn examples_can_be_asked_for_one_command() {
        let all = render(None);
        let one = render(Some("record"));
        assert!(all.contains("fincast doctor") && all.contains("fincast sync"));
        assert!(one.contains("--tracks") && !one.contains("fincast sync"));
        assert!(one.starts_with("Record instead of downloading"));
        assert!(Cli::try_parse_from(["fincast", "examples", "record"]).is_ok());
        assert!(Cli::try_parse_from(["fincast", "examples", "nothing"]).is_err());
    }
}
