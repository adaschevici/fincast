//! `fincast convert --pick` and `fincast sync --pick`: choose on a screen in
//! the terminal.
//!
//! The screen has the episodes, grouped by show, in one panel and what the
//! feed says about the episode under the cursor in another. For `sync` the
//! groups are the collections of the output directory and the entries their
//! files; [`Words`] holds what the two screens call things. [`Picker`] is
//! the screen without a terminal: what a key does and what is drawn (to any
//! ratatui backend, which is how the tests look at it). [`choose`] puts it
//! on the real terminal.

use std::io::IsTerminal;

use anyhow::{Context, bail};
use ratatui::Frame;
use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, List, ListItem, ListState, Paragraph, Scrollbar, ScrollbarOrientation,
    ScrollbarState,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Picks without a terminal: `all`, `none`, or the numbers of the episodes
/// in the order the list shows them (`1,3,4`). For scripts and tests.
const CHOICE_VARIABLE: &str = "FINCAST_PICK";

/// From this width on the two panels stand side by side.
const WIDE: u16 = 100;

/// One episode in the list.
#[derive(Debug, Clone, Default)]
pub struct Episode {
    pub title: String,
    /// `YYYY-MM-DD`.
    pub date: Option<String>,
    pub seconds: Option<f64>,
    pub description: Option<String>,
    /// Whether it is picked when the screen opens.
    pub picked: bool,
}

/// A show and its episodes, in the order they are listed.
#[derive(Debug, Clone, Default)]
pub struct Group {
    pub title: String,
    pub episodes: Vec<Episode>,
}

/// What a screen calls its things.
#[derive(Debug, Clone, Copy)]
pub struct Words {
    /// Beside the badge in the top line.
    heading: &'static str,
    /// The title of the list's panel.
    list: &'static str,
    /// One group, and one entry and several: "show", "episode", "episodes".
    group: &'static str,
    entry: &'static str,
    entries: &'static str,
    /// What Enter does with the picks.
    confirm: &'static str,
    /// Shown for an entry that has no text of its own.
    no_text: &'static str,
}

/// `convert --pick`: episodes of shows, to download.
pub const EPISODES: Words = Words {
    heading: "Pick episodes",
    list: "Episodes",
    group: "show",
    entry: "episode",
    entries: "episodes",
    confirm: "download",
    no_text: "The feed gives no description for this episode.",
};

/// `sync --pick`: files of collections, to put on the device.
pub const HEADPHONES: Words = Words {
    heading: "Pick what goes on the headphones",
    list: "Collections",
    group: "collection",
    entry: "file",
    entries: "files",
    confirm: "copy",
    no_text: "",
};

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
    NextShow,
    PreviousShow,
    /// Pick or unpick the episode, or the whole show on its heading.
    Toggle,
    All,
    Nothing,
    /// Start typing what to search for.
    Search,
    /// Scroll the description.
    TextDown,
    TextUp,
    Confirm,
    /// Esc: drop the search if there is one, leave otherwise.
    Back,
    Cancel,
}

/// The colours of the screen. Without colour (`NO_COLOR`) only bold, dim
/// and reverse are used.
#[derive(Debug, Clone, Copy)]
struct Look {
    colour: bool,
}

impl Look {
    fn paint(self, style: Style, colour: Color) -> Style {
        if self.colour { style.fg(colour) } else { style }
    }

    fn accent(self) -> Style {
        self.paint(Style::new(), Color::Cyan)
    }

    fn picked(self) -> Style {
        self.paint(Style::new().add_modifier(Modifier::BOLD), Color::Green)
    }

    fn faint(self) -> Style {
        if self.colour {
            Style::new().fg(Color::DarkGray)
        } else {
            Style::new().add_modifier(Modifier::DIM)
        }
    }

    fn cursor(self) -> Style {
        if self.colour {
            Style::new()
                .fg(Color::White)
                .bg(Color::Blue)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new().add_modifier(Modifier::REVERSED)
        }
    }

    fn badge(self) -> Style {
        if self.colour {
            Style::new()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new().add_modifier(Modifier::REVERSED)
        }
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
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let mut word = word.to_owned();
            // A word longer than a line (an address) is cut into pieces.
            while word.width() > width {
                if !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                }
                let mut head = String::new();
                let mut used = 0;
                for c in word.chars() {
                    let w = c.width().unwrap_or(0);
                    if used + w > width {
                        break;
                    }
                    head.push(c);
                    used += w;
                }
                word = word[head.len()..].to_owned();
                lines.push(head);
            }
            if line.is_empty() {
                line = word;
            } else if line.width() + 1 + word.width() <= width {
                line.push(' ');
                line.push_str(&word);
            } else {
                lines.push(std::mem::replace(&mut line, word));
            }
        }
        if !line.is_empty() {
            lines.push(line);
        }
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines
}

/// The screen: what is picked, where the cursor is, what is searched for.
pub struct Picker {
    groups: Vec<Group>,
    picked: Vec<Vec<bool>>,
    /// The rows of the list as it is now: everything, or what the search
    /// leaves.
    rows: Vec<Row>,
    /// Where the cursor is among `rows`, and what part of them is on screen.
    list: ListState,
    /// What the list is narrowed to, in lower case.
    search: String,
    /// Whether keys are being typed into the search.
    typing: bool,
    /// The first line of the description that is shown.
    text_top: usize,
    /// How many rows of the list fit the screen (from the last drawing).
    page: usize,
    look: Look,
    words: Words,
    /// Whether any entry has a date.
    dated: bool,
}

impl Picker {
    /// The screen for episodes of shows.
    #[cfg(test)]
    pub fn new(groups: Vec<Group>) -> Picker {
        Picker::with(groups, EPISODES)
    }

    pub fn with(groups: Vec<Group>, words: Words) -> Picker {
        let picked = groups
            .iter()
            .map(|group| {
                group
                    .episodes
                    .iter()
                    .map(|episode| episode.picked)
                    .collect()
            })
            .collect();
        let dated = groups
            .iter()
            .any(|group| group.episodes.iter().any(|episode| episode.date.is_some()));
        let mut picker = Picker {
            groups,
            picked,
            words,
            dated,
            rows: Vec::new(),
            list: ListState::default(),
            search: String::new(),
            typing: false,
            text_top: 0,
            page: 10,
            look: Look {
                colour: std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty()),
            },
        };
        picker.list_rows(None);
        picker
    }

    /// What is picked: for every group, for every episode.
    pub fn picked(&self) -> &[Vec<bool>] {
        &self.picked
    }

    fn cursor(&self) -> usize {
        self.list.selected().unwrap_or(0)
    }

    fn row(&self) -> Option<Row> {
        self.rows.get(self.cursor()).copied()
    }

    fn move_to(&mut self, row: usize) {
        let row = row.min(self.rows.len().saturating_sub(1));
        if self.list.selected() != Some(row) {
            self.text_top = 0;
        }
        self.list.select((!self.rows.is_empty()).then_some(row));
    }

    /// Whether the search leaves this episode in the list.
    fn shown(&self, g: usize, e: usize) -> bool {
        if self.search.is_empty() {
            return true;
        }
        let has = |text: &str| text.to_lowercase().contains(&self.search);
        let episode = &self.groups[g].episodes[e];
        has(&self.groups[g].title)
            || has(&episode.title)
            || episode.description.as_deref().is_some_and(has)
    }

    /// Makes the rows anew (after the search changed) and puts the cursor
    /// on `keep` if that row is still there, else on the first episode.
    fn list_rows(&mut self, keep: Option<Row>) {
        let mut rows = Vec::new();
        for (g, group) in self.groups.iter().enumerate() {
            let episodes: Vec<usize> = (0..group.episodes.len())
                .filter(|e| self.shown(g, *e))
                .collect();
            if episodes.is_empty() {
                continue;
            }
            rows.push(Row::Show(g));
            rows.extend(episodes.into_iter().map(|e| Row::Episode(g, e)));
        }
        self.rows = rows;
        let at = keep
            .and_then(|keep| self.rows.iter().position(|row| *row == keep))
            // The first episode, not its show's heading.
            .unwrap_or(usize::from(self.rows.len() > 1));
        *self.list.offset_mut() = 0;
        self.list.select(None);
        self.move_to(at);
    }

    /// (picked, all, seconds of what is picked).
    fn count(&self) -> (usize, usize, f64) {
        let mut picked = 0;
        let mut seconds = 0.0;
        let mut all = 0;
        for (group, marks) in self.groups.iter().zip(&self.picked) {
            all += group.episodes.len();
            for (episode, mark) in group.episodes.iter().zip(marks) {
                if *mark {
                    picked += 1;
                    seconds += episode.seconds.unwrap_or(0.0);
                }
            }
        }
        (picked, all, seconds)
    }

    /// Picks what `text` says: `all`, `none`, or numbers counted down the
    /// list of episodes (`1,3,4`).
    pub fn pick_by_text(&mut self, text: &str) -> anyhow::Result<()> {
        let text = text.trim();
        let total: usize = self.groups.iter().map(|group| group.episodes.len()).sum();
        match text.to_ascii_lowercase().as_str() {
            "all" => {
                self.set_every(true);
                return Ok(());
            }
            "none" | "" => {
                self.set_every(false);
                return Ok(());
            }
            _ => {}
        }
        let places: Vec<(usize, usize)> = self
            .groups
            .iter()
            .enumerate()
            .flat_map(|(g, group)| (0..group.episodes.len()).map(move |e| (g, e)))
            .collect();
        self.set_every(false);
        for word in text.split([',', ' ']).filter(|word| !word.is_empty()) {
            let number: usize = word
                .parse()
                .ok()
                .filter(|number| (1..=total).contains(number))
                .with_context(|| {
                    format!(
                        "{CHOICE_VARIABLE}: `{word}` is not a number from 1 to {total}, `all` or `none`"
                    )
                })?;
            let (g, e) = places[number - 1];
            self.picked[g][e] = true;
        }
        Ok(())
    }

    fn set_every(&mut self, on: bool) {
        for marks in &mut self.picked {
            marks.fill(on);
        }
    }

    /// Picks or unpicks every episode the list shows now.
    fn set_shown(&mut self, on: bool) {
        for row in &self.rows {
            if let Row::Episode(g, e) = *row {
                self.picked[g][e] = on;
            }
        }
    }

    /// The row of the heading of the show after (or before) the cursor's.
    fn show_from_cursor(&self, forward: bool) -> usize {
        let cursor = self.cursor();
        let heading = |row: &Row| matches!(row, Row::Show(_));
        let found = if forward {
            self.rows
                .iter()
                .enumerate()
                .skip(cursor + 1)
                .find(|(_, row)| heading(row))
                .map(|(index, _)| index)
        } else {
            // From inside a show: its own heading first, then the one before.
            self.rows[..cursor].iter().rposition(heading)
        };
        found.unwrap_or(cursor)
    }

    /// Does what `key` means. `Some(true)`: download what is picked.
    /// `Some(false)`: leave without. `None`: go on.
    pub fn press(&mut self, key: Key) -> Option<bool> {
        let last = self.rows.len().saturating_sub(1);
        let cursor = self.cursor();
        match key {
            Key::Up => self.move_to(cursor.saturating_sub(1)),
            Key::Down => self.move_to(cursor + 1),
            Key::PageUp => self.move_to(cursor.saturating_sub(self.page.max(1))),
            Key::PageDown => self.move_to(cursor + self.page.max(1)),
            Key::First => self.move_to(0),
            Key::Last => self.move_to(last),
            Key::NextShow => self.move_to(self.show_from_cursor(true)),
            Key::PreviousShow => self.move_to(self.show_from_cursor(false)),
            Key::Toggle => match self.row() {
                Some(Row::Episode(g, e)) => {
                    self.picked[g][e] = !self.picked[g][e];
                    // On to the next one, so that Space can be held down.
                    self.move_to(cursor + 1);
                }
                Some(Row::Show(g)) => {
                    let shown: Vec<usize> = (0..self.groups[g].episodes.len())
                        .filter(|e| self.shown(g, *e))
                        .collect();
                    let on = !shown.iter().all(|e| self.picked[g][*e]);
                    for e in shown {
                        self.picked[g][e] = on;
                    }
                }
                None => {}
            },
            Key::All => self.set_shown(true),
            Key::Nothing => self.set_shown(false),
            Key::Search => self.typing = true,
            Key::TextDown => self.text_top += 1,
            Key::TextUp => self.text_top = self.text_top.saturating_sub(1),
            Key::Confirm => return Some(true),
            Key::Back if !self.search.is_empty() => self.set_search(String::new()),
            Key::Back | Key::Cancel => return Some(false),
        }
        None
    }

    fn set_search(&mut self, search: String) {
        let keep = self.row();
        self.search = search.to_lowercase();
        self.list_rows(keep);
    }

    /// A key while the search is being typed.
    fn type_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Enter => self.typing = false,
            KeyCode::Esc => {
                self.typing = false;
                self.set_search(String::new());
            }
            KeyCode::Backspace => {
                let mut search = self.search.clone();
                search.pop();
                self.set_search(search);
            }
            KeyCode::Char(c) => {
                let mut search = self.search.clone();
                search.push(c);
                self.set_search(search);
            }
            KeyCode::Up => self.move_to(self.cursor().saturating_sub(1)),
            KeyCode::Down => self.move_to(self.cursor() + 1),
            _ => {}
        }
    }

    /// A key from the keyboard. The answer is as for [`Picker::press`].
    pub fn key(&mut self, code: KeyCode, modifiers: KeyModifiers) -> Option<bool> {
        if modifiers.contains(KeyModifiers::CONTROL) {
            return matches!(code, KeyCode::Char('c' | 'd')).then_some(false);
        }
        if self.typing {
            self.type_key(code);
            return None;
        }
        let shift = modifiers.contains(KeyModifiers::SHIFT);
        let key = match code {
            KeyCode::Up if shift => Key::TextUp,
            KeyCode::Down if shift => Key::TextDown,
            KeyCode::Char('K') => Key::TextUp,
            KeyCode::Char('J') => Key::TextDown,
            KeyCode::Up | KeyCode::Char('k') => Key::Up,
            KeyCode::Down | KeyCode::Char('j') => Key::Down,
            KeyCode::PageUp => Key::PageUp,
            KeyCode::PageDown => Key::PageDown,
            KeyCode::Home | KeyCode::Char('g') => Key::First,
            KeyCode::End | KeyCode::Char('G') => Key::Last,
            KeyCode::Tab => Key::NextShow,
            KeyCode::BackTab => Key::PreviousShow,
            KeyCode::Char(' ' | 'x') => Key::Toggle,
            KeyCode::Char('a') => Key::All,
            KeyCode::Char('n') => Key::Nothing,
            KeyCode::Char('/') => Key::Search,
            KeyCode::Enter => Key::Confirm,
            KeyCode::Esc => Key::Back,
            KeyCode::Char('q') => Key::Cancel,
            _ => return None,
        };
        self.press(key)
    }

    fn panel<'a>(&self, title: &'a str, active: bool) -> Block<'a> {
        let border = if active {
            self.look.accent()
        } else {
            self.look.faint()
        };
        Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(border)
            .title(Line::from(Span::styled(
                format!(" {title} "),
                Style::new().add_modifier(Modifier::BOLD),
            )))
    }

    /// One row of the list, `width` columns wide.
    fn row_line(&self, row: Row, width: usize) -> Line<'static> {
        let look = self.look;
        match row {
            Row::Show(g) => {
                let shown: Vec<usize> = (0..self.groups[g].episodes.len())
                    .filter(|e| self.shown(g, *e))
                    .collect();
                let picked = shown.iter().filter(|e| self.picked[g][**e]).count();
                let count = format!("{picked}/{}", shown.len());
                let room = width.saturating_sub(count.width() + 3);
                let title = fit(&self.groups[g].title, room);
                let gap = width.saturating_sub(2 + title.width() + count.width());
                Line::from(vec![
                    Span::styled("\u{25be} ", look.accent()),
                    Span::styled(title, Style::new().add_modifier(Modifier::BOLD)),
                    Span::raw(" ".repeat(gap)),
                    Span::styled(
                        count,
                        if picked > 0 {
                            look.picked()
                        } else {
                            look.faint()
                        },
                    ),
                ])
            }
            Row::Episode(g, e) => {
                let episode = &self.groups[g].episodes[e];
                let mark = if self.picked[g][e] {
                    Span::styled("\u{2713}", look.picked())
                } else {
                    Span::styled("\u{25cb}", look.faint())
                };
                let date = episode.date.as_deref().unwrap_or("");
                let time = episode.seconds.map(length).unwrap_or_default();
                // No column of dates where nothing in the list has one.
                let facts = if self.dated {
                    format!("{date:<10} {time:>8}")
                } else {
                    format!("{time:>8}")
                };
                let room = width.saturating_sub(4 + facts.width() + 2);
                Line::from(vec![
                    Span::raw("  "),
                    mark,
                    Span::raw(" "),
                    Span::styled(facts, look.faint()),
                    Span::raw("  "),
                    Span::raw(fit(&episode.title, room)),
                ])
            }
        }
    }

    fn draw_top(&self, frame: &mut Frame, area: Rect) {
        let (picked, all, seconds) = self.count();
        let mut right = format!("{picked} of {all} picked");
        if picked > 0 && seconds > 0.0 {
            right.push_str(&format!(" \u{b7} {} to listen to", length(seconds)));
        }
        right.push(' ');
        let left = Line::from(vec![
            Span::styled(" fincast ", self.look.badge()),
            Span::styled(
                format!(" {}", self.words.heading),
                Style::new().add_modifier(Modifier::BOLD),
            ),
        ]);
        let style = if picked > 0 {
            self.look.picked()
        } else {
            self.look.faint()
        };
        frame.render_widget(left, area);
        frame.render_widget(Line::from(Span::styled(right, style)).right_aligned(), area);
    }

    fn draw_list(&mut self, frame: &mut Frame, area: Rect) {
        let title = if self.search.is_empty() {
            self.words.list.to_owned()
        } else {
            format!("{} with \u{201c}{}\u{201d}", self.words.list, self.search)
        };
        let episodes = self
            .rows
            .iter()
            .filter(|row| matches!(row, Row::Episode(..)))
            .count();
        let place = self.rows[..self.cursor().min(self.rows.len())]
            .iter()
            .filter(|row| matches!(row, Row::Episode(..)))
            .count()
            + usize::from(matches!(self.row(), Some(Row::Episode(..))));
        let foot = if episodes == 0 {
            " nothing found ".to_owned()
        } else {
            format!(" {place} of {episodes} ")
        };
        let block = self
            .panel(&title, true)
            .title_bottom(Line::from(Span::styled(foot, self.look.faint())).right_aligned());
        let inner = block.inner(area);
        self.page = usize::from(inner.height).max(1);
        // One column stays free for the scrollbar.
        let width = usize::from(inner.width).saturating_sub(1);
        let items: Vec<ListItem> = self
            .rows
            .iter()
            .map(|row| ListItem::new(self.row_line(*row, width)))
            .collect();
        let list = List::new(items)
            .block(block)
            .highlight_style(self.look.cursor())
            .scroll_padding(1);
        frame.render_stateful_widget(list, area, &mut self.list);
        if self.rows.len() > self.page {
            let mut bar = ScrollbarState::new(self.rows.len()).position(self.cursor());
            frame.render_stateful_widget(
                Scrollbar::new(ScrollbarOrientation::VerticalRight)
                    .begin_symbol(None)
                    .end_symbol(None)
                    .style(self.look.accent()),
                inner,
                &mut bar,
            );
        }
    }

    fn draw_text(&mut self, frame: &mut Frame, area: Rect) {
        let look = self.look;
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let block = self.panel("About", false);
        let inner = block.inner(area);
        let width = usize::from(inner.width).saturating_sub(2).max(8);
        let mut lines: Vec<Line> = Vec::new();
        match self.row() {
            Some(Row::Episode(g, e)) => {
                let episode = &self.groups[g].episodes[e];
                for line in wrap(&episode.title, width) {
                    lines.push(Line::from(Span::styled(line, bold)));
                }
                let mut facts = vec![self.groups[g].title.clone()];
                facts.extend(episode.date.clone());
                facts.extend(episode.seconds.map(length));
                for line in wrap(&facts.join(" \u{b7} "), width) {
                    lines.push(Line::from(Span::styled(line, look.accent())));
                }
                lines.push(Line::default());
                match episode.description.as_deref() {
                    Some(text) => lines.extend(wrap(text, width).into_iter().map(Line::from)),
                    None => lines.push(Line::from(Span::styled(self.words.no_text, look.faint()))),
                }
            }
            Some(Row::Show(g)) => {
                let group = &self.groups[g];
                for line in wrap(&group.title, width) {
                    lines.push(Line::from(Span::styled(line, bold)));
                }
                let picked = self.picked[g].iter().filter(|mark| **mark).count();
                lines.push(Line::from(Span::styled(
                    format!(
                        "{picked} of {} {} picked",
                        group.episodes.len(),
                        self.words.entries
                    ),
                    look.accent(),
                )));
                lines.push(Line::default());
                let hint = format!(
                    "Space picks or unpicks every {} of this {}.",
                    self.words.entry, self.words.group
                );
                lines.extend(wrap(&hint, width).into_iter().map(Line::from));
            }
            None => lines.push(Line::from(Span::styled(
                format!(
                    "No {} matches the search. Esc shows all again.",
                    self.words.entry
                ),
                look.faint(),
            ))),
        }
        let room = usize::from(inner.height);
        let hidden = lines.len().saturating_sub(room);
        self.text_top = self.text_top.min(hidden);
        let more = hidden - self.text_top;
        let block = if more > 0 {
            block.title_bottom(
                Line::from(Span::styled(
                    format!(" {more} more lines \u{b7} shift+\u{2193} "),
                    look.faint(),
                ))
                .right_aligned(),
            )
        } else {
            block
        };
        let shown: Vec<Line> = lines.into_iter().skip(self.text_top).take(room).collect();
        let text = Rect {
            x: inner.x + 1,
            width: inner.width.saturating_sub(2),
            ..inner
        };
        frame.render_widget(block, area);
        frame.render_widget(Paragraph::new(shown), text);
    }

    fn draw_foot(&self, frame: &mut Frame, area: Rect) {
        let look = self.look;
        if self.typing {
            let line = Line::from(vec![
                Span::styled(" Search: ", look.accent().add_modifier(Modifier::BOLD)),
                Span::raw(self.search.clone()),
                Span::styled("\u{2588}", look.accent()),
                Span::styled("   enter keep   esc show all again", look.faint()),
            ]);
            frame.render_widget(line, area);
            return;
        }
        let leave = if self.search.is_empty() {
            ("q", "cancel")
        } else {
            ("esc", "show all again")
        };
        let next = format!("next {}", self.words.group);
        // The most needed first: what does not fit the line is left out.
        let keys = [
            ("\u{2191}\u{2193}", "move"),
            ("space", "pick"),
            ("enter", self.words.confirm),
            leave,
            ("/", "search"),
            ("tab", next.as_str()),
            ("a", "all"),
            ("n", "none"),
        ];
        let mut spans = vec![Span::raw(" ")];
        let mut used = 1;
        for (key, what) in keys {
            let wide = key.width() + 1 + what.width();
            if used + wide > usize::from(area.width) {
                break;
            }
            used += wide + 3;
            spans.push(Span::styled(
                key,
                look.accent().add_modifier(Modifier::BOLD),
            ));
            spans.push(Span::styled(format!(" {what}   "), look.faint()));
        }
        frame.render_widget(Line::from(spans), area);
    }

    /// Draws the whole screen.
    pub fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        if area.width < 30 || area.height < 8 {
            frame.render_widget(
                Paragraph::new(format!(
                    "Make the window larger to pick {}.",
                    self.words.entries
                )),
                area,
            );
            return;
        }
        let [top, middle, foot] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(6),
            Constraint::Length(1),
        ])
        .areas(area);
        let [list, text] = if area.width >= WIDE {
            Layout::horizontal([Constraint::Percentage(56), Constraint::Percentage(44)])
                .areas(middle)
        } else {
            // A short list leaves its room to the description.
            let rows = u16::try_from(self.rows.len()).unwrap_or(u16::MAX);
            let most = middle.height.saturating_sub(middle.height / 2).max(3);
            let wanted = rows.saturating_add(2).clamp(3, most);
            Layout::vertical([Constraint::Length(wanted), Constraint::Min(3)]).areas(middle)
        };
        self.draw_top(frame, top);
        self.draw_list(frame, list);
        self.draw_text(frame, text);
        self.draw_foot(frame, foot);
    }
}

/// Puts the terminal back when the screen is left, whichever way.
struct Restore;

impl Drop for Restore {
    fn drop(&mut self) {
        ratatui::restore();
    }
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
         {CHOICE_VARIABLE} to `all`, `none` or the numbers of the entries down the list (1,3,4)."
    )
}

/// Shows the list and lets the user pick. `None`: the user left without
/// picking. Otherwise, for every group, which of its episodes are picked.
pub fn choose(groups: Vec<Group>, words: Words) -> anyhow::Result<Option<Vec<Vec<bool>>>> {
    let mut picker = Picker::with(groups, words);
    if let Ok(choice) = std::env::var(CHOICE_VARIABLE) {
        picker.pick_by_text(&choice)?;
        return Ok(Some(picker.picked().to_vec()));
    }
    ready()?;
    let mut terminal = ratatui::try_init().context("could not take over the terminal")?;
    let restore = Restore;
    let download = loop {
        terminal
            .draw(|frame| picker.draw(frame))
            .context("could not draw the list")?;
        match event::read().context("could not read the keyboard")? {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                if let Some(download) = picker.key(key.code, key.modifiers) {
                    break download;
                }
            }
            // Anything else (the window changed its size) draws again.
            _ => {}
        }
    };
    drop(restore);
    Ok(download.then(|| picker.picked().to_vec()))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;

    fn episode(title: &str, minutes: u32, description: Option<&str>) -> Episode {
        Episode {
            title: title.to_owned(),
            date: Some("2026-12-14".to_owned()),
            seconds: Some(f64::from(minutes) * 60.0),
            description: description.map(str::to_owned),
            picked: false,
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
                episodes: vec![episode("Breathing", 60, Some("Slow air."))],
            },
        ]
    }

    /// The screen as lines of text, drawn `width` by `height`.
    fn screen(picker: &mut Picker, width: u16, height: u16) -> Vec<String> {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| picker.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .collect()
    }

    fn has(lines: &[String], text: &str) -> bool {
        lines.iter().any(|line| line.contains(text))
    }

    #[test]
    fn the_screen_shows_shows_episodes_and_what_the_feed_says() {
        let mut picker = Picker::new(two_shows());
        let lines = screen(&mut picker, 70, 20);
        assert_eq!(lines.len(), 20);
        assert!(
            lines[0].starts_with(" fincast  Pick episodes"),
            "{lines:#?}"
        );
        assert!(lines[0].ends_with("0 of 3 picked"), "{lines:#?}");
        assert!(
            lines[1].starts_with("\u{256d} Episodes \u{2500}"),
            "{lines:#?}"
        );
        assert!(has(&lines, "\u{25be} Morning Laps"), "{lines:#?}");
        assert!(
            has(&lines, "\u{25cb} 2026-12-14    42:00  Open water"),
            "{lines:#?}"
        );
        assert!(has(&lines, "\u{25cb} 2026-12-14  1:00:00  Breathing"));
        assert!(has(&lines, " 1 of 3 "), "{lines:#?}");
        // The cursor starts on the first episode; what the feed says about
        // it is in the other panel.
        assert!(has(&lines, "\u{256d} About \u{2500}"), "{lines:#?}");
        assert!(has(&lines, "Morning Laps \u{b7} 2026-12-14 \u{b7} 42:00"));
        assert!(has(&lines, "We talk about open water and pools."));
        assert!(has(&lines, "Second paragraph."));
        assert!(lines[19].contains("space pick"), "{lines:#?}");
        assert!(
            lines[19].contains("enter download   q cancel"),
            "{lines:#?}"
        );
        // What does not fit the line is left out whole.
        assert!(lines[19].ends_with("/ search"), "{lines:#?}");

        // An episode without a description says so; a show's heading
        // explains Space.
        picker.press(Key::Down);
        let lines = screen(&mut picker, 70, 20);
        assert!(has(
            &lines,
            "The feed gives no description for this episode."
        ));
        picker.press(Key::First);
        let lines = screen(&mut picker, 70, 20);
        assert!(has(
            &lines,
            "Space picks or unpicks every episode of this show."
        ));
    }

    #[test]
    fn the_screen_for_the_headphones_speaks_of_collections_and_files() {
        let file = |title: &str, picked: bool| Episode {
            title: title.to_owned(),
            date: None,
            seconds: Some(600.0),
            description: Some("On the headphones now.\n\nFile: 001 - One.mp3 (5 MB)".to_owned()),
            picked,
        };
        let groups = vec![
            Group {
                title: "01 Design Talks".to_owned(),
                episodes: vec![file("One", true), file("Two", false)],
            },
            Group {
                title: "02 Swim Set".to_owned(),
                episodes: vec![file("Warm up", true)],
            },
        ];
        let mut picker = Picker::with(groups, HEADPHONES);
        // What the device holds is picked when the screen opens.
        assert_eq!(picker.picked(), [vec![true, false], vec![true]]);
        let lines = screen(&mut picker, 80, 20);
        assert!(
            lines[0].starts_with(" fincast  Pick what goes on the headphones"),
            "{lines:#?}"
        );
        assert!(
            lines[0].ends_with("2 of 3 picked \u{b7} 20:00 to listen to"),
            "{lines:#?}"
        );
        assert!(
            lines[1].starts_with("\u{256d} Collections \u{2500}"),
            "{lines:#?}"
        );
        assert!(has(&lines, "\u{25be} 01 Design Talks"), "{lines:#?}");
        // Nothing here has a date, so there is no column for one.
        assert!(has(&lines, "  \u{2713}    10:00  One"), "{lines:#?}");
        assert!(has(&lines, "  \u{25cb}    10:00  Two"), "{lines:#?}");
        assert!(has(&lines, "On the headphones now."), "{lines:#?}");
        assert!(has(&lines, "File: 001 - One.mp3 (5 MB)"), "{lines:#?}");
        assert!(lines[19].contains("enter copy   q cancel"), "{lines:#?}");
        assert!(lines[19].contains("tab next collection"), "{lines:#?}");

        picker.press(Key::Up);
        let lines = screen(&mut picker, 80, 20);
        assert!(has(&lines, "1 of 2 files picked"), "{lines:#?}");
        assert!(
            has(
                &lines,
                "Space picks or unpicks every file of this collection."
            ),
            "{lines:#?}"
        );
        // Typed picks replace what was picked at the start.
        picker.pick_by_text("2").unwrap();
        assert_eq!(picker.picked(), [vec![false, true], vec![false]]);
    }

    #[test]
    fn a_wide_window_puts_the_panels_side_by_side() {
        let mut picker = Picker::new(two_shows());
        let lines = screen(&mut picker, 120, 16);
        assert!(lines[1].contains("\u{256d} Episodes"), "{lines:#?}");
        assert!(lines[1].contains("\u{256d} About"), "{lines:#?}");
        // The list and what the feed says stand next to each other.
        assert!(
            lines
                .iter()
                .any(|line| line.contains("Morning Laps") && line.contains("Open water")),
            "{lines:#?}"
        );
        assert!(lines[15].contains("n none"), "{lines:#?}");
    }

    #[test]
    fn keys_pick_episodes_and_whole_shows() {
        let mut picker = Picker::new(two_shows());
        // Space picks and goes on to the next episode.
        assert_eq!(picker.press(Key::Toggle), None);
        assert_eq!(picker.picked(), [vec![true, false], vec![false]]);
        assert_eq!(picker.row(), Some(Row::Episode(0, 1)));
        let lines = screen(&mut picker, 70, 20);
        assert!(lines[0].ends_with("1 of 3 picked \u{b7} 42:00 to listen to"));
        assert!(has(&lines, "\u{2713} 2026-12-14    42:00  Open water"));
        assert!(has(&lines, "1/2"), "{lines:#?}");

        // On a show's heading Space picks the whole show, then unpicks it.
        picker.press(Key::First);
        picker.press(Key::Toggle);
        assert_eq!(picker.picked(), [vec![true, true], vec![false]]);
        picker.press(Key::Toggle);
        assert_eq!(picker.picked(), [vec![false, false], vec![false]]);

        picker.press(Key::All);
        assert_eq!(picker.picked(), [vec![true, true], vec![true]]);
        picker.press(Key::Nothing);
        assert_eq!(picker.picked(), [vec![false, false], vec![false]]);

        // Tab goes from show to show, and back.
        picker.press(Key::NextShow);
        assert_eq!(picker.row(), Some(Row::Show(1)));
        picker.press(Key::Down);
        picker.press(Key::PreviousShow);
        assert_eq!(picker.row(), Some(Row::Show(1)));
        picker.press(Key::PreviousShow);
        assert_eq!(picker.row(), Some(Row::Show(0)));

        assert_eq!(picker.press(Key::Confirm), Some(true));
        assert_eq!(picker.press(Key::Cancel), Some(false));
        assert_eq!(picker.press(Key::Back), Some(false));
    }

    #[test]
    fn a_search_narrows_the_list_and_keeps_the_picks() {
        let mut picker = Picker::new(two_shows());
        picker.press(Key::Toggle);
        assert_eq!(picker.key(KeyCode::Char('/'), KeyModifiers::NONE), None);
        let lines = screen(&mut picker, 70, 20);
        assert!(lines[19].starts_with(" Search: "), "{lines:#?}");
        // While typing, letters are the search, not keys of the list.
        for c in "AIR".chars() {
            assert_eq!(picker.key(KeyCode::Char(c), KeyModifiers::NONE), None);
        }
        // Found in a description, whatever the case.
        assert_eq!(picker.rows, [Row::Show(1), Row::Episode(1, 0)]);
        let lines = screen(&mut picker, 70, 20);
        assert!(
            has(&lines, "Episodes with \u{201c}air\u{201d}"),
            "{lines:#?}"
        );
        assert!(!has(&lines, "Open water"), "{lines:#?}");
        assert!(has(&lines, " 1 of 1 "), "{lines:#?}");

        // Enter keeps the search; `a` then picks what is shown, no more.
        picker.key(KeyCode::Enter, KeyModifiers::NONE);
        picker.key(KeyCode::Char('a'), KeyModifiers::NONE);
        assert_eq!(picker.picked(), [vec![true, false], vec![true]]);
        let lines = screen(&mut picker, 70, 20);
        assert!(lines[19].contains("esc show all again"), "{lines:#?}");

        // Esc shows everything again and does not leave.
        assert_eq!(picker.key(KeyCode::Esc, KeyModifiers::NONE), None);
        assert_eq!(picker.rows.len(), 5);
        assert_eq!(picker.picked(), [vec![true, false], vec![true]]);
        assert_eq!(picker.key(KeyCode::Esc, KeyModifiers::NONE), Some(false));

        // A search that finds nothing says so.
        let mut picker = Picker::new(two_shows());
        picker.key(KeyCode::Char('/'), KeyModifiers::NONE);
        for c in "zzz".chars() {
            picker.key(KeyCode::Char(c), KeyModifiers::NONE);
        }
        let lines = screen(&mut picker, 70, 20);
        assert!(has(&lines, "nothing found"), "{lines:#?}");
        assert!(has(&lines, "No episode matches the search."), "{lines:#?}");
        // Backspace widens it again.
        for _ in 0..3 {
            picker.key(KeyCode::Backspace, KeyModifiers::NONE);
        }
        assert_eq!(picker.rows.len(), 5);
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
        let lines = screen(&mut picker, 60, 16);
        assert!(has(&lines, "Episode 1"), "{lines:#?}");
        assert!(!has(&lines, "Episode 30"), "{lines:#?}");
        let page = picker.page;
        assert!((3..=8).contains(&page), "{page}");
        for _ in 0..3 {
            picker.press(Key::PageDown);
        }
        assert_eq!(picker.row(), Some(Row::Episode(0, 3 * page)));
        let lines = screen(&mut picker, 60, 16);
        assert!(
            has(&lines, &format!("Episode {}", 3 * page + 1)),
            "{lines:#?}"
        );
        picker.press(Key::Last);
        let lines = screen(&mut picker, 60, 16);
        assert!(has(&lines, "Episode 40"), "{lines:#?}");
        assert!(has(&lines, " 40 of 40 "), "{lines:#?}");
        picker.press(Key::First);
        let lines = screen(&mut picker, 60, 16);
        assert!(has(&lines, "\u{25be} Long Show"), "{lines:#?}");
        // Nothing breaks on a tiny or huge screen.
        for (width, height) in [(1, 1), (10, 3), (29, 8), (30, 8), (400, 200)] {
            let lines = screen(&mut picker, width, height);
            assert_eq!(lines.len(), usize::from(height));
        }
        let lines = screen(&mut picker, 20, 5);
        assert!(has(&lines, "Make the window"), "{lines:#?}");
    }

    #[test]
    fn long_titles_and_descriptions_fit_the_screen() {
        let groups = vec![Group {
            title: "A show with a very long name that does not fit the line at all".to_owned(),
            episodes: vec![episode(
                "An episode title that is far too long for a narrow terminal window",
                5,
                Some(&"word ".repeat(400)),
            )],
        }];
        let mut picker = Picker::new(groups);
        let lines = screen(&mut picker, 40, 14);
        assert!(lines.iter().all(|line| line.width() <= 40), "{lines:#?}");
        assert!(has(&lines, "\u{2026}"), "{lines:#?}");
        // The description is longer than its panel: it can be scrolled.
        assert!(has(&lines, "more lines"), "{lines:#?}");
        let before = screen(&mut picker, 40, 14);
        for _ in 0..3 {
            picker.key(KeyCode::Down, KeyModifiers::SHIFT);
        }
        assert_eq!(picker.text_top, 3);
        assert_ne!(screen(&mut picker, 40, 14), before);
        // Scrolling stops at the end, and moving on starts at the top again.
        for _ in 0..1000 {
            picker.press(Key::TextDown);
        }
        let lines = screen(&mut picker, 40, 14);
        assert!(!has(&lines, "more lines"), "{lines:#?}");
        assert!(picker.text_top < 400);
        picker.press(Key::Up);
        assert_eq!(picker.text_top, 0);

        assert_eq!(wrap("one two three", 8), ["one two", "three"]);
        assert_eq!(wrap("a\n\n\nb", 20), ["a", "", "b"]);
        assert_eq!(wrap("abcdefghijkl", 8), ["abcdefgh", "ijkl"]);
        assert_eq!(fit("abcdef", 4), "abc\u{2026}");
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
        let err = picker.pick_by_text("4").unwrap_err().to_string();
        assert!(err.contains("not a number from 1 to 3"), "{err}");
        assert!(picker.pick_by_text("two").is_err());
    }

    #[test]
    fn keys_are_the_usual_ones() {
        let mut picker = Picker::new(two_shows());
        let none = KeyModifiers::NONE;
        assert_eq!(picker.key(KeyCode::Char('q'), none), Some(false));
        assert_eq!(picker.key(KeyCode::Esc, none), Some(false));
        assert_eq!(picker.key(KeyCode::Enter, none), Some(true));
        assert_eq!(
            picker.key(KeyCode::Char('c'), KeyModifiers::CONTROL),
            Some(false)
        );
        assert_eq!(picker.key(KeyCode::Char('z'), none), None);
        picker.key(KeyCode::Char('j'), none);
        assert_eq!(picker.row(), Some(Row::Episode(0, 1)));
        picker.key(KeyCode::Char('k'), none);
        picker.key(KeyCode::Char(' '), none);
        assert_eq!(picker.picked()[0], [true, false]);
        picker.key(KeyCode::Tab, none);
        assert_eq!(picker.row(), Some(Row::Show(1)));
        picker.key(KeyCode::BackTab, KeyModifiers::SHIFT);
        assert_eq!(picker.row(), Some(Row::Show(0)));
        picker.key(KeyCode::End, none);
        assert_eq!(picker.row(), Some(Row::Episode(1, 0)));
        // Ctrl-C leaves even while the search is being typed.
        picker.key(KeyCode::Char('/'), none);
        assert_eq!(
            picker.key(KeyCode::Char('c'), KeyModifiers::CONTROL),
            Some(false)
        );
    }
}
