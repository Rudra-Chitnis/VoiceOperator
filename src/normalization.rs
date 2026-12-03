use std::fmt;
use std::ops::Range;

/// Lossless source text plus a comparison-only view. Use `original` for display
/// and all path or filename operations; `matching` must never reconstruct or
/// execute a filesystem path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextViews {
    /// Exact input. This is authoritative for paths and filenames.
    pub original: String,
    /// Case/whitespace comparison form; never a filesystem value.
    pub matching: String,
}

impl TextViews {
    pub fn new(input: &str) -> Self {
        Self {
            original: input.to_string(),
            matching: matching_view(input),
        }
    }
}

/// Lowercases and collapses whitespace for comparisons while preserving all
/// punctuation, filename characters, quotes, and path separators.
pub fn matching_view(input: &str) -> String {
    input
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Compact comparison form for application names only. Never use it to rewrite
/// or compare filesystem paths or filenames.
pub fn compact_app_name(input: &str) -> String {
    input
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|ch| ch.is_alphanumeric())
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestAction {
    LaunchApplication,
    SearchFiles,
    OpenPath,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityKind {
    ApplicationName,
    FileName,
    FileExtension,
    FileTypeFilter,
    FolderPath,
    /// Explicit file or folder path whose interpretation remains filesystem-owned.
    FileSystemPath,
}

/// Error validating a half-open UTF-8 byte span against its source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpanError {
    Reversed {
        start: usize,
        end: usize,
    },
    OutOfBounds {
        start: usize,
        end: usize,
        length: usize,
    },
    NotCharBoundary {
        offset: usize,
    },
    TextMismatch,
    OffsetOverflow,
}

impl fmt::Display for SpanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reversed { start, end } => write!(f, "span start {start} exceeds end {end}"),
            Self::OutOfBounds { start, end, length } => {
                write!(f, "span {start}..{end} exceeds source length {length}")
            }
            Self::NotCharBoundary { offset } => {
                write!(f, "span offset {offset} is not a UTF-8 character boundary")
            }
            Self::TextMismatch => write!(f, "span text does not match the entity's raw text"),
            Self::OffsetOverflow => write!(f, "span offset arithmetic overflowed"),
        }
    }
}

impl std::error::Error for SpanError {}

/// Validated half-open UTF-8 byte offsets into a specific source string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSpan {
    start: usize,
    end: usize,
}

impl TextSpan {
    pub fn new(source: &str, start: usize, end: usize) -> Result<Self, SpanError> {
        if start > end {
            return Err(SpanError::Reversed { start, end });
        }
        if end > source.len() {
            return Err(SpanError::OutOfBounds {
                start,
                end,
                length: source.len(),
            });
        }
        if !source.is_char_boundary(start) {
            return Err(SpanError::NotCharBoundary { offset: start });
        }
        if !source.is_char_boundary(end) {
            return Err(SpanError::NotCharBoundary { offset: end });
        }
        Ok(Self { start, end })
    }

    pub fn start(&self) -> usize {
        self.start
    }

    pub fn end(&self) -> usize {
        self.end
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestEntity {
    kind: EntityKind,
    /// Exact source text for this entity; do not replace it with a match view.
    raw_text: String,
    /// Optional canonical comparison text, distinct from `raw_text`.
    normalized_text: Option<String>,
    /// Optional source span, when the extractor can identify it without loss.
    source_span: Option<TextSpan>,
    /// Whether matching quote delimiters were present around this source entity.
    quoted: bool,
}

impl RequestEntity {
    pub fn new(kind: EntityKind, raw_text: impl Into<String>) -> Self {
        Self {
            kind,
            raw_text: raw_text.into(),
            normalized_text: None,
            source_span: None,
            quoted: false,
        }
    }

    pub fn with_source_span(mut self, source: &str, span: TextSpan) -> Result<Self, SpanError> {
        let selected = source
            .get(span.start..span.end)
            .ok_or(SpanError::TextMismatch)?;
        if selected != self.raw_text {
            return Err(SpanError::TextMismatch);
        }
        self.source_span = Some(span);
        Ok(self)
    }

    pub fn with_normalized_text(mut self, normalized_text: impl Into<String>) -> Self {
        self.normalized_text = Some(normalized_text.into());
        self
    }

    pub fn with_quoted(mut self, quoted: bool) -> Self {
        self.quoted = quoted;
        self
    }

    pub fn kind(&self) -> EntityKind {
        self.kind
    }

    pub fn raw_text(&self) -> &str {
        &self.raw_text
    }

    pub fn normalized_text(&self) -> Option<&str> {
        self.normalized_text.as_deref()
    }

    pub fn source_span(&self) -> Option<&TextSpan> {
        self.source_span.as_ref()
    }

    pub fn is_quoted(&self) -> bool {
        self.quoted
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedRequest {
    action: RequestAction,
    /// Exact original utterance or typed command.
    raw_text: String,
    entities: Vec<RequestEntity>,
}

impl ParsedRequest {
    pub fn new(
        action: RequestAction,
        raw_text: impl Into<String>,
        entities: Vec<RequestEntity>,
    ) -> Result<Self, SpanError> {
        let raw_text = raw_text.into();
        for entity in &entities {
            if let Some(span) = entity.source_span() {
                let selected = raw_text
                    .get(span.start..span.end)
                    .ok_or(SpanError::TextMismatch)?;
                if selected != entity.raw_text() {
                    return Err(SpanError::TextMismatch);
                }
            }
        }
        Ok(Self {
            action,
            raw_text,
            entities,
        })
    }

    pub fn action(&self) -> RequestAction {
        self.action
    }

    pub fn raw_text(&self) -> &str {
        &self.raw_text
    }

    pub fn entities(&self) -> &[RequestEntity] {
        &self.entities
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileExtension {
    Doc,
    Docx,
    Pdf,
    Xls,
    Xlsx,
    Ppt,
    Pptx,
    Txt,
    Csv,
    Jpg,
    Jpeg,
    Png,
}

impl FileExtension {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Doc => "doc",
            Self::Docx => "docx",
            Self::Pdf => "pdf",
            Self::Xls => "xls",
            Self::Xlsx => "xlsx",
            Self::Ppt => "ppt",
            Self::Pptx => "pptx",
            Self::Txt => "txt",
            Self::Csv => "csv",
            Self::Jpg => "jpg",
            Self::Jpeg => "jpeg",
            Self::Png => "png",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtensionForm {
    Written,
    Spoken,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileNameParts {
    /// Exact entity input, retained even when a recognized extension is split.
    raw_text: String,
    /// Original filename portion, preserving punctuation and spacing.
    file_name: String,
    extension: Option<FileExtension>,
    /// Range within `raw_text` covering the written suffix or spoken letters.
    extension_span: Option<Range<usize>>,
    extension_form: Option<ExtensionForm>,
}

impl FileNameParts {
    fn unchanged(raw_text: &str) -> Self {
        Self {
            raw_text: raw_text.to_string(),
            file_name: raw_text.to_string(),
            extension: None,
            extension_span: None,
            extension_form: None,
        }
    }

    pub fn raw_text(&self) -> &str {
        &self.raw_text
    }

    pub fn file_name(&self) -> &str {
        &self.file_name
    }

    pub fn extension(&self) -> Option<FileExtension> {
        self.extension
    }

    pub fn extension_span(&self) -> Option<Range<usize>> {
        self.extension_span.clone()
    }

    pub fn extension_form(&self) -> Option<ExtensionForm> {
        self.extension_form
    }

    /// Makes source-validated entities from an entity span in the full request.
    /// Both the outer span and all derived offsets are checked against `source`.
    pub fn entities(
        &self,
        source: &str,
        entity_span: &TextSpan,
    ) -> Result<Vec<RequestEntity>, SpanError> {
        let source_entity = source
            .get(entity_span.start..entity_span.end)
            .ok_or(SpanError::TextMismatch)?;
        if source_entity != self.raw_text {
            return Err(SpanError::TextMismatch);
        }

        let file_end = entity_span
            .start
            .checked_add(self.file_name.len())
            .ok_or(SpanError::OffsetOverflow)?;
        let filename_span = TextSpan::new(source, entity_span.start, file_end)?;
        let filename = RequestEntity::new(EntityKind::FileName, self.file_name.clone())
            .with_source_span(source, filename_span)?;
        let mut entities = vec![filename];
        if let (Some(extension), Some(span)) = (self.extension, &self.extension_span) {
            let raw_extension = self
                .raw_text
                .get(span.clone())
                .ok_or(SpanError::TextMismatch)?;
            let extension_start = entity_span
                .start
                .checked_add(span.start)
                .ok_or(SpanError::OffsetOverflow)?;
            let extension_end = entity_span
                .start
                .checked_add(span.end)
                .ok_or(SpanError::OffsetOverflow)?;
            let extension_span = TextSpan::new(source, extension_start, extension_end)?;
            let entity = RequestEntity::new(EntityKind::FileExtension, raw_extension)
                .with_source_span(source, extension_span)?
                .with_normalized_text(extension.as_str());
            entities.push(entity);
        }
        Ok(entities)
    }
}

/// Splits a supported extension from an already-extracted filename entity.
/// This intentionally does not parse arbitrary utterances or paths. Spoken
/// forms are recognized only after a terminal " dot " boundary and only when
/// the suffix exactly matches a supported spelling.
pub fn split_file_extension(raw_text: &str) -> FileNameParts {
    if raw_text.is_empty() || raw_text.contains(['\\', '/', ':', '"', '\'', '`']) {
        return FileNameParts::unchanged(raw_text);
    }

    if let Some((stem, suffix)) = raw_text.rsplit_once('.') {
        if !stem.trim().is_empty() {
            if let Some(extension) = written_extension(suffix) {
                let suffix_start = raw_text.len() - suffix.len();
                return FileNameParts {
                    raw_text: raw_text.to_string(),
                    file_name: stem.to_string(),
                    extension: Some(extension),
                    extension_span: Some(suffix_start..raw_text.len()),
                    extension_form: Some(ExtensionForm::Written),
                };
            }
        }
    }

    let trimmed_end = raw_text.trim_end_matches(char::is_whitespace).len();
    let candidate = &raw_text[..trimmed_end];
    for (start, _) in candidate.char_indices() {
        let marker_end = start + " dot ".len();
        let Some(marker) = candidate[start..].get(.." dot ".len()) else {
            continue;
        };
        if marker.eq_ignore_ascii_case(" dot ") {
            let Some(stem) = candidate.get(..start) else {
                continue;
            };
            let Some(suffix) = candidate.get(marker_end..) else {
                continue;
            };
            if !stem.trim().is_empty() {
                if let Some(extension) = spoken_extension(suffix) {
                    return FileNameParts {
                        raw_text: raw_text.to_string(),
                        file_name: stem.to_string(),
                        extension: Some(extension),
                        extension_span: Some(marker_end..trimmed_end),
                        extension_form: Some(ExtensionForm::Spoken),
                    };
                }
            }
        }
    }

    FileNameParts::unchanged(raw_text)
}

fn written_extension(value: &str) -> Option<FileExtension> {
    match value.to_ascii_lowercase().as_str() {
        "doc" => Some(FileExtension::Doc),
        "docx" => Some(FileExtension::Docx),
        "pdf" => Some(FileExtension::Pdf),
        "xls" => Some(FileExtension::Xls),
        "xlsx" => Some(FileExtension::Xlsx),
        "ppt" => Some(FileExtension::Ppt),
        "pptx" => Some(FileExtension::Pptx),
        "txt" => Some(FileExtension::Txt),
        "csv" => Some(FileExtension::Csv),
        "jpg" => Some(FileExtension::Jpg),
        "jpeg" => Some(FileExtension::Jpeg),
        "png" => Some(FileExtension::Png),
        _ => None,
    }
}

fn spoken_extension(value: &str) -> Option<FileExtension> {
    match value.to_ascii_lowercase().as_str() {
        "doc" | "d o c" => Some(FileExtension::Doc),
        "docx" | "d o c x" => Some(FileExtension::Docx),
        "pdf" | "p d f" => Some(FileExtension::Pdf),
        "xls" | "x l s" => Some(FileExtension::Xls),
        "xlsx" | "x l s x" => Some(FileExtension::Xlsx),
        "ppt" | "p p t" => Some(FileExtension::Ppt),
        "pptx" | "p p t x" => Some(FileExtension::Pptx),
        "txt" | "t x t" => Some(FileExtension::Txt),
        "csv" | "c s v" => Some(FileExtension::Csv),
        "jpg" | "j p g" => Some(FileExtension::Jpg),
        "jpeg" | "j p e g" => Some(FileExtension::Jpeg),
        "png" | "p n g" => Some(FileExtension::Png),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_view_preserves_raw_input_and_normalizes_case_and_whitespace() {
        let views = TextViews::new("  Google\t  Chrome  ");
        assert_eq!(views.original, "  Google\t  Chrome  ");
        assert_eq!(views.matching, "google chrome");
    }

    #[test]
    fn compact_view_is_explicitly_for_app_names() {
        assert_eq!(compact_app_name("Google-Chrome 2"), "googlechrome2");
    }

    #[test]
    fn comparison_view_keeps_filename_punctuation_and_path_separators() {
        let source = r"  C:\Users\Ana\budget_v2 (final)-Q3.report.PDF  ";
        let views = TextViews::new(source);
        assert_eq!(views.original, source);
        assert_eq!(
            views.matching,
            r"c:\users\ana\budget_v2 (final)-q3.report.pdf"
        );
    }

    #[test]
    fn request_keeps_quoted_and_explicit_path_text_exactly() {
        let raw = r#"open "C:\Users\Ana\Q3.report.PDF""#;
        let path = r#""C:\Users\Ana\Q3.report.PDF""#;
        let path_span = TextSpan::new(raw, 5, raw.len()).unwrap();
        let path_entity = RequestEntity::new(EntityKind::FolderPath, path)
            .with_source_span(raw, path_span)
            .unwrap();
        let request = ParsedRequest::new(RequestAction::OpenPath, raw, vec![path_entity]).unwrap();
        assert_eq!(request.raw_text(), raw);
        assert_eq!(request.entities()[0].raw_text(), path);
        assert!(split_file_extension(path).extension.is_none());
        assert!(
            split_file_extension(r"C:\Users\Ana\Q3.report.PDF")
                .extension
                .is_none()
        );
    }

    #[test]
    fn text_span_rejects_reversed_out_of_bounds_and_non_boundary_offsets() {
        let source = "A📄B";
        assert!(matches!(
            TextSpan::new(source, 3, 1),
            Err(SpanError::Reversed { .. })
        ));
        assert!(matches!(
            TextSpan::new(source, 0, source.len() + 1),
            Err(SpanError::OutOfBounds { .. })
        ));
        assert!(matches!(
            TextSpan::new(source, 2, 5),
            Err(SpanError::NotCharBoundary { offset: 2 })
        ));
        assert!(matches!(
            TextSpan::new(source, 1, 2),
            Err(SpanError::NotCharBoundary { offset: 2 })
        ));
    }

    #[test]
    fn entities_and_requests_reject_spans_from_different_source_text() {
        let original = "Find invoice.pdf";
        let other = "Open report.pdf";
        let span = TextSpan::new(other, 5, other.len()).unwrap();
        let entity = RequestEntity::new(EntityKind::FileName, "report.pdf");
        assert_eq!(
            entity.clone().with_source_span(original, span.clone()),
            Err(SpanError::TextMismatch)
        );

        let entity = RequestEntity::new(EntityKind::FileName, "report.pdf")
            .with_source_span(other, span)
            .unwrap();
        assert_eq!(
            ParsedRequest::new(RequestAction::SearchFiles, original, vec![entity]),
            Err(SpanError::TextMismatch)
        );
    }

    #[test]
    fn spans_around_multibyte_text_select_exact_original_bytes() {
        let source = "📄 Find report dot p d f";
        let start = source.find("report").unwrap();
        let span = TextSpan::new(source, start, source.len()).unwrap();
        let parts = split_file_extension("report dot p d f");
        let entities = parts.entities(source, &span).unwrap();
        for entity in &entities {
            let source_span = entity.source_span().unwrap();
            assert_eq!(
                source.get(source_span.start()..source_span.end()),
                Some(entity.raw_text())
            );
        }
        assert_eq!(entities[1].normalized_text(), Some("pdf"));
    }

    #[test]
    fn written_extensions_are_case_insensitive_and_preserve_stem() {
        for (lowercase, uppercase, extension) in [
            ("docx", "DOCX", FileExtension::Docx),
            ("pdf", "PDF", FileExtension::Pdf),
            ("xlsx", "XLSX", FileExtension::Xlsx),
            ("pptx", "PPTX", FileExtension::Pptx),
            ("txt", "TXT", FileExtension::Txt),
            ("csv", "CSV", FileExtension::Csv),
            ("jpg", "JPG", FileExtension::Jpg),
            ("jpeg", "JPEG", FileExtension::Jpeg),
            ("png", "PNG", FileExtension::Png),
        ] {
            for suffix in [lowercase, uppercase] {
                let input = format!("report.{suffix}");
                let parts = split_file_extension(&input);
                assert_eq!(parts.file_name(), "report");
                assert_eq!(parts.extension(), Some(extension));
                assert_eq!(parts.extension_form(), Some(ExtensionForm::Written));
                assert_eq!(parts.raw_text(), input);
            }
        }
    }

    #[test]
    fn supported_spoken_extension_forms_are_bounded_to_terminal_dot_entity() {
        for (input, expected) in [
            ("report dot d o c x", FileExtension::Docx),
            ("report dot p d f", FileExtension::Pdf),
            ("report dot x l s x", FileExtension::Xlsx),
            ("report dot p p t x", FileExtension::Pptx),
            ("report dot t x t", FileExtension::Txt),
            ("report dot c s v", FileExtension::Csv),
            ("report dot j p g", FileExtension::Jpg),
            ("report dot j p e g", FileExtension::Jpeg),
            ("report dot p n g", FileExtension::Png),
        ] {
            let parts = split_file_extension(input);
            assert_eq!(parts.file_name(), "report", "{input}");
            assert_eq!(parts.extension(), Some(expected), "{input}");
            assert_eq!(
                parts.extension_form(),
                Some(ExtensionForm::Spoken),
                "{input}"
            );
            assert_eq!(parts.raw_text(), input, "{input}");
        }

        let uppercase_marker = split_file_extension("report DOT D O C X");
        assert_eq!(uppercase_marker.file_name(), "report");
        assert_eq!(uppercase_marker.extension(), Some(FileExtension::Docx));
    }

    #[test]
    fn spoken_and_written_forms_preserve_complex_file_names() {
        for (input, expected_name, expected_ext, form) in [
            (
                "budget_v2 (final).xlsx",
                "budget_v2 (final)",
                FileExtension::Xlsx,
                ExtensionForm::Written,
            ),
            (
                "Q3.report.pdf",
                "Q3.report",
                FileExtension::Pdf,
                ExtensionForm::Written,
            ),
            (
                "release-v2.4 (signed).TXT",
                "release-v2.4 (signed)",
                FileExtension::Txt,
                ExtensionForm::Written,
            ),
            (
                "budget_v2 (final) dot x l s x",
                "budget_v2 (final)",
                FileExtension::Xlsx,
                ExtensionForm::Spoken,
            ),
            (
                "report dot d o c",
                "report",
                FileExtension::Doc,
                ExtensionForm::Spoken,
            ),
            (
                "report dot x l s",
                "report",
                FileExtension::Xls,
                ExtensionForm::Spoken,
            ),
            (
                "report dot p p t",
                "report",
                FileExtension::Ppt,
                ExtensionForm::Spoken,
            ),
        ] {
            let parts = split_file_extension(input);
            assert_eq!(parts.file_name(), expected_name);
            assert_eq!(parts.extension(), Some(expected_ext));
            assert_eq!(parts.extension_form(), Some(form));
            assert_eq!(parts.raw_text(), input);
        }
    }

    #[test]
    fn only_exact_supported_terminal_extensions_are_interpreted() {
        for input in [
            "report dot d o c s",
            "report dot p d f extra",
            "report dot p n g y",
            "report.docsx",
        ] {
            let parts = split_file_extension(input);
            assert_eq!(parts.file_name(), input, "{input}");
            assert_eq!(parts.extension(), None, "{input}");
            assert_eq!(parts.raw_text(), input, "{input}");
        }
    }

    #[test]
    fn trailing_whitespace_on_written_extension_is_preserved_conservatively() {
        let input = "report.DOCX ";
        let parts = split_file_extension(input);
        assert_eq!(parts.raw_text(), input);
        assert_eq!(parts.file_name(), input);
        assert_eq!(parts.extension(), None);
    }

    #[test]
    fn literal_or_nonterminal_dot_phrases_are_not_rewritten() {
        for input in ["\"notes dot pdf\"", "notes about dot pdf and png"] {
            let parts = split_file_extension(input);
            assert_eq!(parts.raw_text(), input);
            assert_eq!(parts.file_name(), input);
            assert_eq!(parts.extension(), None);
        }
    }

    #[test]
    fn invalid_internal_extension_ranges_return_errors_without_slicing_panics() {
        let parts = FileNameParts {
            raw_text: "report.pdf".into(),
            file_name: "report".into(),
            extension: Some(FileExtension::Pdf),
            extension_span: Some(0..usize::MAX),
            extension_form: Some(ExtensionForm::Written),
        };
        let source = "Find report.pdf";
        let span = TextSpan::new(source, 5, source.len()).unwrap();
        assert_eq!(parts.entities(source, &span), Err(SpanError::TextMismatch));
    }

    #[test]
    fn entities_keep_kinds_raw_text_and_source_spans() {
        let input = "Find report dot d o c x";
        let filename_start = input.find("report").unwrap();
        let parts = split_file_extension("report dot d o c x");
        let filename_span = TextSpan::new(input, filename_start, input.len()).unwrap();
        let entities = parts.entities(input, &filename_span).unwrap();
        assert_eq!(entities[0].kind(), EntityKind::FileName);
        assert_eq!(entities[0].raw_text(), "report");
        assert_eq!(
            entities[0]
                .source_span()
                .map(|span| (span.start(), span.end())),
            Some((5, 11))
        );
        assert_eq!(entities[1].kind(), EntityKind::FileExtension);
        assert_eq!(entities[1].raw_text(), "d o c x");
        assert_eq!(entities[1].normalized_text(), Some("docx"));
        assert_eq!(
            entities[1]
                .source_span()
                .map(|span| (span.start(), span.end())),
            Some((16, input.len()))
        );
    }
}
