//! `fincast examples`, the examples at the end of every `--help`, and
//! `fincast completions`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::{Command, Output};

fn fincast(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fincast"));
    command
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .env("FINCAST_CONFIG", home.join("no-config.toml"));
    command
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn ok(output: &Output) -> String {
    assert!(
        output.status.success(),
        "{}\n{}",
        text(&output.stdout),
        text(&output.stderr)
    );
    text(&output.stdout)
}

#[test]
fn every_help_ends_with_examples() {
    let home = tempfile::tempdir().unwrap();
    let top = ok(&fincast(home.path()).arg("--help").output().unwrap());
    assert!(top.contains("First steps:"), "{top}");
    assert!(top.contains("fincast examples"), "{top}");
    // Not a terminal: no styling characters in the text.
    assert!(!top.contains('\u{1b}'), "{top}");

    let short = ok(&fincast(home.path()).arg("-h").output().unwrap());
    assert!(short.contains("First steps:"), "{short}");

    // fincast alone: the same help instead of a bare complaint.
    let output = fincast(home.path()).output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    let bare = text(&output.stderr);
    assert!(
        bare.contains("Commands:") && bare.contains("First steps:"),
        "{bare}"
    );

    for (command, line) in [
        (
            "convert",
            "fincast convert https://example.org/feed.xml --since 7d",
        ),
        ("record", "--tracks --max-minutes 60"),
        ("sync", "fincast sync --dry-run"),
        ("move", "fincast move 3 1"),
        ("clean", "fincast clean --dry-run"),
        ("update-ytdlp", "fincast --tools container update-ytdlp"),
        ("completions", "COMPLETE=fish fincast | source"),
    ] {
        let help = ok(&fincast(home.path())
            .args([command, "--help"])
            .output()
            .unwrap());
        assert!(help.contains("\nExamples:\n"), "{command}: {help}");
        assert!(help.contains(line), "{command}: {help}");
    }
}

#[test]
fn examples_lists_every_task_or_one() {
    let home = tempfile::tempdir().unwrap();
    let all = ok(&fincast(home.path()).arg("examples").output().unwrap());
    for heading in [
        "Check the setup (fincast doctor)",
        "Download and convert to MP3 (fincast convert)",
        "Record instead of downloading (macOS) (fincast record)",
        "Copy to the headphones (fincast sync)",
        "Clean up after an interrupted run (fincast clean)",
    ] {
        assert!(all.contains(heading), "{heading}: {all}");
    }
    let one = ok(&fincast(home.path())
        .args(["examples", "sync"])
        .output()
        .unwrap());
    assert!(
        one.starts_with("Copy to the headphones (fincast sync)\n"),
        "{one}"
    );
    assert!(!one.contains("fincast convert"), "{one}");

    let output = fincast(home.path())
        .args(["examples", "nothing"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("possible values"));
}

#[test]
fn examples_and_completions_do_not_need_a_working_configuration() {
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("broken.toml");
    std::fs::write(&config, "this is = not [ a config file\n").unwrap();
    // The configuration really is refused by a command that reads it.
    let output = fincast(home.path())
        .env("FINCAST_CONFIG", &config)
        .arg("list")
        .output()
        .unwrap();
    assert!(!output.status.success());

    let examples = ok(&fincast(home.path())
        .env("FINCAST_CONFIG", &config)
        .arg("examples")
        .output()
        .unwrap());
    assert!(examples.contains("fincast doctor"));
    for shell in ["bash", "elvish", "fish", "powershell", "zsh"] {
        // The command and the environment variable print the same script,
        // but for the name fincast is called by.
        let by_command = ok(&fincast(home.path())
            .env("FINCAST_CONFIG", &config)
            .args(["completions", shell])
            .output()
            .unwrap());
        assert!(by_command.contains("COMPLETE"), "{shell}: {by_command}");
        assert!(by_command.contains("fincast"), "{shell}: {by_command}");
        let by_variable = ok(&fincast(home.path())
            .env("FINCAST_CONFIG", &config)
            .env("COMPLETE", shell)
            .output()
            .unwrap());
        assert!(by_variable.contains("COMPLETE"), "{shell}: {by_variable}");
        // Where a path is written as it is (no backslashes to escape).
        if cfg!(unix) {
            let program = env!("CARGO_BIN_EXE_fincast");
            assert!(by_variable.contains(program), "{shell}: {by_variable}");
            assert_eq!(
                by_variable.replace(program, "fincast"),
                by_command,
                "{shell}"
            );
        }
    }
    let output = fincast(home.path())
        .args(["completions", "notashell"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let output = fincast(home.path())
        .env("COMPLETE", "notashell")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("unknown shell"));
    // COMPLETE=0 and an empty COMPLETE leave fincast as it is.
    for off in ["0", ""] {
        let output = fincast(home.path())
            .env("COMPLETE", off)
            .args(["examples", "sync"])
            .output()
            .unwrap();
        assert!(ok(&output).contains("fincast sync --dry-run"));
    }
}

/// A folder to complete in: one folder and one file.
fn workplace(home: &Path) -> std::path::PathBuf {
    let work = home.join("work");
    std::fs::create_dir_all(work.join("a-folder")).unwrap();
    std::fs::write(work.join("a-file"), "").unwrap();
    work
}

/// What fincast answers a shell that asks what can follow these words (the
/// last one is the word being typed), the way fish asks.
fn answers(work: &Path, words: &[&str]) -> Vec<String> {
    let output = fincast(work)
        .current_dir(work)
        .env("COMPLETE", "fish")
        .arg("--")
        .arg("fincast")
        .args(words)
        .output()
        .unwrap();
    ok(&output)
        .lines()
        .map(|line| line.split('\t').next().unwrap_or(line).to_owned())
        .collect()
}

#[test]
fn fincast_tells_the_shell_what_can_come_next() {
    let home = tempfile::tempdir().unwrap();
    let work = workplace(home.path());
    let answers = |words: &[&str]| answers(&work, words);
    let has = |list: &[String], word: &str| list.iter().any(|item| item == word);

    assert_eq!(answers(&["re"]), ["record", "rename", "remove"]);
    let commands = answers(&[""]);
    for command in [
        "plan",
        "convert",
        "sync",
        "clean",
        "completions",
        "examples",
    ] {
        assert!(has(&commands, command), "{command}: {commands:?}");
    }
    // Options, and the values of those with a fixed set.
    let options = answers(&["record", "--"]);
    assert!(has(&options, "--tracks") && has(&options, "--max-minutes"));
    assert_eq!(
        answers(&["convert", "--profile", ""]),
        ["speech", "music", "source"]
    );
    assert_eq!(answers(&["convert", "--order", "n"]), ["newest"]);
    // --tools in front of the command, and the command after it.
    assert_eq!(answers(&["--tools", ""]), ["host", "container"]);
    assert!(has(&answers(&["--tools", "container", ""]), "record"));
    // The first word of a command.
    let sites = answers(&["login", ""]);
    assert_eq!(sites[..2], ["youtube", "linkedin"]);
    let sites = answers(&["--tools", "container", "login", "--browser", "firefox", ""]);
    assert_eq!(sites[..2], ["youtube", "linkedin"]);
    assert!(!has(&answers(&["login", "youtube", ""]), "linkedin"));
    assert_eq!(
        answers(&["completions", ""])[..5],
        ["bash", "elvish", "fish", "powershell", "zsh"]
    );
    assert_eq!(answers(&["examples", "up"]), ["update-ytdlp"]);
    // Browsers by name, and a path all the same.
    assert_eq!(
        answers(&["record", "u", "--browser", "ch"]),
        ["chrome", "chromium"]
    );
    if !cfg!(unix) {
        // Paths are written differently elsewhere.
        return;
    }
    let browsers = answers(&["login", "youtube", "--browser", ""]);
    assert!(
        has(&browsers, "firefox") && has(&browsers, "a-folder/"),
        "{browsers:?}"
    );
    // A folder where a folder is wanted, a file where a file is.
    let folders = answers(&["sync", "--to", "a"]);
    assert_eq!(folders, ["a-folder/"]);
    let files = answers(&["convert", "--from-file", "a-"]);
    assert!(
        has(&files, "a-file") && has(&files, "a-folder/"),
        "{files:?}"
    );
}

/// In a real fish, switched on the way docs/completion.md says. Runs where fish is
/// installed; elsewhere there is nothing to ask.
#[test]
fn fish_completes_once_the_line_is_sourced() {
    let home = tempfile::tempdir().unwrap();
    let work = workplace(home.path());
    let offers = |typed: &str| -> Option<Vec<String>> {
        let output = Command::new("fish")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", home.path())
            .env("FINCAST", env!("CARGO_BIN_EXE_fincast"))
            .current_dir(&work)
            .arg("--no-config")
            .arg("-c")
            .arg("COMPLETE=fish $FINCAST | source; complete -C $argv[1]")
            .arg(typed)
            .output()
            .ok()?;
        assert!(output.status.success(), "{}", text(&output.stderr));
        Some(
            text(&output.stdout)
                .lines()
                .map(|line| line.split('\t').next().unwrap_or(line).to_owned())
                .collect(),
        )
    };
    let Some(commands) = offers("fincast re") else {
        eprintln!("fish is not installed: its completions were not tried");
        return;
    };
    assert_eq!(commands, ["record", "rename", "remove"]);
    let offers = |typed: &str| offers(typed).unwrap();
    assert_eq!(
        offers("fincast convert --profile "),
        ["speech", "music", "source"]
    );
    assert_eq!(offers("fincast --tools "), ["host", "container"]);
    assert_eq!(offers("fincast login ")[..2], ["youtube", "linkedin"]);
    assert_eq!(
        offers("fincast record u --browser ch"),
        ["chrome", "chromium"]
    );
    assert_eq!(offers("fincast sync --to a"), ["a-folder/"]);
    assert!(offers("fincast record --").contains(&"--tracks".to_owned()));
}

/// In a real bash, switched on with the line that also works in the bash 3.2
/// of macOS (`source <(...)` reads nothing there).
#[cfg(unix)]
#[test]
fn bash_completes_once_the_line_is_evaluated() {
    let home = tempfile::tempdir().unwrap();
    let work = workplace(home.path());
    let script = r#"
eval "$(COMPLETE=bash "$FINCAST")"
complete -p fincast >/dev/null || exit 3
COMP_WORDS=("$@"); COMP_CWORD=$(( $# - 1 )); COMP_TYPE=9; COMPREPLY=()
_clap_complete_fincast fincast "${COMP_WORDS[COMP_CWORD]}" "${COMP_WORDS[COMP_CWORD-1]}"
printf '%s\n' "${COMPREPLY[@]}"
"#;
    let offers = |words: &[&str]| -> Option<Vec<String>> {
        let output = Command::new("bash")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", home.path())
            .env("FINCAST", env!("CARGO_BIN_EXE_fincast"))
            .current_dir(&work)
            .args(["--noprofile", "--norc", "-c", script, "bash", "fincast"])
            .args(words)
            .output()
            .ok()?;
        assert!(
            output.status.success(),
            "{}\n{}",
            text(&output.stdout),
            text(&output.stderr)
        );
        Some(
            text(&output.stdout)
                .lines()
                .filter(|line| !line.is_empty())
                .map(str::to_owned)
                .collect(),
        )
    };
    let Some(commands) = offers(&["re"]) else {
        eprintln!("bash is not installed: its completions were not tried");
        return;
    };
    assert_eq!(commands, ["record", "rename", "remove"]);
    let offers = |words: &[&str]| offers(words).unwrap();
    assert_eq!(
        offers(&["convert", "--profile", ""]),
        ["speech", "music", "source"]
    );
    assert_eq!(offers(&["--tools", ""]), ["host", "container"]);
    assert_eq!(offers(&["login", ""])[..2], ["youtube", "linkedin"]);
    assert_eq!(
        offers(&["record", "u", "--browser", "ch"]),
        ["chrome", "chromium"]
    );
    assert_eq!(offers(&["sync", "--to", "a"]), ["a-folder/"]);
    assert_eq!(offers(&["clean", "--d"]), ["--dry-run"]);
}
