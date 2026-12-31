//! Walks a document beside the tables of what Yuna knows, and notes each error at its place.

use std::collections::BTreeSet;
use std::fmt;
use std::time::Duration;

use uwui_kdl::{Entry, Fault, Node, Nodes, Value};

use crate::nearest::nearest;
use crate::settings::{Program, Spring};
use crate::table::{Content, Setting};

/// The most errors told: past them only their number is. A file of a megabyte could hold a hundred
/// thousand, and nobody reads the tenth screen of them.
pub const MAX_ERRORS: usize = 100;

/// The most characters of a file's word that an error repeats.
const LONGEST_QUOTE: usize = 60;

/// The most characters of what an error says, and of its fix: nearly all are shorter.
const LONGEST_TEXT: usize = 400;

/// Something to tell about a file, at its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// Whether something is wrong, or only waits.
    pub severity: Severity,
    /// The line, from 1.
    pub line: u32,
    /// The column, from 1, in characters.
    pub column: u32,
    /// What there is to tell.
    pub what: String,
    /// What to write instead; empty for a warning.
    pub fix: String,
}

/// Whether something is wrong, or only waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// What the file says is not known, or not possible: the setting takes its default.
    Error,
    /// Yuna knows it and has not built it: it does nothing yet.
    Warning,
}

/// `12:5: error: what is wrong`, then `  fix: what to write` on a line of its own. Who knows the file
/// writes its name and a `:` before.
impl fmt::Display for Message {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let severity = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        let Message {
            line, column, what, ..
        } = self;
        write!(formatter, "{line}:{column}: {severity}: {what}")?;
        if !self.fix.is_empty() {
            write!(formatter, "\n  fix: {}", self.fix)?;
        }
        Ok(())
    }
}

impl Message {
    /// `error`, as uwui's reader or this one places it.
    pub(crate) fn from_error(severity: Severity, error: uwui_kdl::Error) -> Message {
        Message {
            severity,
            line: error.line,
            column: error.column,
            what: shortened(error.message),
            fix: shortened(error.fix),
        }
    }
}

/// `text` without its middle when it is long: uwui's reader repeats a word whole, which may be the file,
/// and what is wrong with it comes after.
fn shortened(text: String) -> String {
    let half = LONGEST_TEXT / 2;
    if text.char_indices().nth(LONGEST_TEXT).is_none() {
        return text;
    }
    let start = text.char_indices().nth(half).map_or(0, |(end, _)| end);
    let end = text.char_indices().nth_back(half - 1);
    let end = end.map_or(text.len(), |(begin, _)| begin);
    format!("{}…{}", &text[..start], &text[end..])
}

/// `word` as an error repeats it: between quotes, escaped, and cut when it is long.
pub(crate) fn quoted(word: &str) -> String {
    let mut shown: String = word.chars().take(LONGEST_QUOTE).collect();
    if shown.len() < word.len() {
        shown.push('…');
    }
    format!("{shown:?}")
}

/// `word`, a key's or a variable's name, as an error repeats it inside a sentence: as [`quoted`], without
/// its quotes.
pub(crate) fn named(word: &str) -> String {
    quoted(word).trim_matches('"').to_owned()
}

/// Reads the nodes of one document.
pub(crate) struct Reader<'t> {
    text: &'t str,
    /// How long a spring takes to come to rest, from one end of the largest screen to the other.
    pub(crate) rest_time: &'t dyn Fn(Spring) -> Duration,
    messages: Vec<Message>,
    /// The errors past [`MAX_ERRORS`].
    errors: usize,
    /// What was told to wait, each told once.
    waiting: BTreeSet<(&'static str, &'static str)>,
}

impl<'t> Reader<'t> {
    pub(crate) fn new(text: &'t str, rest_time: &'t dyn Fn(Spring) -> Duration) -> Reader<'t> {
        Reader {
            text,
            rest_time,
            messages: Vec::new(),
            errors: 0,
            waiting: BTreeSet::new(),
        }
    }

    /// What was noted, in the text's order, and how many errors were left out.
    pub(crate) fn finish(mut self) -> (Vec<Message>, usize) {
        self.messages
            .sort_by_key(|message| (message.line, message.column));
        (self.messages, self.errors.saturating_sub(MAX_ERRORS))
    }

    /// How many errors were noted so far.
    pub(crate) fn errors(&self) -> usize {
        self.errors
    }

    /// Notes that `fault` is at the byte `offset`.
    pub(crate) fn error(&mut self, offset: usize, fault: Fault) {
        self.errors += 1;
        if self.errors <= MAX_ERRORS {
            let error = uwui_kdl::Error::at(self.text, offset, fault);
            self.messages
                .push(Message::from_error(Severity::Error, error));
        }
    }

    /// As [`error`](Self::error), for a fault that takes a search through the text or the tables: it is
    /// made only if it is told, or a file of a megabyte would ask for a hundred thousand searches.
    pub(crate) fn error_with(&mut self, offset: usize, fault: impl FnOnce(&Self) -> Fault) {
        if self.tells() {
            let fault = fault(self);
            self.error(offset, fault);
        } else {
            self.errors += 1;
        }
    }

    /// Whether the next error is told, or only counted.
    pub(crate) fn tells(&self) -> bool {
        self.errors < MAX_ERRORS
    }

    /// Notes, at its first place alone, that `name`, of the block `title`, waits for `milestone`.
    pub(crate) fn waits(
        &mut self,
        offset: usize,
        title: &'static str,
        name: &'static str,
        milestone: &str,
    ) {
        if self.waiting.insert((title, name)) {
            let of = match title {
                "" => String::new(),
                title => format!(" of `{title}`"),
            };
            let what =
                format!("`{name}`{of} is known and not built yet ({milestone}): it does nothing");
            let error = uwui_kdl::Error::at(self.text, offset, Fault::new(what, ""));
            self.messages
                .push(Message::from_error(Severity::Warning, error));
        }
    }

    /// The line where the byte `offset` is, from 1. It reads the text up to there.
    pub(crate) fn line_of(&self, offset: usize) -> u32 {
        uwui_kdl::Error::at(self.text, offset, Fault::new("", "")).line
    }

    /// Reads a block's `nodes` by its `table` into `to`. `title` names the block, empty for the file
    /// itself.
    pub(crate) fn block<T>(
        &mut self,
        nodes: Nodes<'_, '_>,
        table: &'static [Setting<T>],
        title: &'static str,
        to: &mut T,
    ) {
        // Where each setting of the table was given first.
        let mut given: Vec<Option<usize>> = vec![None; table.len()];
        for node in nodes {
            let name = node.name().text();
            let start = node.span().start;
            let Some(index) = table.iter().position(|setting| setting.name == name) else {
                self.error_with(start, |_| unknown_setting(&name, table, title));
                continue;
            };
            let setting = &table[index];
            if let Some(first) = given[index]
                && !setting.content.repeats()
            {
                self.error_with(start, |reader| {
                    let line = reader.line_of(first);
                    Fault::new(
                        format!("`{name}` is given twice, first at line {line}"),
                        "keep one of them",
                    )
                });
                continue;
            }
            given[index] = given[index].or(Some(start));
            self.no_annotation(&node);
            if let Some(milestone) = setting.waits {
                self.waits(start, title, setting.name, milestone);
            }
            if let Err((offset, fault)) = self.setting(&node, setting, to) {
                self.error(offset, fault);
            }
        }
    }

    /// Reads `node`, which is `setting`, into `to`; else gives what is wrong, `to` left as it was.
    fn setting<T>(
        &mut self,
        node: &Node<'_, '_>,
        setting: &'static Setting<T>,
        to: &mut T,
    ) -> Result<(), (usize, Fault)> {
        match &setting.content {
            Content::Block(table) => {
                self.no_entries(node, setting.name);
                self.block(node.children(), table, setting.name, to);
                return Ok(());
            }
            Content::Other { read, .. } => return read(to, self, node),
            _ => {}
        }
        self.no_children(node, setting.name);
        self.no_properties(node, setting.name, &[]);
        if let Content::Flag(set) = setting.content {
            return match node.arguments().next() {
                None => {
                    set(to);
                    Ok(())
                }
                Some(surplus) => Err((
                    surplus.span().start,
                    Fault::new(
                        format!("`{}` takes no value", setting.name),
                        format!("write `{}` alone, or leave it out", setting.name),
                    ),
                )),
            };
        }
        let value = self.one_argument(node, setting)?;
        let offset = value.span().start;
        let value = value.value();
        let expected = || (offset, setting.expected(&value));
        match &setting.content {
            Content::Word(words, set) => {
                let Value::String(word) = &value else {
                    return Err(expected());
                };
                let word = word.text();
                let index = words.iter().position(|known| *known == word);
                set(to, index.ok_or_else(expected)?);
            }
            Content::Text { set, .. } => {
                let Value::String(text) = &value else {
                    return Err(expected());
                };
                set(to, text.text().into_owned()).map_err(|fault| (offset, fault))?;
            }
            Content::Whole { range, set, .. } => {
                let Value::Number(number) = &value else {
                    return Err(expected());
                };
                let number = number.to_i64().and_then(|whole| u32::try_from(whole).ok());
                let number = number.filter(|whole| range.contains(whole));
                set(to, number.ok_or_else(expected)?);
            }
            Content::Number { range, set, .. } => {
                let Value::Number(number) = &value else {
                    return Err(expected());
                };
                // A range holds neither an infinity nor what is no number.
                let number = Some(number.to_f64()).filter(|number| range.contains(number));
                set(to, number.ok_or_else(expected)?);
            }
            Content::Flag(_) | Content::Block(_) | Content::Other { .. } => {}
        }
        Ok(())
    }

    /// The one value that `node`, which is `setting`, takes.
    fn one_argument<'d, 'n, T>(
        &mut self,
        node: &Node<'d, 'n>,
        setting: &Setting<T>,
    ) -> Result<Entry<'d, 'n>, (usize, Fault)> {
        let mut arguments = node.arguments();
        let example = || format!("write `{}`", setting.example);
        let Some(first) = arguments.next() else {
            return Err((
                node.span().start,
                Fault::new(format!("`{}` lacks its value", setting.name), example()),
            ));
        };
        if let Some(surplus) = arguments.next() {
            return Err((
                surplus.span().start,
                Fault::new(format!("`{}` takes one value", setting.name), example()),
            ));
        }
        if first.annotation().is_some() {
            return Err((
                first.span().start,
                Fault::new("a value takes no annotation here", example()),
            ));
        }
        Ok(first)
    }

    /// Notes an annotation, which nothing takes.
    pub(crate) fn no_annotation(&mut self, node: &Node<'_, '_>) {
        if node.annotation().is_some() {
            self.error(
                node.span().start,
                Fault::new(
                    "a setting takes no annotation",
                    "take out the parentheses and what they hold",
                ),
            );
        }
    }

    /// Notes a block after `name`, which takes none.
    pub(crate) fn no_children(&mut self, node: &Node<'_, '_>, name: &str) {
        if let Some(child) = node.children().next() {
            self.error(
                child.span().start,
                Fault::new(
                    format!("`{name}` takes no block"),
                    "take out the braces and what they hold",
                ),
            );
        }
    }

    /// Notes a value or a property of `name`, which takes only a block.
    pub(crate) fn no_entries(&mut self, node: &Node<'_, '_>, name: &str) {
        if let Some(entry) = node.entries().next() {
            self.error(
                entry.span().start,
                Fault::new(
                    format!("`{name}` takes a block and nothing before it"),
                    format!("write `{name} {{`, then what it sets, a line each"),
                ),
            );
        }
    }

    /// Notes each property of `node` that is not in `known`, or that is given twice.
    pub(crate) fn no_properties(&mut self, node: &Node<'_, '_>, name: &str, known: &[&str]) {
        let mut given = vec![false; known.len()];
        for entry in node.entries() {
            let Some(property) = entry.name().map(|property| property.text()) else {
                continue;
            };
            let index = known.iter().position(|known| *known == property);
            if index.is_some_and(|index| !std::mem::replace(&mut given[index], true)) {
                continue;
            }
            self.error_with(entry.span().start, |_| match index {
                Some(_) => Fault::new(format!("`{property}` is given twice"), "keep one of them"),
                None => Fault::new(
                    format!("`{name}` has no property {}", quoted(&property)),
                    match nearest(&property, known.iter().copied()) {
                        Some(meant) => format!("write `{meant}`"),
                        None if known.is_empty() => "take it out".to_owned(),
                        None => format!("it takes {}", known.join(", ")),
                    },
                ),
            });
        }
    }

    /// The values of `node`'s `properties`, none for one not given; notes any other property.
    pub(crate) fn properties<'d, 'n, const N: usize>(
        &mut self,
        node: &Node<'d, 'n>,
        name: &str,
        properties: [&str; N],
    ) -> [Option<Entry<'d, 'n>>; N] {
        self.no_properties(node, name, &properties);
        properties.map(|property| {
            node.entries()
                .find(|entry| entry.name().is_some_and(|name| name.text() == property))
        })
    }

    /// The program that `node`'s arguments name, for `name`: a name, then its arguments, each a text.
    pub(crate) fn program(
        &mut self,
        node: &Node<'_, '_>,
        name: &str,
    ) -> Result<Program, (usize, Fault)> {
        let example = format!("write each part as a text: `{name} \"program\" \"argument\"`");
        let mut words = Vec::new();
        for entry in node.arguments() {
            let offset = entry.span().start;
            match entry.value() {
                Value::String(word) if !word.text().contains('\0') => {
                    words.push(word.text().into_owned());
                }
                other => {
                    return Err((
                        offset,
                        Fault::new(
                            format!("`{name}` takes texts, not {}", quoted(&other.to_string())),
                            example,
                        ),
                    ));
                }
            }
        }
        let mut words = words.into_iter();
        match words.next().filter(|program| !program.trim().is_empty()) {
            Some(program) => Ok(Program {
                name: program,
                arguments: words.collect(),
            }),
            None => Err((
                node.span().start,
                Fault::new(format!("`{name}` names no program"), example),
            )),
        }
    }
}

/// Why `name` is no setting of the block `title`, whose `table` this is, and what to write.
fn unknown_setting<T>(name: &str, table: &'static [Setting<T>], title: &str) -> Fault {
    let place = match title {
        "" => "the file".to_owned(),
        title => format!("`{title}`"),
    };
    let known = || table.iter().map(|setting| setting.name);
    let fix = if let Some(meant) = nearest(name, known()) {
        format!("write `{meant}`")
    } else if let Some(block) = crate::reference::block_of(name) {
        format!("put it in `{block}`")
    } else {
        format!("{place} takes {}", known().collect::<Vec<_>>().join(", "))
    };
    Fault::new(format!("{place} has no setting {}", quoted(name)), fix)
}
