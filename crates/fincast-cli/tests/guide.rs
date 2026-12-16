//! `fincast examples`, the examples at the end of every `--help`, and
//! `fincast completions`.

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
        ("completions", "fincast completions fish > "),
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
        let script = ok(&fincast(home.path())
            .env("FINCAST_CONFIG", &config)
            .args(["completions", shell])
            .output()
            .unwrap());
        assert!(script.contains("update-ytdlp"), "{shell}");
        assert!(script.contains("keep-profile"), "{shell}");
    }
    let output = fincast(home.path())
        .args(["completions", "notashell"])
        .output()
        .unwrap();
    assert!(!output.status.success());
}

/// What fish offers for the words typed so far, with the script loaded.
fn fish_offers(home: &Path, script: &Path, typed: &str) -> Option<Vec<String>> {
    let output = Command::new("fish")
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", home)
        .current_dir(home)
        .arg("--no-config")
        .arg("-c")
        .arg("source $argv[1]; complete -C $argv[2]")
        .arg(script)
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
}

/// Runs where fish is installed; elsewhere there is nothing to ask.
#[test]
fn fish_completes_commands_values_and_first_words() {
    let home = tempfile::tempdir().unwrap();
    let script = home.path().join("fincast.fish");
    let output = fincast(home.path())
        .args(["completions", "fish"])
        .output()
        .unwrap();
    std::fs::write(&script, ok(&output)).unwrap();
    let work = home.path().join("work");
    std::fs::create_dir_all(work.join("a-folder")).unwrap();
    std::fs::write(work.join("a-file"), "").unwrap();

    let Some(commands) = fish_offers(&work, &script, "fincast re") else {
        eprintln!("fish is not installed: its completions were not tried");
        return;
    };
    assert_eq!(commands, ["record", "remove", "rename"]);
    let offers = |typed: &str| fish_offers(&work, &script, typed).unwrap();
    assert_eq!(
        offers("fincast convert --profile "),
        ["music", "source", "speech"]
    );
    assert_eq!(offers("fincast login "), ["linkedin", "youtube"]);
    assert_eq!(
        offers("fincast --tools container login --browser firefox "),
        ["linkedin", "youtube"]
    );
    assert_eq!(offers("fincast logout "), ["linkedin", "youtube"]);
    // Once the site is there, it is not offered again.
    assert!(!offers("fincast login youtube ").contains(&"linkedin".to_owned()));
    assert_eq!(
        offers("fincast completions "),
        ["bash", "elvish", "fish", "powershell", "zsh"]
    );
    assert!(offers("fincast examples ").contains(&"update-ytdlp".to_owned()));
    assert!(!offers("fincast examples record ").contains(&"sync".to_owned()));
    assert_eq!(offers("fincast --tools "), ["container", "host"]);
    assert_eq!(offers("fincast record --tools "), ["container", "host"]);
    assert!(offers("fincast --tools container ").contains(&"record".to_owned()));
    assert_eq!(
        offers("fincast record u --browser ch"),
        ["chrome", "chromium"]
    );
    // A folder where a folder is wanted, and no file.
    assert_eq!(offers("fincast sync --to "), ["a-folder/"]);
    assert!(offers("fincast record --").contains(&"--tracks".to_owned()));
}
