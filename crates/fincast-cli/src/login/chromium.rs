//! Logging in with a Chromium-based browser (Chrome, Chromium, Brave, Edge):
//! a normal browser on a new, empty profile. Chromium encrypts its cookie
//! database, so the cookies are asked for over the browser's debugging pipe,
//! and only after you say you are logged in. The pipe is a private channel
//! between fincast and that one browser; no port is opened.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use anyhow::{Context, bail};
use command_fds::{CommandFdExt, FdMapping};
use serde_json::{Value, json};

use super::BrowserSession;
use super::cookies::Cookie;

const REPLY_TIMEOUT: Duration = Duration::from_secs(15);

pub struct ChromiumSession {
    child: Child,
    to_browser: std::io::PipeWriter,
    from_browser: Receiver<Vec<u8>>,
    next_id: u64,
}

pub fn start(
    program: &Path,
    profile: &Path,
    url: &str,
    extra_args: &[String],
) -> anyhow::Result<ChromiumSession> {
    let (browser_reads, to_browser) = std::io::pipe().context("could not create a pipe")?;
    let (from_browser, browser_writes) = std::io::pipe().context("could not create a pipe")?;

    let mut profile_arg = std::ffi::OsString::from("--user-data-dir=");
    profile_arg.push(profile);
    let mut command = Command::new(program);
    command
        .arg(profile_arg)
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        // The browser reads commands on descriptor 3 and answers on 4.
        .arg("--remote-debugging-pipe")
        .args(extra_args)
        .arg(url)
        .env_remove(fincast_ytdlp::COOKIES_ENV)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
        .fd_mappings(vec![
            FdMapping {
                parent_fd: browser_reads.into(),
                child_fd: 3,
            },
            FdMapping {
                parent_fd: browser_writes.into(),
                child_fd: 4,
            },
        ])
        .map_err(|err| anyhow::anyhow!("could not set up the browser's pipes: {err}"))?;
    let child = command
        .spawn()
        .with_context(|| format!("could not start {}", program.display()))?;
    // Let go of the browser's ends of the pipes, so a closed browser is noticed.
    drop(command);

    // Messages are JSON texts that end with a zero byte.
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(from_browser);
        loop {
            let mut message = Vec::new();
            match reader.read_until(0, &mut message) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if message.last() == Some(&0) {
                        message.pop();
                    }
                    if sender.send(message).is_err() {
                        break;
                    }
                }
            }
        }
    });

    Ok(ChromiumSession {
        child,
        to_browser,
        from_browser: receiver,
        next_id: 0,
    })
}

impl ChromiumSession {
    fn call(&mut self, method: &str) -> anyhow::Result<Value> {
        self.next_id += 1;
        let id = self.next_id;
        let mut request = json!({ "id": id, "method": method })
            .to_string()
            .into_bytes();
        request.push(0);
        self.to_browser
            .write_all(&request)
            .and_then(|()| self.to_browser.flush())
            .context("the browser window was closed")?;
        loop {
            let message = self.from_browser.recv_timeout(REPLY_TIMEOUT).map_err(|_| {
                anyhow::anyhow!("the browser did not answer (was its window closed?)")
            })?;
            let Ok(message) = serde_json::from_slice::<Value>(&message) else {
                continue;
            };
            if message["id"].as_u64() != Some(id) {
                // An event, or the answer to an earlier call.
                continue;
            }
            if let Some(error) = message.get("error") {
                bail!("the browser refused {method}: {error}");
            }
            return Ok(message["result"].clone());
        }
    }
}

fn parse_cookies(result: &Value) -> Vec<Cookie> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    result["cookies"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        // Partitioned cookies belong to an embedding site, not to this login.
        .filter(|cookie| cookie.get("partitionKey").is_none_or(Value::is_null))
        .map(|cookie| {
            let session = cookie["session"].as_bool().unwrap_or(false);
            let expires = cookie["expires"].as_f64().unwrap_or(0.0);
            Cookie {
                domain: text(&cookie["domain"]),
                path: text(&cookie["path"]),
                name: text(&cookie["name"]),
                value: text(&cookie["value"]),
                secure: cookie["secure"].as_bool().unwrap_or(false),
                http_only: cookie["httpOnly"].as_bool().unwrap_or(false),
                // Truncation is fine: whole seconds, far inside i64.
                #[allow(clippy::cast_possible_truncation)]
                expires: if session || expires <= 0.0 {
                    0
                } else {
                    expires as i64
                },
            }
        })
        .collect()
}

impl BrowserSession for ChromiumSession {
    fn cookies(&mut self) -> anyhow::Result<Vec<Cookie>> {
        let result = self.call("Storage.getCookies")?;
        Ok(parse_cookies(&result))
    }

    fn settles_slowly(&self) -> bool {
        false
    }

    fn close(mut self: Box<Self>) {
        let _ = self.call("Browser.close");
        super::terminate(&mut self.child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_browsers_answer() {
        let result = json!({ "cookies": [
            { "name": "SAPISID", "value": "abc", "domain": ".youtube.com", "path": "/",
              "expires": 1_900_000_000.5, "httpOnly": false, "secure": true, "session": false },
            { "name": "YSC", "value": "s", "domain": ".youtube.com", "path": "/",
              "expires": -1, "httpOnly": true, "secure": true, "session": true },
            { "name": "embedded", "value": "x", "domain": ".youtube.com", "path": "/",
              "expires": 1_900_000_000, "httpOnly": true, "secure": true, "session": false,
              "partitionKey": { "topLevelSite": "https://example.org", "hasCrossSiteAncestor": true } },
        ]});
        let cookies = parse_cookies(&result);
        assert_eq!(cookies.len(), 2, "{cookies:?}");
        assert_eq!(cookies[0].name, "SAPISID");
        assert_eq!(cookies[0].expires, 1_900_000_000);
        assert!(cookies[0].secure && !cookies[0].http_only);
        assert_eq!(cookies[1].expires, 0, "session cookie");
        assert_eq!(parse_cookies(&json!({})), Vec::new());
    }
}
