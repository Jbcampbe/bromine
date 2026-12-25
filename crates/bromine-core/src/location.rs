//! Where a document lives: a file, or nowhere yet.

use std::path::{Path, PathBuf};

use crate::Format;

/// The file behind a document, or the working name of one never saved.
///
/// An untitled document has no path at all rather than a made-up one, so
/// nothing can mistake it for a file and write to, or compare against, a path
/// the user never chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Location {
    File(PathBuf),
    Untitled(String),
}

impl From<PathBuf> for Location {
    fn from(path: PathBuf) -> Self {
        Self::File(path)
    }
}

impl Location {
    /// A working name for a new document that no other open one has.
    ///
    /// The extension is part of the name because it is what tells two untitled
    /// tabs apart, and what [`Self::complete`] adds to a bare file name.
    pub fn untitled(format: Format, is_taken: impl Fn(&str) -> bool) -> Self {
        let extension = match format {
            Format::Csv => "csv",
            Format::Json => "json",
            Format::Markdown => "md",
            Format::Text => "txt",
        };
        let mut name = format!("Untitled.{extension}");
        let mut number = 2;
        while is_taken(&name) {
            name = format!("Untitled {number}.{extension}");
            number += 1;
        }
        Self::Untitled(name)
    }

    /// The file, if there is one.
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::File(path) => Some(path),
            Self::Untitled(_) => None,
        }
    }

    /// The name to show on a tab.
    pub fn title(&self) -> String {
        match self {
            Self::File(path) => path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            Self::Untitled(name) => name.clone(),
        }
    }

    /// The path to write when the user picked `chosen` for this document.
    ///
    /// A name typed without an extension gets the one this document has, since
    /// Bromine decides how to open a file by its extension and could not open
    /// the result again. An extension the user did type is left alone.
    pub fn complete(&self, chosen: PathBuf) -> PathBuf {
        if chosen.extension().is_some() {
            return chosen;
        }
        match Path::new(&self.title()).extension() {
            Some(extension) => chosen.with_extension(extension),
            None => chosen,
        }
    }

    /// What a status strip says about the bytes on disk.
    pub fn saved_state(&self, dirty: bool) -> &'static str {
        match self {
            _ if dirty => "unsaved changes",
            Self::File(_) => "saved",
            Self::Untitled(_) => "not saved yet",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untitled_names_carry_the_extension_and_skip_the_ones_in_use() {
        let free = |_: &str| false;
        let title = |format| Location::untitled(format, free).title();
        assert_eq!(title(Format::Csv), "Untitled.csv");
        assert_eq!(title(Format::Json), "Untitled.json");
        assert_eq!(title(Format::Markdown), "Untitled.md");
        assert_eq!(title(Format::Text), "Untitled.txt");

        let taken = ["Untitled.csv", "Untitled 2.csv"];
        let next = Location::untitled(Format::Csv, |name| taken.contains(&name));
        assert_eq!(next.title(), "Untitled 3.csv");
        assert_eq!(next.path(), None);
    }

    #[test]
    fn a_name_without_an_extension_gets_the_documents_own() {
        let untitled = Location::untitled(Format::Csv, |_| false);
        let complete = |name: &str| untitled.complete(PathBuf::from(name));

        assert_eq!(complete("/tmp/scores"), Path::new("/tmp/scores.csv"));
        assert_eq!(complete("/tmp/scores.tsv"), Path::new("/tmp/scores.tsv"));
        assert_eq!(complete("/tmp/scores.bak"), Path::new("/tmp/scores.bak"));
    }

    #[test]
    fn an_untitled_document_is_never_called_saved() {
        let file = Location::from(PathBuf::from("/tmp/a.csv"));
        let untitled = Location::untitled(Format::Csv, |_| false);

        assert_eq!(file.saved_state(false), "saved");
        assert_eq!(untitled.saved_state(false), "not saved yet");
        assert_eq!(untitled.saved_state(true), "unsaved changes");
    }
}
