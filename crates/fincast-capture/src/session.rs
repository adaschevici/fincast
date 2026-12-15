//! Which page a Firefox profile is showing, read from the profile's own
//! session file.
//!
//! Firefox keeps the open tabs and their history in
//! `sessionstore-backups/recovery.jsonlz4` inside the profile, so that it can
//! bring them back after a crash. fincast reads that file in the profile it
//! made for a recording, to learn the address and title of the video that is
//! playing. Nothing is asked of the browser or the page for this, and no
//! other profile is ever looked at.
//!
//! The file is JSON, compressed as one LZ4 block behind a small header
//! (`mozLz40\0`, then the uncompressed size as four little-endian bytes).
//! Firefox writes it some seconds after a change, not at once: see
//! [`WRITE_LAG`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

/// Where the file is, inside a profile.
pub const FILE: &str = "sessionstore-backups/recovery.jsonlz4";

/// How long after a page change the file shows it, at the latest.
///
/// Measured with Firefox 162: a tab reports changes to its history on a
/// 15 second timer that starts with the first change, and the file is
/// written about 2 seconds later when
/// `browser.sessionstore.interval` is 2000 (see [`PREFS`]). One more second
/// for the write itself and for noticing it.
pub const WRITE_LAG: Duration = Duration::from_secs(18);

/// Preferences for the recording profile: write the session file soon after
/// a change, also while nobody touches the computer (by default Firefox
/// waits up to an hour then).
pub const PREFS: &str = r#"user_pref("browser.sessionstore.interval", 2000);
user_pref("browser.sessionstore.interval.idle", 2000);
"#;

const MAGIC: &[u8] = b"mozLz40\0";
/// Session files are a few kilobytes to a few megabytes.
const LARGEST_FILE: u64 = 32 * 1024 * 1024;
const LARGEST_JSON: usize = 256 * 1024 * 1024;

/// A page in a tab's history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// Its address.
    pub url: String,
    /// Its title, as the tab shows it. Empty when the page has none yet.
    pub title: String,
}

/// What a tab is showing, and what it showed before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    /// The page in front.
    pub current: Page,
    /// Every page in the tab's history, oldest first, including `current`.
    pub history: Vec<Page>,
}

#[derive(Deserialize)]
struct RawSession {
    #[serde(default)]
    windows: Vec<RawWindow>,
}

#[derive(Deserialize)]
struct RawWindow {
    #[serde(default)]
    tabs: Vec<RawTab>,
    /// Counted from 1.
    #[serde(default)]
    selected: usize,
}

#[derive(Deserialize)]
struct RawTab {
    #[serde(default)]
    entries: Vec<RawEntry>,
    /// Counted from 1.
    #[serde(default)]
    index: usize,
}

#[derive(Deserialize)]
struct RawEntry {
    #[serde(default)]
    url: String,
    #[serde(default)]
    title: Option<String>,
}

/// Undoes Firefox's `mozLz40` packing. `None` when `bytes` is not such a
/// file or is damaged (Firefox may be in the middle of replacing it).
pub fn unpack(bytes: &[u8]) -> Option<Vec<u8>> {
    let rest = bytes.strip_prefix(MAGIC)?;
    let (size, block) = rest.split_first_chunk::<4>()?;
    let size = u32::from_le_bytes(*size) as usize;
    if size > LARGEST_JSON {
        return None;
    }
    let out = lz4_block(block, size)?;
    (out.len() == size).then_some(out)
}

/// Decodes one LZ4 block of at most `limit` bytes.
fn lz4_block(mut src: &[u8], limit: usize) -> Option<Vec<u8>> {
    fn length(src: &mut &[u8], nibble: u8) -> Option<usize> {
        let mut length = usize::from(nibble);
        if nibble == 15 {
            loop {
                let (byte, rest) = src.split_first()?;
                *src = rest;
                length = length.checked_add(usize::from(*byte))?;
                if *byte != 255 {
                    break;
                }
            }
        }
        Some(length)
    }

    let mut out: Vec<u8> = Vec::with_capacity(limit.min(1 << 20));
    while let Some((token, rest)) = src.split_first() {
        src = rest;
        let literals = length(&mut src, token >> 4)?;
        if literals > src.len() || out.len() + literals > limit {
            return None;
        }
        let (copy, rest) = src.split_at(literals);
        out.extend_from_slice(copy);
        src = rest;
        if src.is_empty() {
            // The last sequence is literals only.
            break;
        }
        let (offset, rest) = src.split_first_chunk::<2>()?;
        src = rest;
        let offset = usize::from(u16::from_le_bytes(*offset));
        let matched = length(&mut src, token & 15)?.checked_add(4)?;
        if offset == 0 || offset > out.len() || out.len() + matched > limit {
            return None;
        }
        // The copy may overlap what it writes, so it goes byte by byte.
        let start = out.len() - offset;
        for index in start..start + matched {
            let byte = *out.get(index)?;
            out.push(byte);
        }
    }
    Some(out)
}

fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = authority.rsplit('@').next().unwrap_or(authority);
    host.split(':').next().unwrap_or(host)
}

fn on_site(url: &str, site: &str) -> bool {
    let host = host_of(url).to_ascii_lowercase();
    let site = site.to_ascii_lowercase();
    host == site || host.ends_with(&format!(".{site}"))
}

/// The tab that is on `site` (a host such as `youtube.com`, subdomains
/// included), from the unpacked session JSON. The tab in front wins when
/// several are; when none is, the tab in front of the first window.
pub fn tab_on_site(json: &[u8], site: &str) -> Option<Tab> {
    let session: RawSession = serde_json::from_slice(json).ok()?;
    let mut fallback = None;
    let mut found = None;
    for window in &session.windows {
        for (position, raw) in window.tabs.iter().enumerate() {
            let history: Vec<Page> = raw
                .entries
                .iter()
                .map(|entry| Page {
                    url: entry.url.clone(),
                    title: entry.title.clone().unwrap_or_default(),
                })
                .collect();
            let Some(current) = raw
                .index
                .checked_sub(1)
                .and_then(|index| history.get(index))
                .or(history.last())
                .cloned()
            else {
                continue;
            };
            let in_front = position + 1 == window.selected;
            let matches = on_site(&current.url, site);
            let tab = Tab { current, history };
            if matches && (in_front || found.is_none()) {
                let done = in_front;
                found = Some(tab);
                if done {
                    return found;
                }
            } else if in_front && fallback.is_none() {
                fallback = Some(tab);
            }
        }
    }
    found.or(fallback)
}

/// The session file of `profile`.
pub fn file_in(profile: &Path) -> PathBuf {
    profile.join(FILE)
}

/// Reads the session file of `profile` and returns the tab on `site`.
/// `None` when there is no readable file (yet).
pub fn read(profile: &Path, site: &str) -> Option<Tab> {
    let path = file_in(profile);
    let size = std::fs::metadata(&path).ok()?.len();
    if size > LARGEST_FILE {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    tab_on_site(&unpack(&bytes)?, site)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Packs `json` the way Firefox does, without compressing: one sequence
    /// of literals.
    pub(crate) fn pack(json: &[u8]) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&(json.len() as u32).to_le_bytes());
        let mut rest = json.len();
        if rest >= 15 {
            out.push(0xF0);
            rest -= 15;
            while rest >= 255 {
                out.push(255);
                rest -= 255;
            }
            out.push(rest as u8);
        } else {
            out.push((rest as u8) << 4);
        }
        out.extend_from_slice(json);
        out
    }

    #[test]
    fn unpacks_literals_and_overlapping_matches() {
        // "abcabcabcabcX": 3 literals, a match of 9 at offset 3, 1 literal.
        let block = [0x35, b'a', b'b', b'c', 3, 0, 0x10, b'X'];
        assert_eq!(
            lz4_block(&block, 13).as_deref(),
            Some(&b"abcabcabcabcX"[..])
        );
        let mut file = MAGIC.to_vec();
        file.extend_from_slice(&13u32.to_le_bytes());
        file.extend_from_slice(&block);
        assert_eq!(unpack(&file).as_deref(), Some(&b"abcabcabcabcX"[..]));
    }

    #[test]
    fn damaged_files_are_refused_not_trusted() {
        assert_eq!(unpack(b""), None);
        assert_eq!(unpack(b"mozLz40\0"), None);
        assert_eq!(unpack(b"{\"windows\":[]}"), None);
        // A match that points before the start of the output.
        let mut file = MAGIC.to_vec();
        file.extend_from_slice(&8u32.to_le_bytes());
        file.extend_from_slice(&[0x10, b'a', 9, 0]);
        assert_eq!(unpack(&file), None);
        // More output than the header announced.
        let mut file = MAGIC.to_vec();
        file.extend_from_slice(&2u32.to_le_bytes());
        file.extend_from_slice(&[0x30, b'a', b'b', b'c']);
        assert_eq!(unpack(&file), None);
        // Less output than announced, and a size no session file has.
        let mut file = MAGIC.to_vec();
        file.extend_from_slice(&9u32.to_le_bytes());
        file.extend_from_slice(&[0x30, b'a', b'b', b'c']);
        assert_eq!(unpack(&file), None);
        let mut file = MAGIC.to_vec();
        file.extend_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(unpack(&file), None);
        // Cut off in the middle of a length.
        assert_eq!(lz4_block(&[0xF0, 255], 1000), None);
    }

    #[test]
    fn packing_for_tests_round_trips() {
        for size in [0usize, 1, 14, 15, 16, 269, 270, 271, 5000] {
            let json: Vec<u8> = (0..size).map(|index| (index % 251) as u8).collect();
            assert_eq!(unpack(&pack(&json)), Some(json), "{size}");
        }
    }

    const TWO_TABS: &str = r#"{"windows":[{"selected":2,"tabs":[
        {"index":2,"entries":[
            {"url":"https://www.youtube.com/","title":"YouTube"},
            {"url":"https://www.youtube.com/watch?v=aaaaaaaaaa1&list=RDaaaaaaaaaa1","title":"First song - YouTube"}]},
        {"index":1,"entries":[{"url":"about:preferences","title":"Settings"}]}]}]}"#;

    #[test]
    fn finds_the_tab_on_the_site_even_behind_another_tab() {
        let tab = tab_on_site(TWO_TABS.as_bytes(), "youtube.com").unwrap();
        assert_eq!(
            tab.current,
            Page {
                url: "https://www.youtube.com/watch?v=aaaaaaaaaa1&list=RDaaaaaaaaaa1".into(),
                title: "First song - YouTube".into(),
            }
        );
        assert_eq!(tab.history.len(), 2);
        // No tab on the site: the one in front.
        let tab = tab_on_site(TWO_TABS.as_bytes(), "linkedin.com").unwrap();
        assert_eq!(tab.current.url, "about:preferences");
        // A look-alike host is not the site.
        assert!(!on_site("https://notyoutube.com/watch", "youtube.com"));
        assert!(!on_site(
            "https://youtube.com.example.net/watch",
            "youtube.com"
        ));
        assert!(on_site("https://music.youtube.com/watch", "youtube.com"));
        assert!(on_site("HTTPS://YouTube.com:443/watch", "youtube.com"));
    }

    #[test]
    fn an_index_past_the_history_falls_back_to_the_last_page() {
        let json = r#"{"windows":[{"selected":1,"tabs":[{"index":7,"entries":[
            {"url":"https://www.youtube.com/watch?v=a","title":null},
            {"url":"https://www.youtube.com/watch?v=b"}]}]}]}"#;
        let tab = tab_on_site(json.as_bytes(), "youtube.com").unwrap();
        assert_eq!(tab.current.url, "https://www.youtube.com/watch?v=b");
        assert_eq!(tab.current.title, "");
        assert_eq!(tab_on_site(b"{}", "youtube.com"), None);
        assert_eq!(tab_on_site(b"not json", "youtube.com"), None);
        assert_eq!(
            tab_on_site(br#"{"windows":[{"tabs":[{"entries":[]}]}]}"#, "x"),
            None
        );
    }

    /// A file written by Firefox 162 while a test page moved from "song" to
    /// "song" with `history.pushState`, as a video site does. It is kept as
    /// hexadecimal text, so that a patch can carry it.
    #[test]
    fn reads_a_file_that_firefox_wrote() {
        let hex: Vec<u8> = include_str!("../tests/fixtures/firefox-162-recovery.jsonlz4.hex")
            .bytes()
            .filter(u8::is_ascii_hexdigit)
            .collect();
        let (pairs, _) = hex.as_chunks::<2>();
        let digit = |byte: u8| (byte as char).to_digit(16).unwrap() as u8;
        let bytes: Vec<u8> = pairs
            .iter()
            .map(|pair| digit(pair[0]) << 4 | digit(pair[1]))
            .collect();
        let bytes = bytes.as_slice();
        let json = unpack(bytes).expect("a real file unpacks");
        let tab = tab_on_site(&json, "127.0.0.1").expect("it has a tab");
        assert_eq!(
            tab.current.url,
            "http://127.0.0.1:8123/watch?v=vid5&list=RDmix&index=5"
        );
        assert_eq!(
            tab.current.title,
            "(2) Song number 5 \u{2013} Artist - YouTube"
        );
        assert_eq!(tab.history.len(), 6);
        assert_eq!(tab.history[0].title, "Start page - YouTube");

        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path(), "127.0.0.1"), None, "no file yet");
        std::fs::create_dir_all(dir.path().join("sessionstore-backups")).unwrap();
        std::fs::write(file_in(dir.path()), bytes).unwrap();
        assert_eq!(read(dir.path(), "127.0.0.1"), Some(tab));
    }
}
