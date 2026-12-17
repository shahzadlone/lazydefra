use std::{collections::BTreeMap, ops::Range};

use anyhow::{Result, ensure};
use crossterm::event::{KeyCode::*, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::prelude::*;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

const MAX_BYTES: usize = 256 * 1024;
const LIMIT: &str = "Editor input exceeds 256 KiB";

pub fn validate(text: &str) -> Result<()> {
    ensure!(text.len() <= MAX_BYTES, LIMIT);
    ensure!(
        !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')),
        "Only newlines and tabs are allowed as control characters"
    );
    Ok(())
}

#[derive(Default)]
pub struct Editor {
    buffer: String,
    // Byte offset at a grapheme boundary; columns are measured in terminal cells.
    cursor: usize,
    goal: Option<usize>,
    cycle: Option<Cycle>,
}

struct Cycle {
    prefix_len: usize,
    index: usize,
}

impl Editor {
    pub fn text(&self) -> String {
        self.buffer.clone()
    }

    pub fn set(&mut self, text: &str) {
        if validate(text).is_ok() {
            self.replace(0..self.buffer.len(), text);
        }
    }

    pub fn paste(&mut self, text: &str) -> Result<()> {
        validate(text)?;
        ensure!(self.buffer.len() + text.len() <= MAX_BYTES, LIMIT);
        self.replace(self.cursor..self.cursor, text);
        Ok(())
    }

    fn replace(&mut self, range: Range<usize>, text: &str) {
        let normalized;
        let text = if text.contains('\r') {
            normalized = text.replace("\r\n", "\n").replace('\r', "\n");
            &normalized
        } else {
            text
        };
        self.cursor = range.start + text.len();
        self.buffer.replace_range(range, text);
        // Inserting or deleting a separator can join the surrounding graphemes.
        if self.cursor > 0 && self.cursor < self.buffer.len() {
            self.cursor = self.next(self.previous());
        }
        self.goal = None;
        self.cycle = None;
    }

    fn previous(&self) -> usize {
        self.buffer[..self.cursor]
            .grapheme_indices(true)
            .next_back()
            .map_or(0, |(i, _)| i)
    }

    fn next(&self, offset: usize) -> usize {
        offset
            + self.buffer[offset..]
                .graphemes(true)
                .next()
                .map_or(0, str::len)
    }

    fn start(&self, offset: usize) -> usize {
        self.buffer[..offset].rfind('\n').map_or(0, |i| i + 1)
    }

    fn end(&self, offset: usize) -> usize {
        let tail = &self.buffer[offset..];
        offset + tail.find('\n').unwrap_or(tail.len())
    }

    fn vertical(&mut self, up: bool, rows: usize) {
        let mut start = self.start(self.cursor);
        let goal = *self
            .goal
            .get_or_insert_with(|| width(&self.buffer[start..self.cursor]));
        for _ in 0..rows {
            if up {
                start = self.start(start.saturating_sub(1));
            } else if let Some(i) = self.buffer[start..].find('\n') {
                start += i + 1;
            } else {
                break;
            }
        }
        let mut col = 0;
        self.cursor = start;
        for glyph in self.buffer[start..self.end(start)].graphemes(true) {
            col += display(glyph).width();
            if col > goal {
                break;
            }
            self.cursor += glyph.len();
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Result<()> {
        if key.kind == KeyEventKind::Release || matches!(key.code, F(_)) {
            return Ok(());
        }
        self.cycle = None;
        if matches!(key.code, Up | Down | PageUp | PageDown) {
            let up = matches!(key.code, Up | PageUp);
            let page = matches!(key.code, PageUp | PageDown);
            self.vertical(up, if page { 10 } else { 1 });
            return Ok(());
        }
        self.goal = None;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            Char('u' | 'U') if ctrl => self.set(""),
            Char(c) if !ctrl && !key.modifiers.contains(KeyModifiers::ALT) => {
                self.paste(c.encode_utf8(&mut [0; 4]))?;
            }
            Enter => self.paste("\n")?,
            Home => self.cursor = if ctrl { 0 } else { self.start(self.cursor) },
            End => {
                self.cursor = if ctrl {
                    self.buffer.len()
                } else {
                    self.end(self.cursor)
                }
            }
            Left if ctrl => {
                self.cursor = self.buffer[..self.cursor]
                    .split_word_bound_indices()
                    .rfind(|(_, word)| !word.trim().is_empty())
                    .map_or(0, |(i, _)| i);
            }
            Right if ctrl => {
                self.cursor += self.buffer[self.cursor..]
                    .split_word_bound_indices()
                    .find(|(_, word)| !word.trim().is_empty())
                    .map_or(self.buffer.len() - self.cursor, |(i, word)| i + word.len());
            }
            Left => self.cursor = self.previous(),
            Right => self.cursor = self.next(self.cursor),
            Backspace => self.replace(self.previous()..self.cursor, ""),
            Delete => self.replace(self.cursor..self.next(self.cursor), ""),
            _ => (),
        }
        Ok(())
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect, active: bool) {
        if area.is_empty() {
            return;
        }
        let (w, h) = (usize::from(area.width), usize::from(area.height));
        let start = self.start(self.cursor);
        let col = width(&self.buffer[start..self.cursor]);
        let tail = &self.buffer[self.cursor..];
        let below = tail.matches('\n').take(h / 2).count();
        let mut row = 0;
        let mut top = start;
        while top > 0 && row + below + 1 < h {
            top = self.start(top - 1);
            row += 1;
        }
        let ahead = tail.split('\n').next().unwrap_or_default();
        let right: usize = ahead
            .graphemes(true)
            .take(w / 3)
            .map(|s| display(s).width())
            .sum();
        let left = col.saturating_sub(w - 1 - right.min(w / 3));

        // Only a block string can carry a style across a line boundary.
        let mut end = if self.buffer[..top].contains("\"\"\"") {
            0
        } else {
            top
        };
        let mut tokens = Tokens(&self.buffer[end..]);
        let mut color = Color::Reset;
        let mut offset = top;
        for (y, line) in self.buffer[top..].split('\n').take(h).enumerate() {
            let mut x = 0;
            for (i, glyph) in line.grapheme_indices(true) {
                let symbol = display(glyph);
                let cells = symbol.width();
                if x + cells > left + w {
                    break;
                }
                if x >= left && cells > 0 {
                    while offset + i >= end {
                        let Some((kind, text)) = tokens.next() else {
                            break;
                        };
                        end += text.len();
                        color = kind.color(text, tokens.0);
                    }
                    frame.buffer_mut().set_stringn(
                        area.x + (x - left) as u16,
                        area.y + y as u16,
                        symbol,
                        cells,
                        color,
                    );
                }
                x += cells;
            }
            offset += line.len() + 1;
        }
        if active {
            frame.set_cursor_position((area.x + (col - left) as u16, area.y + row as u16));
        }
    }

    pub fn complete(
        &mut self,
        schema: &BTreeMap<String, Vec<String>>,
        reverse: bool,
    ) -> Option<String> {
        let previous = self.cycle.take();
        let mut start = self.cursor;
        let bytes = self.buffer.as_bytes();
        while start > 0 && name_byte(bytes[start - 1]) {
            start -= 1;
        }
        let mut end = self.cursor;
        while end < bytes.len() && name_byte(bytes[end]) {
            end += 1;
        }
        let prefix_len = previous
            .as_ref()
            .map_or(self.cursor - start, |p| p.prefix_len);
        let prefix = &self.buffer[start..start + prefix_len];
        let scope = context(&self.buffer[..start])?;
        let room = MAX_BYTES - (bytes.len() - (end - start));
        let choices = scope.candidates(schema, prefix, room);
        let count = choices.len();
        if count == 0 {
            return None;
        }
        let index = match previous {
            Some(cycle) if reverse => (cycle.index + count - 1) % count,
            Some(cycle) => (cycle.index + 1) % count,
            None if reverse => count - 1,
            None => 0,
        };
        let (verb, name) = choices[index];
        let mutation;
        let label = if verb.is_empty() {
            name
        } else {
            mutation = format!("{verb}{name}");
            &mutation
        };
        self.replace(start..end, label);
        if self.cursor == start + label.len() {
            self.cycle = Some(Cycle { prefix_len, index });
        }
        Some(format!("{label:.40} · {}/{count}", index + 1))
    }
}

fn display(glyph: &str) -> &str {
    if glyph == "\t" { "  " } else { glyph }
}

fn width(line: &str) -> usize {
    line.graphemes(true).map(|s| display(s).width()).sum()
}

#[derive(Clone, Copy)]
enum Scope<'a> {
    Document,
    Root,
    Mutation,
    Fields(&'a str),
    Arguments(&'a str),
    Input(&'a str),
    Comparison,
    Types,
    Values,
    Directives,
}

impl Scope<'_> {
    fn candidates<'a>(
        self,
        schema: &'a BTreeMap<String, Vec<String>>,
        prefix: &str,
        room: usize,
    ) -> Vec<(&'static str, &'a str)> {
        use Scope::*;
        let mut choices = Vec::new();
        // Borrow collection and field names even for generated mutation names.
        let mut offer = |verb: &'static str, name: &'a str| {
            let n = prefix.len().min(verb.len());
            if name.len() + verb.len() <= room
                && verb[..n].eq_ignore_ascii_case(&prefix[..n])
                && name
                    .get(..prefix.len() - n)
                    .is_some_and(|s| s.eq_ignore_ascii_case(&prefix[n..]))
                && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && name.bytes().all(name_byte)
            {
                choices.push((verb, name));
            }
        };
        let words: &[&str] = match self {
            Document => &["query", "mutation", "subscription", "fragment"],
            Root | Mutation => {
                let verbs: &[&str] = if matches!(self, Mutation) {
                    &["add_", "update_", "delete_"]
                } else {
                    &[""]
                };
                for verb in verbs {
                    for name in schema.keys() {
                        offer(verb, name);
                    }
                }
                &[]
            }
            Fields(collection) | Input(collection) => {
                if let Some(fields) = schema.get(collection) {
                    for field in fields {
                        offer("", field);
                    }
                }
                &[]
            }
            Arguments(_) => &["filter", "limit", "offset", "order", "docID", "input"],
            Comparison => &[
                "_eq", "_ne", "_gt", "_ge", "_lt", "_le", "_like", "_ilike", "_in",
            ],
            Types => &["String", "Int", "Float", "Boolean", "ID"],
            Values => &["true", "false", "null"],
            Directives => &["explain", "skip", "include"],
        };
        for word in words {
            offer("", word);
        }
        choices
    }
}

// Track the selection and its owning field through aliases, directives and
// nested arguments. This intentionally accepts incomplete GraphQL documents.
fn context(before: &str) -> Option<Scope<'_>> {
    use Scope::*;
    let mut stack = Vec::new();
    let mut scope = Document;
    let mut operation = "";
    let mut name = "";
    let mut tokens = Tokens(before);
    while let Some((kind, text)) = tokens.next() {
        if tokens.0.is_empty() && matches!(kind, Kind::Unclosed | Kind::Comment) {
            return None;
        }
        match text {
            "(" | "{" => {
                stack.push((scope, name));
                scope = match (scope, text) {
                    (Document, "(") => Types,
                    (Document, _) => match operation {
                        "mutation" => Mutation,
                        "fragment" => Fields(name),
                        _ => Root,
                    },
                    (_, "(") => Arguments(name),
                    (Arguments(owner), _) => Input(owner),
                    (Input(owner), _) if matches!(name, "_and" | "_or" | "_not") => Input(owner),
                    (Input(_), _) => Comparison,
                    _ => Fields(name),
                };
                name = "";
            }
            ")" | "}" => {
                (scope, name) = stack.pop()?;
                if text == "}" && matches!(scope, Document) {
                    operation = "";
                    name = "";
                }
            }
            _ if kind == Kind::Name => {
                if matches!(scope, Document) && operation.is_empty() {
                    operation = text;
                }
                name = if matches!(scope, Mutation) {
                    text.split_once('_').map_or(text, |(_, suffix)| suffix)
                } else {
                    text
                };
            }
            _ => (),
        }
    }
    let before = before.trim_end();
    if before.ends_with('$') {
        return None;
    }
    Some(if before.ends_with('@') {
        Directives
    } else if name == "on" && matches!(scope, Document | Fields(_)) {
        Root
    } else if before.ends_with(':') && matches!(scope, Arguments(_) | Input(_) | Comparison) {
        Values
    } else {
        scope
    })
}

#[derive(PartialEq)]
enum Kind {
    Name,
    Variable,
    Number,
    Quoted,
    Unclosed,
    Comment,
    Other,
}

impl Kind {
    fn color(self, text: &str, rest: &str) -> Color {
        match self {
            Self::Comment => Color::DarkGray,
            Self::Quoted if rest.trim_start().starts_with(':') => Color::LightCyan,
            Self::Quoted | Self::Unclosed => Color::LightGreen,
            Self::Variable => Color::LightYellow,
            Self::Number => Color::Yellow,
            Self::Name => match text {
                "query" | "mutation" | "subscription" | "fragment" | "on" => Color::LightMagenta,
                "true" | "false" | "null" => Color::Yellow,
                _ if text.as_bytes()[0].is_ascii_uppercase() => Color::LightCyan,
                _ => Color::Reset,
            },
            Self::Other => Color::LightBlue,
        }
    }
}

fn name_byte(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

// Both highlighting and completion must ignore syntax inside string literals.
struct Tokens<'a>(&'a str);

impl<'a> Iterator for Tokens<'a> {
    type Item = (Kind, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        let bytes = self.0.as_bytes();
        let first = *bytes.first()?;
        let (kind, len) = match first {
            b'#' => (Kind::Comment, self.0.find('\n').unwrap_or(bytes.len())),
            b'"' => {
                let block = bytes.starts_with(b"\"\"\"");
                let quote = if block { 3 } else { 1 };
                let mut end = quote;
                let mut kind = Kind::Unclosed;
                while end < bytes.len() {
                    if bytes[end..].starts_with(&bytes[..quote]) {
                        end += quote;
                        kind = Kind::Quoted;
                        break;
                    }
                    if !block && bytes[end] == b'\n' {
                        break;
                    }
                    if bytes[end] == b'\\' && (!block || bytes[end + 1..].starts_with(b"\"\"\"")) {
                        end += quote.min(bytes.len() - end - 1);
                    }
                    end += 1;
                }
                (kind, end)
            }
            b'0'..=b'9' | b'-' => {
                let n = bytes
                    .iter()
                    .take_while(|&&b| matches!(b, b'0'..=b'9' | b'-' | b'+' | b'e' | b'E' | b'.'))
                    .count();
                (Kind::Number, n)
            }
            b'$' | b'@' | b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let kind = if name_byte(first) {
                    Kind::Name
                } else {
                    Kind::Variable
                };
                let n = bytes[1..].iter().take_while(|&&c| name_byte(c)).count();
                (kind, 1 + n)
            }
            _ => (Kind::Other, self.0.chars().next()?.len_utf8()),
        };
        let (token, rest) = self.0.split_at(len);
        self.0 = rest;
        Some((kind, token))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    fn schema() -> BTreeMap<String, Vec<String>> {
        BTreeMap::from([
            (
                "Book".into(),
                vec!["_docID".into(), "title".into(), "tags".into()],
            ),
            ("Bookmark".into(), vec!["page".into()]),
        ])
    }

    #[test]
    fn moves_by_cells_across_short_lines_and_deletes_whole_graphemes() -> Result<()> {
        let mut editor = Editor::default();
        editor.paste("界e\u{301}\r\nx\rabcde")?;
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        editor.key(KeyEvent::new(Home, KeyModifiers::CONTROL))?;
        for code in [End, Down, Down, Char('!')] {
            editor.key(key(code))?;
        }
        assert_eq!(editor.text(), "界e\u{301}\nx\nabc!de");
        for code in [Up, Up, End, Backspace, Delete, Left, Enter] {
            editor.key(key(code))?;
        }
        assert_eq!(editor.text(), "\n界x\nabc!de");
        editor.key(KeyEvent::new(Char('u'), KeyModifiers::CONTROL))?;
        editor.paste("a\tb")?;
        assert_eq!(editor.text(), "a\tb");
        Ok(())
    }

    #[test]
    fn rejects_invalid_pastes_atomically_and_caps_completion() -> Result<()> {
        let mut editor = Editor::default();
        editor.set("{ B");
        assert!(editor.paste("ok\nbad\x1b[31m").is_err());
        assert_eq!(editor.text(), "{ B");
        let full = " ".repeat(MAX_BYTES - 3) + "{ B";
        editor.set(&full);
        assert!(editor.paste("é").is_err());
        assert!(editor.complete(&schema(), false).is_none());
        assert_eq!(editor.text(), full);
        Ok(())
    }

    #[test]
    fn completion_cycles_the_original_prefix_and_replaces_the_whole_name() -> Result<()> {
        let schema = schema();
        let mut editor = Editor::default();
        editor.set("sub");
        editor.complete(&schema, false);
        assert_eq!(editor.text(), "subscription");
        editor.paste(" { Bo")?;
        editor.complete(&schema, true);
        assert_eq!(editor.text(), "subscription { Bookmark");
        editor.complete(&schema, false);
        assert_eq!(editor.text(), "subscription { Book");
        editor.paste(" { tx } }")?;
        for _ in 0..5 {
            editor.key(KeyEvent::new(Left, KeyModifiers::NONE))?;
        }
        editor.complete(&schema, false);
        assert_eq!(editor.text(), "subscription { Book { title } }");
        editor.complete(&schema, true);
        assert_eq!(editor.text(), "subscription { Book { tags } }");
        Ok(())
    }

    #[test]
    fn scopes_survive_aliases_arguments_comments_and_escaped_strings() {
        let schema = schema();
        let mut editor = Editor::default();
        for (source, suffix) in [
            ("mutation { add_Bo", "ok"),
            ("mutation { add_Book(input: {ti", "tle"),
            ("mutation { add_Book(input: {title: \"}\"}) { _d", "ocID"),
            ("query Q($n: Int) { b: Book(limit: $n) # }\n { ti", "tle"),
            ("{ Book(filter: {title: {_eq: \"\\\"#}\"}}) { ti", "tle"),
            ("fragment B on Book { ti", "tle"),
            ("{ Book { title } Bookmark { pa", "ge"),
        ] {
            editor.set(source);
            editor.complete(&schema, false);
            assert_eq!(editor.text(), format!("{source}{suffix}"));
        }
        for source in [
            "{ Book { # ti",
            "{ Book { \"escaped \\\" ti",
            "{ Book { \"\"\"block\n\\\"\"\" ti",
            "{ Book { pa",
        ] {
            editor.set(source);
            assert!(editor.complete(&schema, false).is_none());
            assert_eq!(editor.text(), source);
        }
    }

    #[test]
    fn scrolled_view_keeps_block_string_style_and_cursor_inside_the_area() -> Result<()> {
        let mut editor = Editor::default();
        editor.set("hidden\n\"\"\"open\n界界界a");
        let mut terminal = Terminal::new(TestBackend::new(8, 4))?;
        terminal.draw(|f| editor.draw(f, Rect::new(1, 1, 5, 2), true))?;
        assert_eq!(terminal.get_cursor_position()?, Position::new(5, 2));
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(2, 2)].symbol(), "界");
        assert_eq!(buffer[(4, 2)].fg, Color::LightGreen);
        Ok(())
    }
}
