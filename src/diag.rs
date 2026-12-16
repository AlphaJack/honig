//! Diagnostics collected across every pass. A pass never aborts on the first
//! problem: it records it with a JSON pointer and keeps going.

use std::fmt;

use crate::json::Pointer;

/// Severity of a diagnostic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[non_exhaustive]
pub enum Level {
    /// Output is still produced, maybe without the affected part.
    Warning,
    /// The document cannot be processed.
    Error,
}

impl fmt::Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Warning => "warning",
            Self::Error => "error",
        })
    }
}

/// Where a diagnostic is: a file and a line in it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Place {
    /// The file, as the settings or the command line name it.
    pub file: String,
    /// The line, from 1.
    pub line: u64,
    /// The column, from 1, where the parser reports one.
    pub column: Option<u64>,
}

impl Place {
    /// Returns the place of byte `offset` of `text`, the text of `file`.
    pub(crate) fn at(file: &std::path::Path, text: &str, offset: usize) -> Self {
        let before = text.get(..offset).unwrap_or(text);
        let start = before.rfind('\n').map_or(0, |i| i + 1);
        let line = before.matches('\n').count() as u64 + 1;
        let column = before.get(start..).unwrap_or_default().chars().count() as u64 + 1;
        Self { file: file.display().to_string(), line, column: Some(column) }
    }
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.file, self.line)?;
        self.column.map_or(Ok(()), |c| write!(f, ":{c}"))
    }
}

/// One problem found in a document with where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Diagnostic {
    /// How serious it is.
    pub level: Level,
    /// RFC 6901 JSON pointer into the source document such as `/paths/~1orders/get`.
    pub pointer: Pointer,
    /// The file that the pointer is in when it is not the description: an overlay, or a document that `merge` joins.
    pub file: Option<Box<str>>,
    /// What is wrong for humans.
    pub message: String,
    /// The file and the line of the pointer, or of the text that does not parse.
    pub place: Option<Place>,
    /// Whether `generate` stops for this warning. It stops for every error.
    pub(crate) refuses: bool,
}

impl Diagnostic {
    /// Returns an error at `pointer`.
    pub fn error(pointer: impl Into<Pointer>, message: impl Into<String>) -> Self {
        Self {
            level: Level::Error,
            pointer: pointer.into(),
            file: None,
            message: message.into(),
            place: None,
            refuses: false,
        }
    }

    /// Returns a warning at `pointer`.
    pub fn warning(pointer: impl Into<Pointer>, message: impl Into<String>) -> Self {
        Self {
            level: Level::Warning,
            pointer: pointer.into(),
            file: None,
            message: message.into(),
            place: None,
            refuses: false,
        }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: ", self.level)?;
        if let Some(place) = &self.place {
            write!(f, "{place}: ")?;
        }
        match (self.location().as_str(), &self.place) {
            ("", Some(_)) => {}
            ("", None) => f.write_str("#: ")?,
            (location, _) => write!(f, "{location}: ")?,
        }
        f.write_str(&self.message)
    }
}

/// Collector threaded through passes.
#[derive(Debug, Default, Clone)]
pub struct Diagnostics(pub Vec<Diagnostic>);

impl Diagnostics {
    /// Records a diagnostic.
    pub fn push(&mut self, d: Diagnostic) {
        self.0.push(d);
    }

    /// Records an error.
    pub fn error(&mut self, pointer: impl Into<Pointer>, message: impl Into<String>) {
        self.push(Diagnostic::error(pointer, message));
    }

    /// Records a warning.
    pub fn warning(&mut self, pointer: impl Into<Pointer>, message: impl Into<String>) {
        self.push(Diagnostic::warning(pointer, message));
    }

    /// Makes an error of every warning that stops `generate` and says whether any diagnostic is an error.
    pub(crate) fn refused(&mut self) -> bool {
        for d in self.0.iter_mut().filter(|d| d.refuses) {
            d.level = Level::Error;
        }
        self.has_errors()
    }

    /// Makes an error of every warning, for `--deny-warnings`, and says whether there was one.
    pub(crate) fn deny_warnings(&mut self) -> bool {
        let mut any = false;
        for d in self.0.iter_mut().filter(|d| d.level == Level::Warning) {
            d.level = Level::Error;
            any = true;
        }
        any
    }

    /// Is any diagnostic an error?
    pub fn has_errors(&self) -> bool {
        self.0.iter().any(|d| d.level == Level::Error)
    }

    /// Returns whether there are no diagnostics at all.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Returns every diagnostic in the order recorded.
    pub fn iter(&self) -> impl Iterator<Item = &Diagnostic> {
        self.0.iter()
    }

    /// Appends every diagnostic of `other`.
    pub fn extend(&mut self, other: Self) {
        self.0.extend(other.0);
    }

    /// Returns the diagnostics with `file` as the file of their pointers.
    pub(crate) fn in_file(self, file: &str) -> Self {
        Self(self.0.into_iter().map(|d| Diagnostic { file: Some(file.into()), ..d }).collect())
    }

    /// Returns one group per distinct (level, message) in the order first recorded, each with every diagnostic of it.
    /// `quiet` keeps only errors.
    pub(crate) fn groups(&self, quiet: bool) -> Vec<Vec<&Diagnostic>> {
        let mut groups: Vec<Vec<&Diagnostic>> = vec![];
        for d in self.0.iter().filter(|d| !quiet || d.level == Level::Error) {
            match groups.iter_mut().find(|g| g.first().is_some_and(|g| g.level == d.level && g.message == d.message)) {
                Some(group) => group.push(d),
                None => groups.push(vec![d]),
            }
        }
        groups
    }

    /// Returns the lines to print: one per distinct (level, message) in the order first recorded. A message recorded at
    /// several pointers is printed once and lists every pointer under it. `quiet` keeps only errors.
    #[must_use]
    pub fn lines(&self, quiet: bool) -> Vec<String> {
        self.groups(quiet)
            .into_iter()
            .filter_map(|group| {
                let [d, ..] = group[..] else { return None };
                if group.len() == 1 {
                    return Some(d.to_string());
                }
                let at: String = group.iter().map(|d| format!("\n  at {}", d.at())).collect();
                Some(format!("{}: {} ({} places){at}", d.level, d.message, group.len()))
            })
            .collect()
    }
}

impl Diagnostic {
    /// Returns where the diagnostic is: its place, then its pointer, `#` for the whole document.
    pub(crate) fn at(&self) -> String {
        let location = self.location();
        let location = if location.is_empty() { "#" } else { &location };
        self.place.as_ref().map_or_else(|| location.to_owned(), |p| format!("{p}: {location}"))
    }

    /// Returns the pointer, after its file and `#` when it is in another file.
    #[must_use]
    pub fn location(&self) -> String {
        match &self.file {
            Some(file) => format!("{file}#{}", self.pointer),
            None => self.pointer.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_or_a_refusing_warning_stops_generation() {
        let mut d = Diagnostics::default();
        d.warning(Pointer::from_escaped("/a"), "reported only");
        assert!(!d.refused());
        d.push(Diagnostic {
            refuses: true,
            ..Diagnostic::warning(Pointer::from_escaped("/b"), "a warning that stops it")
        });
        assert!(d.refused());
        assert!(d.has_errors(), "it is an error once it stops generation");
        let mut d = Diagnostics::default();
        d.error(Pointer::from_escaped("/c"), "an error");
        assert!(d.refused());
    }

    /// A message prints once for each level, with every pointer of it.
    #[test]
    fn a_message_at_several_pointers_prints_once() {
        let d = Diagnostics(vec![
            Diagnostic::warning(Pointer::from_escaped("/paths/~1orders/get"), "same"),
            Diagnostic::error(Pointer::from_escaped("/info"), "other"),
            Diagnostic::warning(Pointer::from_escaped("/paths/~1products/get"), "same"),
            Diagnostic::error(Pointer::from_escaped("/servers"), "same"),
        ]);
        assert_eq!(
            d.lines(false),
            vec![
                "warning: same (2 places)\n  at /paths/~1orders/get\n  at /paths/~1products/get".to_owned(),
                "error: /info: other".to_owned(),
                "error: /servers: same".to_owned(),
            ]
        );
        assert_eq!(d.lines(true), vec!["error: /info: other".to_owned(), "error: /servers: same".to_owned()]);
    }
}
