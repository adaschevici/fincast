//! Plain text from the HTML that feeds put into descriptions.

/// The longest description kept, in characters.
pub const DESCRIPTION_LIMIT: usize = 4000;

/// How many line ends a tag stands for: one ends the line, two the paragraph.
fn breaks_after(tag: &str) -> usize {
    match tag {
        "br" | "li" | "tr" => 1,
        "p" | "div" | "ul" | "ol" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" => 2,
        _ => 0,
    }
}

/// `&amp;`, `&#39;`, `&#x27;` and the like; `None` for what is not known.
fn entity(name: &str) -> Option<char> {
    let named = match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "ndash" => '\u{2013}',
        "mdash" => '\u{2014}',
        "hellip" => '\u{2026}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "ldquo" => '\u{201c}',
        "rdquo" => '\u{201d}',
        _ => {
            let number = name.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse::<u32>().ok()?,
            };
            return char::from_u32(code).filter(|c| !c.is_control() || *c == '\n');
        }
    };
    Some(named)
}

/// Turns the HTML of a feed's description into plain text: tags go, their
/// paragraphs and line breaks stay, entities become characters, runs of
/// blanks become one. Text without any HTML comes out as it went in, apart
/// from the blanks. At most [`DESCRIPTION_LIMIT`] characters are kept.
pub fn plain_text(html: &str) -> String {
    let mut text = String::with_capacity(html.len());
    let mut rest = html;
    // Line ends asked for by tags since the last text: `</li><li>` is one
    // line end, not two.
    let mut gap = 0;
    while let Some(c) = rest.chars().next() {
        if c != '<' && gap > 0 {
            text.push_str(if gap > 1 { "\n\n" } else { "\n" });
            gap = 0;
        }
        match c {
            '<' => {
                // A tag only if it closes and looks like one; a lone `<` is text.
                let looks_like_tag = rest[1..]
                    .chars()
                    .next()
                    .is_some_and(|next| next.is_ascii_alphabetic() || next == '/' || next == '!');
                match rest.find('>').filter(|_| looks_like_tag) {
                    Some(end) => {
                        let inside = rest[1..end].trim_start_matches('/');
                        let name: String = inside
                            .chars()
                            .take_while(char::is_ascii_alphanumeric)
                            .collect::<String>()
                            .to_ascii_lowercase();
                        gap = gap.max(breaks_after(&name));
                        rest = &rest[end + 1..];
                    }
                    None => {
                        if gap > 0 {
                            text.push_str(if gap > 1 { "\n\n" } else { "\n" });
                            gap = 0;
                        }
                        text.push('<');
                        rest = &rest[1..];
                    }
                }
            }
            '&' => {
                let known = rest[1..]
                    .find(';')
                    .filter(|end| *end <= 10)
                    .and_then(|end| entity(&rest[1..=end]).map(|c| (c, end)));
                match known {
                    Some((c, end)) => {
                        text.push(c);
                        rest = &rest[end + 2..];
                    }
                    None => {
                        text.push('&');
                        rest = &rest[1..];
                    }
                }
            }
            c => {
                text.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }

    // One blank between words, at most one empty line between paragraphs.
    let mut tidy = String::with_capacity(text.len());
    let mut empty_lines = 0;
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            empty_lines += 1;
            continue;
        }
        if !tidy.is_empty() {
            tidy.push_str(if empty_lines > 0 { "\n\n" } else { "\n" });
        }
        empty_lines = 0;
        tidy.push_str(&line);
    }
    if tidy.chars().count() > DESCRIPTION_LIMIT {
        tidy = tidy.chars().take(DESCRIPTION_LIMIT - 1).collect();
        tidy.push('\u{2026}');
    }
    tidy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_go_and_paragraphs_stay() {
        assert_eq!(
            plain_text(
                "<p>We talk about <b>open water</b> &amp; pools.</p>\
                 <p>Second   paragraph with a <a href=\"https://example.org/x\">link</a>.<br/>Next line.</p>"
            ),
            "We talk about open water & pools.\n\nSecond paragraph with a link.\nNext line."
        );
        assert_eq!(
            plain_text("<ul><li>One</li><li>Two</li></ul>Three"),
            "One\nTwo\n\nThree"
        );
    }

    #[test]
    fn plain_text_stays_as_it_is() {
        assert_eq!(plain_text("Just words."), "Just words.");
        assert_eq!(plain_text("  a \n\n\n\n b  "), "a\n\nb");
        assert_eq!(
            plain_text("2 < 3 and 5 > 4 & so on"),
            "2 < 3 and 5 > 4 & so on"
        );
        assert_eq!(plain_text(""), "");
        assert_eq!(plain_text("<p></p>"), "");
    }

    #[test]
    fn entities_become_characters() {
        assert_eq!(
            plain_text("Tom&#39;s &quot;best&quot; &#x26; &nbsp;last &lt;b&gt;"),
            "Tom's \"best\" & last <b>"
        );
        // Unknown or broken ones are left as written.
        assert_eq!(plain_text("&unknown; &#xZZ; & &"), "&unknown; &#xZZ; & &");
        // A control character from a number does not get through.
        assert_eq!(plain_text("a&#27;b"), "a&#27;b");
    }

    #[test]
    fn long_descriptions_are_cut() {
        let long = "word ".repeat(2000);
        let text = plain_text(&long);
        assert_eq!(text.chars().count(), DESCRIPTION_LIMIT);
        assert!(text.ends_with('\u{2026}'));
    }
}
