//! Running the helper program.

use std::io::{BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::protocol::{Message, read_message};
use crate::{Error, Result};

/// The most of the helper's error output that is kept.
const STDERR_KEPT: usize = 4_000;

/// What the helper delivers.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// A message.
    Message(Message),
    /// The helper's output ended; the text says why, when that is known.
    Closed(String),
}

/// A running helper that listens to one program.
#[derive(Debug)]
pub struct Tap {
    child: Child,
    /// Closing this asks the helper to stop.
    stdin: Option<ChildStdin>,
    events: Receiver<Event>,
    stderr: Arc<Mutex<Vec<u8>>>,
}

impl Tap {
    /// Starts `helper` listening to the process `root_pid` and its children.
    ///
    /// The program is muted on the speakers while it is recorded, unless
    /// `audible` is set.
    pub fn start(helper: &Path, root_pid: u32, audible: bool) -> Result<Tap> {
        let mut command = Command::new(helper);
        command.arg("--root-pid").arg(root_pid.to_string());
        if audible {
            command.arg("--listen");
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| {
                Error::Helper(format!(
                    "the recorder {} could not be started: {err}",
                    helper.display()
                ))
            })?;
        let stdin = child.stdin.take();
        let (sender, events) = channel();
        if let Some(stdout) = child.stdout.take() {
            std::thread::spawn(move || {
                let mut reader = BufReader::with_capacity(1 << 16, stdout);
                loop {
                    let event = match read_message(&mut reader) {
                        Ok(Some(message)) => Event::Message(message),
                        Ok(None) => Event::Closed(String::new()),
                        Err(error) => Event::Closed(error.to_string()),
                    };
                    let last = matches!(event, Event::Closed(_));
                    if sender.send(event).is_err() || last {
                        break;
                    }
                }
            });
        }
        let stderr = Arc::new(Mutex::new(Vec::new()));
        if let Some(mut output) = child.stderr.take() {
            let kept = Arc::clone(&stderr);
            std::thread::spawn(move || {
                let mut buffer = [0u8; 1024];
                while let Ok(count) = output.read(&mut buffer) {
                    if count == 0 {
                        break;
                    }
                    if let Ok(mut kept) = kept.lock() {
                        kept.extend_from_slice(&buffer[..count]);
                        let extra = kept.len().saturating_sub(STDERR_KEPT);
                        kept.drain(..extra);
                    }
                }
            });
        }
        Ok(Tap {
            child,
            stdin,
            events,
            stderr,
        })
    }

    /// What the helper delivers.
    pub fn events(&self) -> &Receiver<Event> {
        &self.events
    }

    /// The end of what the helper wrote to its error output.
    pub fn error_output(&self) -> String {
        self.stderr
            .lock()
            .map(|kept| String::from_utf8_lossy(&kept).trim().to_owned())
            .unwrap_or_default()
    }

    /// Stops the helper. Dropping the tap does the same.
    pub fn stop(mut self) {
        self.shut_down();
    }

    fn shut_down(&mut self) {
        // The helper stops when its input closes, and cleans up after itself.
        if let Some(mut stdin) = self.stdin.take() {
            let _ = stdin.flush();
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        self.shut_down();
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use super::*;
    use crate::protocol::Format;

    /// A stand-in helper: a shell script that replays `stream`, then waits
    /// for its input to close like the real one.
    pub(crate) fn fake_helper(dir: &Path, stream: &[u8], then: &str) -> PathBuf {
        let data = dir.join("stream.bin");
        std::fs::write(&data, stream).unwrap();
        let script = dir.join("fake-audiotap");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\necho \"$@\" > '{}'\ncat '{}'\n{then}\n",
                dir.join("args.txt").display(),
                data.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    #[test]
    fn delivers_the_helpers_messages_and_stops_it() {
        let dir = tempfile::tempdir().unwrap();
        let messages = [
            Message::Format(Format {
                sample_rate: 8_000,
                channels: 1,
            }),
            Message::Audio(vec![0.5; 800]),
        ];
        let stream: Vec<u8> = messages.iter().flat_map(Message::encode).collect();
        // `cat` returns when fincast closes the helper's input.
        let helper = fake_helper(dir.path(), &stream, "echo oops >&2\ncat > /dev/null");
        let tap = Tap::start(&helper, 4242, false).unwrap();
        let wait = Duration::from_secs(10);
        for expected in messages {
            assert_eq!(
                tap.events().recv_timeout(wait).unwrap(),
                Event::Message(expected)
            );
        }
        // Still running: nothing more arrives.
        assert!(
            tap.events()
                .recv_timeout(Duration::from_millis(200))
                .is_err()
        );
        assert_eq!(tap.error_output(), "oops");
        let started = Instant::now();
        tap.stop();
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "stopped by closing its input"
        );
        let args = std::fs::read_to_string(dir.path().join("args.txt")).unwrap();
        assert_eq!(args.trim(), "--root-pid 4242");
    }

    #[test]
    fn a_helper_that_ends_or_talks_nonsense_closes_the_stream() {
        let dir = tempfile::tempdir().unwrap();
        let helper = fake_helper(dir.path(), b"", "exit 3");
        let tap = Tap::start(&helper, 1, true).unwrap();
        let wait = Duration::from_secs(10);
        assert_eq!(
            tap.events().recv_timeout(wait).unwrap(),
            Event::Closed(String::new())
        );
        let args = std::fs::read_to_string(dir.path().join("args.txt")).unwrap();
        assert_eq!(args.trim(), "--root-pid 1 --listen");

        let helper = fake_helper(dir.path(), b"hello world", "exit 0");
        let tap = Tap::start(&helper, 1, false).unwrap();
        let Event::Closed(reason) = tap.events().recv_timeout(wait).unwrap() else {
            panic!("expected the stream to close");
        };
        assert!(reason.contains("does not understand"), "{reason}");

        let error = Tap::start(Path::new("/nonexistent/helper"), 1, false).unwrap_err();
        assert!(
            error.to_string().contains("could not be started"),
            "{error}"
        );
    }
}
