//! `fincast convert --pick`: choose episodes from a list in the terminal.
//!
//! The list is grouped by show; under it the description of the episode the
//! cursor is on. [`Picker`] is the list itself, without a terminal: what a
//! key does and what the screen shows. [`choose`] puts it on the terminal.

use std::io::{IsTerminal, Write};

use anyhow::{Context, bail};
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::style::{Attribute, SetAttribute};
use crossterm::{cursor, event, queue, terminal};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Picks without a terminal: `all`, `none`, or the numbers of the episodes
/// in the order the list shows them (`1,3,4`). For scripts and tests.
const CHOICE_VARIABLE: &str = "FINCAST_PICK";

/// One episode in the list.
#[derive(Debug, Clone, Default)]
pub struct Episode {
    pub title: String,
    /// `YYYY-MM-DD`.
    pub date: Option<String>,
    pub seconds: Option<f64>,
    pub description: Option<String>,
}

/// A show and its episodes, in the order they are listed.
#[derive(Debug, Clone, Default)]
pub struct Group {
    pub title: String,
    pub episodes: Vec<Episode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Show(usize),
    Episode(usize, usize),
}

/// What a key press means to the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    PageUp,
    PageDown,
    First,
    Last,
    /// Pick or unpick the episode, or the whole show on its heading.
    Toggle,
    All,
    Nothing,
    Confirm,
    Cancel,
}

/// How a line of the screen is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Plain,
    Bold,
    Dim,
    /// The line the cursor is on.
    Cursor,
}

/// One line of the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub style: Style,
}

fn line(text: impl Into<String>, style: Style) -> Line {
    Line {
        text: text.into(),
        style,
    }
}

/// `h:mm:ss` or `m:ss`.
fn length(seconds: f64) -> String {
    crate::plan::format_duration(seconds)
}

/// Cuts `text` to `width` columns, with an ellipsis when something is lost.
fn fit(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > width {
            break;
        }
        out.push(c);
        used += w;
    }
    if width > 0 {
        out.push('\u{2026}');
    }
    out
}

/// Breaks `text` into lines of at most `width` columns, at blanks where it
/// can. Paragraphs stay apart by one empty line.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(8);
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        if paragraph.trim().is_empty() {
            if lines.last().is_some_and(|last: &String| !last.is_empty()) {
                lines.push(String::new());
            }
            continue;
        }
        let mut current = String::new();
        for word in paragraph.split_whitespace() {
            let mut word = word.to_owned();
            // A word longer than a line (a link) is cut into pieces.
            while word.width() > width {
                if !current.is_empty() {
                    lines.push(std::mem::take(&mut current));
                }
                let mut piece = String::new();
                let mut used = 0;
                for c in word.chars() {
                    let w = c.width().unwrap_or(0);
                    if used + w > width {
                        break;
                    }
                    piece.push(c);
                    used += w;
                }
                word = word[piece.len()..].to_owned();
                lines.push(piece);
            }
            if current.is_empty() {
                current = word;
            } else if current.width() + 1 + word.width() <= width {
                current.push(' ');
                current.push_str(&word);
            } else {
                lines.push(std::mem::replace(&mut current, word));
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

/// The list: what is picked, where the cursor is, what the screen shows.
pub struct Picker {
    groups: Vec<Group>,
    picked: Vec<Vec<bool>>,
    rows: Vec<Row>,
    cursor: usize,
    /// The first row on the screen.
    top: usize,
}

impl Picker {
    pub fn new(groups: Vec<Group>) -> Picker {
        let mut rows = Vec::new();
        for (g, group) in groups.iter().enumerate() {
            rows.push(Row::Show(g));
            rows.extend((0..group.episodes.len()).map(|e| Row::Episode(g, e)));
        }
        let picked = groups
            .iter()
            .map(|group| vec![false; group.episodes.len()])
            .collect();
        // Start on the first episode, not on its show's heading.
        let cursor = usize::from(rows.len() > 1);
        Picker {
            groups,
            picked,
            rows,
            cursor,
            top: 0,
        }
    }

    /// What is picked: for every group, for every episode.
    pub fn picked(&self) -> &[Vec<bool>] {
        &self.picked
    }

    fn count(&self) -> (usize, usize, f64) {
        let mut picked = 0;
        let mut seconds = 0.0;
        let mut all = 0;
        for (group, marks) in self.groups.iter().zip(&self.picked) {
            for (episode, mark) in group.episodes.iter().zip(marks) {
                all += 1;
                if *mark {
                    picked += 1;
                    seconds += episode.seconds.unwrap_or(0.0);
                }
            }
        }
        (picked, all, seconds)
    }

    /// Picks by the test and script variable's value.
    pub fn pick_by_text(&mut self, text: &str) -> anyhow::Result<()> {
        match text.trim() {
            "all" => self.set_all(true),
            "none" | "" => self.set_all(false),
            numbers => {
                let rows: Vec<(usize, usize)> = self
                    .rows
                    .iter()
                    .filter_map(|row| match row {
                        Row::Episode(g, e) => Some((*g, *e)),
                        Row::Show(_) => None,
                    })
                    .collect();
                self.set_all(false);
                for number in numbers.split(',') {
                    let index = number
                        .trim()
                        .parse::<usize>()
                        .ok()
                        .filter(|n| (1..=rows.len()).contains(n))
                        .with_context(|| {
                            format!(
                                "{CHOICE_VARIABLE}: `{}` is not a number from 1 to {}, `all` or `none`",
                                number.trim(),
                                rows.len()
                            )
                        })?;
                    let (g, e) = rows[index - 1];
                    self.picked[g][e] = true;
                }
            }
        }
        Ok(())
    }

    fn set_all(&mut self, on: bool) {
        for marks in &mut self.picked {
            marks.fill(on);
        }
    }

    /// Does what the key asks. `Some(true)`: go on with what is picked;
    /// `Some(false)`: leave without doing anything. `page` is the number of
    /// list lines on the screen.
    pub fn press(&mut self, key: Key, page: usize) -> Option<bool> {
        let last = self.rows.len().saturating_sub(1);
        let page = page.max(1);
        match key {
            Key::Up => self.cursor = self.cursor.saturating_sub(1),
            Key::Down => self.cursor = (self.cursor + 1).min(last),
            Key::PageUp => self.cursor = self.cursor.saturating_sub(page),
            Key::PageDown => self.cursor = (self.cursor + page).min(last),
            Key::First => self.cursor = 0,
            Key::Last => self.cursor = last,
            Key::Toggle => match self.rows.get(self.cursor) {
                Some(Row::Episode(g, e)) => {
                    self.picked[*g][*e] = !self.picked[*g][*e];
                    // On to the next line, as checklists do.
                    self.cursor = (self.cursor + 1).min(last);
                }
                Some(Row::Show(g)) => {
                    let all = self.picked[*g].iter().all(|mark| *mark);
                    self.picked[*g].fill(!all);
                }
                None => {}
            },
            Key::All => self.set_all(true),
            Key::Nothing => self.set_all(false),
            Key::Confirm => return Some(true),
            Key::Cancel => return Some(false),
        }
        None
    }

    /// How the screen splits: (list lines, lines for the description). A
    /// short list leaves its room to the description.
    fn split(&self, height: usize) -> (usize, usize) {
        // Heading, rule, foot.
        let free = height.saturating_sub(3);
        let detail = (free / 2).clamp(3, 12).min(free.saturating_sub(1));
        let list = free.saturating_sub(detail).clamp(1, self.rows.len().max(1));
        (list, free.saturating_sub(list))
    }

    /// The number of list lines on a screen of this height.
    pub fn page(&self, height: usize) -> usize {
        self.split(height).0
    }

    fn row_line(&self, row: Row, width: usize, on_cursor: bool) -> Line {
        match row {
            Row::Show(g) => {
                let picked = self.picked[g].iter().filter(|mark| **mark).count();
                let text = format!(
                    "{} ({picked} of {} picked)",
                    self.groups[g].title,
                    self.groups[g].episodes.len()
                );
                let style = if on_cursor {
                    Style::Cursor
                } else {
                    Style::Bold
                };
                line(fit(&text, width), style)
            }
            Row::Episode(g, e) => {
                let episode = &self.groups[g].episodes[e];
                let mark = if self.picked[g][e] { "[x]" } else { "[ ]" };
                let date = episode.date.as_deref().unwrap_or("          ");
                let time = episode.seconds.map(length).unwrap_or_default();
                let text = format!("  {mark} {date} {time:>8}  {}", episode.title);
                let style = if on_cursor {
                    Style::Cursor
                } else {
                    Style::Plain
                };
                line(fit(&text, width), style)
            }
        }
    }

    fn detail(&self, width: usize, lines: usize) -> Vec<Line> {
        let mut out = Vec::new();
        match self.rows.get(self.cursor) {
            Some(Row::Episode(g, e)) => {
                let episode = &self.groups[*g].episodes[*e];
                out.push(line(fit(&episode.title, width), Style::Bold));
                let text = episode
                    .description
                    .as_deref()
                    .unwrap_or("The feed gives no description for this episode.");
                let mut wrapped = wrap(text, width);
                let room = lines.saturating_sub(1);
                if wrapped.len() > room {
                    wrapped.truncate(room);
                    while wrapped.len() > 1 && wrapped.last().is_some_and(String::is_empty) {
                        wrapped.pop();
                    }
                    if let Some(last) = wrapped.last_mut() {
                        *last = fit(&format!("{last} \u{2026}"), width);
                    }
                }
                out.extend(wrapped.into_iter().map(|text| line(text, Style::Plain)));
            }
            Some(Row::Show(g)) => {
                out.push(line(fit(&self.groups[*g].title, width), Style::Bold));
                out.push(line(
                    fit("Space picks or unpicks every episode of this show.", width),
                    Style::Plain,
                ));
            }
            None => {}
        }
        out.truncate(lines);
        out.resize(lines, line("", Style::Plain));
        out
    }

    /// The whole screen: heading, list, rule, description, keys.
    pub fn screen(&mut self, width: usize, height: usize) -> Vec<Line> {
        let width = width.max(20);
        let (list, detail) = self.split(height);
        // Keep the cursor on the screen, with its show's heading if it fits.
        if self.cursor < self.top {
            self.top = self.cursor;
        }
        if self.cursor >= self.top + list {
            self.top = self.cursor + 1 - list;
        }
        if self.top > 0
            && self.cursor == self.top
            && matches!(self.rows.get(self.cursor), Some(Row::Episode(_, 0)))
        {
            self.top -= 1;
        }

        let (picked, all, seconds) = self.count();
        let mut heading = format!("Pick episodes: {picked} of {all} picked");
        if picked > 0 && seconds > 0.0 {
            heading.push_str(&format!(", {} to listen to", length(seconds)));
        }
        let mut lines = vec![line(fit(&heading, width), Style::Bold)];
        for index in self.top..self.top + list {
            match self.rows.get(index) {
                Some(row) => lines.push(self.row_line(*row, width, index == self.cursor)),
                None => lines.push(line("", Style::Plain)),
            }
        }
        lines.push(line("\u{2500}".repeat(width), Style::Dim));
        lines.extend(self.detail(width, detail));
        lines.push(line(
            fit(
                "Up/Down move   Space pick   a all   n none   Enter download   q cancel",
                width,
            ),
            Style::Dim,
        ));
        lines.truncate(height.max(1));
        lines
    }
}

/// The terminal while the list is on it; puts it back when dropped.
struct Screen;

impl Screen {
    fn enter(out: &mut impl Write) -> anyhow::Result<Screen> {
        terminal::enable_raw_mode().context("could not switch the terminal to key-by-key input")?;
        let screen = Screen;
        queue!(out, terminal::EnterAlternateScreen, cursor::Hide)?;
        out.flush()?;
        Ok(screen)
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        let mut out = std::io::stdout();
        let _ = queue!(out, cursor::Show, terminal::LeaveAlternateScreen);
        let _ = out.flush();
        let _ = terminal::disable_raw_mode();
    }
}

fn draw(out: &mut impl Write, lines: &[Line]) -> anyhow::Result<()> {
    queue!(
        out,
        cursor::MoveTo(0, 0),
        terminal::Clear(terminal::ClearType::All)
    )?;
    for (index, line) in lines.iter().enumerate() {
        queue!(out, cursor::MoveTo(0, index as u16))?;
        let attribute = match line.style {
            Style::Plain => None,
            Style::Bold => Some(Attribute::Bold),
            Style::Dim => Some(Attribute::Dim),
            Style::Cursor => Some(Attribute::Reverse),
        };
        if let Some(attribute) = attribute {
            queue!(out, SetAttribute(attribute))?;
        }
        write!(out, "{}", line.text)?;
        if attribute.is_some() {
            queue!(out, SetAttribute(Attribute::Reset))?;
        }
    }
    out.flush()?;
    Ok(())
}

fn key_of(code: KeyCode, modifiers: KeyModifiers) -> Option<Key> {
    if modifiers.contains(KeyModifiers::CONTROL) {
        return matches!(code, KeyCode::Char('c' | 'd')).then_some(Key::Cancel);
    }
    Some(match code {
        KeyCode::Up | KeyCode::Char('k') => Key::Up,
        KeyCode::Down | KeyCode::Char('j') => Key::Down,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::Home | KeyCode::Char('g') => Key::First,
        KeyCode::End | KeyCode::Char('G') => Key::Last,
        KeyCode::Char(' ' | 'x') => Key::Toggle,
        KeyCode::Char('a') => Key::All,
        KeyCode::Char('n') => Key::Nothing,
        KeyCode::Enter => Key::Confirm,
        KeyCode::Esc | KeyCode::Char('q') => Key::Cancel,
        _ => return None,
    })
}

/// Whether a list can be shown at all: on a terminal, or with the picks
/// given in `FINCAST_PICK`. Asked before anything is looked up, so that
/// nobody waits for a list that cannot appear.
pub fn ready() -> anyhow::Result<()> {
    if std::env::var_os(CHOICE_VARIABLE).is_some()
        || (std::io::stdin().is_terminal() && std::io::stdout().is_terminal())
    {
        return Ok(());
    }
    bail!(
        "--pick shows its list in a terminal, and this is not one. Without a terminal, set \
         {CHOICE_VARIABLE} to `all`, `none` or the numbers of the episodes (1,3,4)."
    )
}

/// Shows the list and lets the user pick. `None`: the user left without
/// picking. Otherwise, for every group, which of its episodes are picked.
pub fn choose(groups: Vec<Group>) -> anyhow::Result<Option<Vec<Vec<bool>>>> {
    let mut picker = Picker::new(groups);
    if let Ok(choice) = std::env::var(CHOICE_VARIABLE) {
        picker.pick_by_text(&choice)?;
        return Ok(Some(picker.picked().to_vec()));
    }
    ready()?;
    let mut out = std::io::stdout();
    let screen = Screen::enter(&mut out)?;
    let result = loop {
        let (width, height) = terminal::size().unwrap_or((80, 24));
        let lines = picker.screen(usize::from(width), usize::from(height));
        draw(&mut out, &lines)?;
        match event::read().context("could not read the keyboard")? {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                let Some(key) = key_of(key.code, key.modifiers) else {
                    continue;
                };
                if let Some(go_on) = picker.press(key, picker.page(usize::from(height))) {
                    break go_on;
                }
            }
            _ => {}
        }
    };
    drop(screen);
    Ok(result.then(|| picker.picked().to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn episode(title: &str, minutes: u32, description: Option<&str>) -> Episode {
        Episode {
            title: title.to_owned(),
            date: Some("2026-12-14".to_owned()),
            seconds: Some(f64::from(minutes) * 60.0),
            description: description.map(str::to_owned),
        }
    }

    fn two_shows() -> Vec<Group> {
        vec![
            Group {
                title: "Morning Laps".to_owned(),
                episodes: vec![
                    episode(
                        "Open water",
                        42,
                        Some("We talk about open water and pools.\n\nSecond paragraph."),
                    ),
                    episode("Turns", 30, None),
                ],
            },
            Group {
                title: "A Quiet Hour".to_owned(),
                episodes: vec![episode("Breathing", 60, Some("One long calm hour."))],
            },
        ]
    }

    fn texts(lines: &[Line]) -> Vec<&str> {
        lines.iter().map(|line| line.text.as_str()).collect()
    }

    #[test]
    fn the_screen_shows_shows_episodes_and_the_description_under_the_cursor() {
        let mut picker = Picker::new(two_shows());
        let screen = picker.screen(60, 14);
        assert_eq!(screen.len(), 14);
        let text = texts(&screen);
        assert_eq!(text[0], "Pick episodes: 0 of 3 picked");
        assert_eq!(text[1], "Morning Laps (0 of 2 picked)");
        assert_eq!(text[2], "  [ ] 2026-12-14    42:00  Open water");
        assert_eq!(text[3], "  [ ] 2026-12-14    30:00  Turns");
        assert_eq!(text[4], "A Quiet Hour (0 of 1 picked)");
        assert_eq!(text[5], "  [ ] 2026-12-14  1:00:00  Breathing");
        // The cursor starts on the first episode; its description is below.
        assert_eq!(screen[2].style, Style::Cursor);
        let rule = text
            .iter()
            .position(|line| line.starts_with('\u{2500}'))
            .unwrap();
        assert_eq!(text[rule + 1], "Open water");
        assert_eq!(text[rule + 2], "We talk about open water and pools.");
        assert_eq!(text[rule + 3], "");
        assert_eq!(text[rule + 4], "Second paragraph.");
        assert!(text[13].starts_with("Up/Down move"));

        // An episode without one says so; a show's heading explains Space.
        picker.press(Key::Down, 5);
        let screen = picker.screen(60, 14);
        assert!(texts(&screen).contains(&"The feed gives no description for this episode."));
        picker.press(Key::First, 5);
        let screen = picker.screen(60, 14);
        assert!(texts(&screen).contains(&"Space picks or unpicks every episode of this show."));
    }

    #[test]
    fn keys_pick_episodes_and_whole_shows() {
        let mut picker = Picker::new(two_shows());
        // Space picks and moves on.
        assert_eq!(picker.press(Key::Toggle, 5), None);
        assert_eq!(picker.picked(), [vec![true, false], vec![false]]);
        let screen = picker.screen(60, 14);
        let text = texts(&screen);
        assert_eq!(text[0], "Pick episodes: 1 of 3 picked, 42:00 to listen to");
        assert_eq!(text[1], "Morning Laps (1 of 2 picked)");
        assert_eq!(text[2], "  [x] 2026-12-14    42:00  Open water");
        assert_eq!(screen[3].style, Style::Cursor);

        // On a heading, Space picks the whole show, and unpicks it again.
        picker.press(Key::Last, 5);
        picker.press(Key::Up, 5);
        picker.press(Key::Toggle, 5);
        assert_eq!(picker.picked(), [vec![true, false], vec![true]]);
        picker.press(Key::Toggle, 5);
        assert_eq!(picker.picked(), [vec![true, false], vec![false]]);

        picker.press(Key::All, 5);
        assert_eq!(picker.picked(), [vec![true, true], vec![true]]);
        picker.press(Key::Nothing, 5);
        assert_eq!(picker.picked(), [vec![false, false], vec![false]]);

        assert_eq!(picker.press(Key::Confirm, 5), Some(true));
        assert_eq!(picker.press(Key::Cancel, 5), Some(false));
    }

    #[test]
    fn a_long_list_scrolls_with_the_cursor() {
        let groups = vec![Group {
            title: "Long Show".to_owned(),
            episodes: (1..=40)
                .map(|n| episode(&format!("Episode {n}"), 10, None))
                .collect(),
        }];
        let mut picker = Picker::new(groups);
        let height = 12;
        let page = picker.page(height);
        assert_eq!(page, 5);
        for _ in 0..3 {
            picker.press(Key::PageDown, page);
        }
        let screen = picker.screen(50, height);
        assert_eq!(screen.len(), height);
        let on_cursor: Vec<&Line> = screen
            .iter()
            .filter(|line| line.style == Style::Cursor)
            .collect();
        assert_eq!(on_cursor.len(), 1);
        assert!(
            on_cursor[0].text.ends_with("Episode 16"),
            "{:?}",
            on_cursor[0]
        );
        picker.press(Key::Last, page);
        let screen = picker.screen(50, height);
        assert!(
            texts(&screen)
                .iter()
                .any(|line| line.ends_with("Episode 40"))
        );
        picker.press(Key::First, page);
        let screen = picker.screen(50, height);
        assert_eq!(screen[1].style, Style::Cursor);
        assert_eq!(screen[1].text, "Long Show (0 of 40 picked)");
        // Nothing breaks on a tiny or huge screen.
        for (width, height) in [(1, 1), (10, 3), (20, 5), (400, 200)] {
            let screen = picker.screen(width, height);
            assert!(screen.len() <= height.max(1));
        }
    }

    #[test]
    fn long_titles_and_descriptions_fit_the_screen() {
        let groups = vec![Group {
            title: "S".repeat(100),
            episodes: vec![episode(
                &"T".repeat(100),
                5,
                Some(&format!(
                    "{} https://example.org/{}",
                    "many words ".repeat(60),
                    "x".repeat(90)
                )),
            )],
        }];
        let mut picker = Picker::new(groups);
        for line in picker.screen(40, 16) {
            assert!(line.text.width() <= 40, "{:?}", line.text);
        }
        assert_eq!(fit("abcdef", 4), "abc\u{2026}");
        assert_eq!(fit("abc", 4), "abc");
        assert_eq!(wrap("one two three four", 9), ["one two", "three", "four"]);
        assert_eq!(wrap("a\n\n\nb", 20), ["a", "", "b"]);
        assert_eq!(wrap("abcdefghijkl", 8), ["abcdefgh", "ijkl"]);
    }

    #[test]
    fn picks_can_be_given_as_text() {
        let mut picker = Picker::new(two_shows());
        picker.pick_by_text("all").unwrap();
        assert_eq!(picker.picked(), [vec![true, true], vec![true]]);
        picker.pick_by_text("none").unwrap();
        assert_eq!(picker.picked(), [vec![false, false], vec![false]]);
        picker.pick_by_text("1, 3").unwrap();
        assert_eq!(picker.picked(), [vec![true, false], vec![true]]);
        assert!(picker.pick_by_text("4").is_err());
        assert!(picker.pick_by_text("0").is_err());
        assert!(picker.pick_by_text("two").is_err());
    }

    #[test]
    fn keys_are_the_usual_ones() {
        let plain = KeyModifiers::NONE;
        assert_eq!(key_of(KeyCode::Char(' '), plain), Some(Key::Toggle));
        assert_eq!(key_of(KeyCode::Down, plain), Some(Key::Down));
        assert_eq!(key_of(KeyCode::Char('k'), plain), Some(Key::Up));
        assert_eq!(key_of(KeyCode::Enter, plain), Some(Key::Confirm));
        assert_eq!(key_of(KeyCode::Char('q'), plain), Some(Key::Cancel));
        assert_eq!(key_of(KeyCode::Esc, plain), Some(Key::Cancel));
        assert_eq!(
            key_of(KeyCode::Char('c'), KeyModifiers::CONTROL),
            Some(Key::Cancel)
        );
        assert_eq!(key_of(KeyCode::Char('a'), KeyModifiers::CONTROL), None);
        assert_eq!(key_of(KeyCode::Char('z'), plain), None);
    }
}
