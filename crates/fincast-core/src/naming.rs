//! Deterministic, ordered, FAT-safe names.
//!
//! Folders are `NN Collection Name`, files are `NNN - Title.mp3`. Names are
//! ASCII only, free of `<>:"/\|?*` and control characters, at most
//! [`MAX_NAME_LEN`] characters, and never end in a dot or space, so they are
//! valid on FAT32 and exFAT and sort the same everywhere.

/// Longest folder or file name fincast produces, extension included.
pub const MAX_NAME_LEN: usize = 80;

/// Narrowest file number: three digits keeps names stable as a feed grows.
pub const MIN_INDEX_WIDTH: usize = 3;

const FALLBACK_NAME: &str = "Untitled";
const EXTENSION: &str = ".mp3";

/// Transliterates to ASCII and removes everything a FAT filesystem rejects.
///
/// Returns an empty string when nothing usable is left.
pub fn sanitize(text: &str) -> String {
    let ascii = deunicode::deunicode_with_tofu(text, " ");
    let mut cleaned = String::with_capacity(ascii.len());
    for ch in ascii.chars() {
        let replacement = match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            ch if ch.is_ascii_graphic() => ch,
            _ => ' ',
        };
        // Collapse runs of whitespace as we go.
        if replacement == ' ' && (cleaned.is_empty() || cleaned.ends_with(' ')) {
            continue;
        }
        cleaned.push(replacement);
    }
    trim_edges(&cleaned).to_owned()
}

fn trim_edges(text: &str) -> &str {
    text.trim_matches(|ch| ch == ' ' || ch == '.')
}

fn truncate(text: &str, max_len: usize) -> &str {
    // `text` is ASCII after `sanitize`, so byte offsets are char boundaries.
    let cut = text.len().min(max_len);
    trim_edges(&text[..cut])
}

fn digits(number: u32) -> usize {
    number.max(1).ilog10() as usize + 1
}

/// Number width for a collection of `total` items.
pub fn index_width(total: u32) -> usize {
    digits(total).max(MIN_INDEX_WIDTH)
}

/// Folder name `NN Collection Name` for the `index`-th collection.
pub fn folder_name(index: u32, title: &str) -> String {
    let prefix = format!("{index:02} ");
    let cleaned = sanitize(title);
    let name = truncate(&cleaned, MAX_NAME_LEN.saturating_sub(prefix.len()));
    let name = if name.is_empty() { FALLBACK_NAME } else { name };
    format!("{prefix}{name}")
}

/// The number at the start of a folder created by [`folder_name`].
pub fn folder_index(folder: &str) -> Option<u32> {
    let (number, rest) = folder.split_once(' ')?;
    if rest.is_empty() || number.len() < 2 || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    number.parse().ok()
}

/// File name `NNN - Title.mp3`, or `NNN - Title (part 03 of 08).mp3` for a
/// chunk of a split item. `width` is the zero-padded width of `index`.
pub fn file_name(index: u32, width: usize, title: &str, part: Option<(u32, u32)>) -> String {
    let prefix = format!("{index:0width$} - ");
    let suffix = match part {
        Some((number, total)) => {
            let part_width = digits(total).max(2);
            format!(" (part {number:0part_width$} of {total:0part_width$})")
        }
        None => String::new(),
    };
    let budget = MAX_NAME_LEN.saturating_sub(prefix.len() + suffix.len() + EXTENSION.len());
    let cleaned = sanitize(title);
    let name = truncate(&cleaned, budget);
    let name = if name.is_empty() { FALLBACK_NAME } else { name };
    format!("{prefix}{name}{suffix}{EXTENSION}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_table() {
        let cases = [
            ("Plain title", "Plain title"),
            ("Café déjà vu — naïve", "Cafe deja vu -- naive"),
            ("Grüße aus Köln", "Grusse aus Koln"),
            ("AC/DC: Back <in> \"Black\"?", "AC DC Back in Black"),
            ("a\\b|c*d", "a b c d"),
            (
                "  spaced   out\ttabs\nnewlines  ",
                "spaced out tabs newlines",
            ),
            ("trailing dots...", "trailing dots"),
            ("...leading dots", "leading dots"),
            (". . .", ""),
            ("東京", "Dong Jing"),
            ("Привет", "Privet"),
            ("emoji 🎧 inside", "emoji headphones inside"),
            ("control\u{7}char", "control char"),
            ("", ""),
            ("???", ""),
        ];
        for (input, expected) in cases {
            assert_eq!(sanitize(input), expected, "{input:?}");
        }
    }

    #[test]
    fn output_is_always_fat_safe() {
        let nasty = [
            "normal",
            "<>:\"/\\|?*",
            "ends with dot.",
            "ends with space ",
            "Ünïcödé — everywhere… “quotes” ‘too’",
            "🎧🎧🎧",
            "a".repeat(300).as_str(),
            &"é.".repeat(200),
        ]
        .map(str::to_owned);
        for title in &nasty {
            for name in [
                folder_name(7, title),
                file_name(12, 3, title, None),
                file_name(12, 3, title, Some((3, 8))),
            ] {
                assert!(name.is_ascii(), "{name:?}");
                assert!(name.len() <= MAX_NAME_LEN, "{} chars: {name:?}", name.len());
                assert!(
                    !name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']),
                    "{name:?}"
                );
                assert!(!name.chars().any(|c| c.is_ascii_control()), "{name:?}");
                assert!(!name.ends_with(' ') && !name.ends_with('.'), "{name:?}");
                assert!(!name.contains("  "), "{name:?}");
            }
        }
    }

    #[test]
    fn file_names() {
        assert_eq!(
            file_name(1, 3, "Hello World", None),
            "001 - Hello World.mp3"
        );
        assert_eq!(
            file_name(42, 3, "Q&A: Part 2/3", None),
            "042 - Q&A Part 2 3.mp3"
        );
        assert_eq!(
            file_name(1234, 4, "Late episode", None),
            "1234 - Late episode.mp3"
        );
        assert_eq!(file_name(5, 3, "", None), "005 - Untitled.mp3");
        assert_eq!(
            file_name(5, 3, "Long talk", Some((3, 8))),
            "005 - Long talk (part 03 of 08).mp3"
        );
        assert_eq!(
            file_name(5, 3, "Very long talk", Some((7, 120))),
            "005 - Very long talk (part 007 of 120).mp3"
        );
    }

    #[test]
    fn long_titles_are_cut_but_keep_number_part_and_extension() {
        let title = "ab ".repeat(40);
        let name = file_name(9, 3, &title, Some((1, 2)));
        assert_eq!(name.len(), 79, "trailing space trimmed after the cut");
        assert!(name.starts_with("009 - ab ab"));
        assert!(name.ends_with("ab (part 01 of 02).mp3"));
    }

    #[test]
    fn names_sort_in_index_order() {
        let mut names: Vec<String> = (1..=120)
            .rev()
            .map(|i| file_name(i, index_width(120), "Episode", None))
            .collect();
        names.sort();
        let expected: Vec<String> = (1..=120)
            .map(|i| file_name(i, index_width(120), "Episode", None))
            .collect();
        assert_eq!(names, expected);
    }

    #[test]
    fn index_width_grows_with_the_collection() {
        assert_eq!(index_width(0), 3);
        assert_eq!(index_width(9), 3);
        assert_eq!(index_width(999), 3);
        assert_eq!(index_width(1000), 4);
    }

    #[test]
    fn folder_names_and_indexes() {
        assert_eq!(folder_name(1, "The Daily"), "01 The Daily");
        assert_eq!(
            folder_name(12, "Sträßchen: Ein Podcast"),
            "12 Strasschen Ein Podcast"
        );
        assert_eq!(folder_name(3, "///"), "03 Untitled");
        assert_eq!(folder_name(100, "Many"), "100 Many");
        assert_eq!(folder_index("01 The Daily"), Some(1));
        assert_eq!(folder_index("100 Many"), Some(100));
        assert_eq!(folder_index("The Daily"), None);
        assert_eq!(folder_index("1 Short"), None);
        assert_eq!(folder_index("01"), None);
        assert_eq!(folder_index("01 "), None);
    }
}
