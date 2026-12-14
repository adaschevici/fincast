//! Builds the macOS recorder helper (`helper/audiotap.swift`) with the Swift
//! compiler that comes with Apple's command line tools.
//!
//! A failure here must never stop fincast from building: everything except
//! `fincast record` works without the helper. So the outcome is passed on as
//! a `cfg` and a note, and a failed build is a warning.

use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(audiotap)");
    for file in ["build.rs", "helper/audiotap.swift", "helper/Info.plist"] {
        println!("cargo::rerun-if-changed={file}");
    }
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let note = if target_os == "macos" {
        match build_helper() {
            Ok(program) => {
                println!("cargo::rustc-cfg=audiotap");
                println!(
                    "cargo::rustc-env=FINCAST_AUDIOTAP_BIN={}",
                    program.display()
                );
                String::new()
            }
            Err(problem) => {
                println!(
                    "cargo::warning=the recorder for `fincast record` was not built; everything \
                     else works. The Swift compiler said:"
                );
                for line in &problem.lines {
                    println!("cargo::warning=  {line}");
                }
                if let Some(log) = &problem.log {
                    println!("cargo::warning=  (everything it said: {})", log.display());
                }
                format!("its recorder could not be built: {}", problem.summary)
            }
        }
    } else {
        "recording is only built on macOS".to_owned()
    };
    println!("cargo::rustc-env=FINCAST_AUDIOTAP_NOTE={note}");
}

/// Why the helper was not built.
struct Problem {
    /// One line, for `fincast doctor` and error messages.
    summary: String,
    /// The compiler's error lines, for the build output.
    lines: Vec<String>,
    /// Where the compiler's whole output was saved.
    log: Option<PathBuf>,
}

impl Problem {
    fn plain(summary: String) -> Problem {
        Problem {
            lines: vec![summary.clone()],
            summary,
            log: None,
        }
    }
}

fn build_helper() -> Result<PathBuf, Problem> {
    let out_dir =
        PathBuf::from(std::env::var("OUT_DIR").map_err(|err| Problem::plain(err.to_string()))?);
    let out = out_dir.join("fincast-audiotap");
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64".to_owned(),
        Ok(other) => other.to_owned(),
        Err(_) => return Err(Problem::plain("unknown target architecture".to_owned())),
    };
    // Process taps exist since macOS 14.2.
    let target = format!("{arch}-apple-macos14.2");
    let output = Command::new("swiftc")
        // One file with an `@main` type, not a script.
        .args(["-O", "-swift-version", "5", "-parse-as-library"])
        .args(["-target", &target, "-o"])
        .arg(&out)
        .arg("helper/audiotap.swift")
        // The usage text macOS shows when it asks for the recording permission.
        .args(["-Xlinker", "-sectcreate", "-Xlinker", "__TEXT"])
        .args(["-Xlinker", "__info_plist", "-Xlinker", "helper/Info.plist"])
        .output()
        .map_err(|err| {
            Problem::plain(format!(
                "the Swift compiler (swiftc) could not be started: {err}. It comes with \
                 Apple's command line tools: xcode-select --install"
            ))
        })?;
    if output.status.success() && out.is_file() {
        return Ok(out);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let log = out_dir.join("fincast-audiotap.log");
    let log = std::fs::write(&log, stderr.as_bytes()).ok().map(|()| log);
    let mut lines: Vec<String> = stderr
        .lines()
        .filter(|line| line.contains("error"))
        .take(8)
        .map(|line| line.trim().to_owned())
        .collect();
    if lines.is_empty() {
        lines = stderr
            .lines()
            .take(3)
            .map(|line| line.trim().to_owned())
            .collect();
    }
    // One line, so that it fits into an environment variable.
    let summary = lines
        .first()
        .cloned()
        .unwrap_or_else(|| "swiftc failed without saying why".to_owned());
    Err(Problem {
        summary,
        lines,
        log,
    })
}
