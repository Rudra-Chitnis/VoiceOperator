use crate::discovery::{AppCatalog, ExplainableResolution, MatchCandidate, ResolutionKind};
use crate::normalization::{
    EntityKind, FileNameParts, ParsedRequest, RequestAction, RequestEntity, SpanError, TextSpan,
    compact_app_name, split_file_extension,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestSource {
    Typed,
    Voice,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessingOutcome {
    ApplicationResolved(MatchCandidate),
    ApplicationNeedsClarification(ExplainableResolution),
    ApplicationSuggestions(ExplainableResolution),
    ApplicationNotFound,
    FileSearch {
        query: String,
        extensions: Vec<String>,
    },
    ExplicitPath,
    ExtractionFailure {
        reason: &'static str,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessedRequest {
    pub request: ParsedRequest,
    pub outcome: ProcessingOutcome,
}

const TYPED_APP_PREFIXES: &[&str] = &[
    "please open ",
    "can you open ",
    "could you open ",
    "would you open ",
    "i want you to open ",
    "i want to open ",
    "i would like to open ",
    "i'd like to open ",
    "please launch ",
    "can you launch ",
    "could you launch ",
    "would you launch ",
    "i want to launch ",
    "i would like to launch ",
    "i'd like to launch ",
    "please start ",
    "can you start ",
    "could you start ",
    "would you start ",
    "i want to start ",
    "i would like to start ",
    "i'd like to start ",
    "please run ",
    "can you run ",
    "could you run ",
    "would you run ",
    "i want to run ",
    "i would like to run ",
    "i'd like to run ",
    "open ",
    "launch ",
    "start ",
    "run ",
];
const VOICE_APP_PREFIXES: &[&str] = &[
    "please ",
    "can you ",
    "could you ",
    "would you ",
    "i want you to ",
    "i want to ",
    "i would like to ",
    "i'd like to ",
    "please launch ",
    "please start ",
    "please run ",
    "can you launch ",
    "could you launch ",
    "would you launch ",
    "can you start ",
    "could you start ",
    "would you start ",
    "can you run ",
    "could you run ",
    "would you run ",
    "open ",
    "launch ",
    "start ",
    "run ",
];

const TYPED_FILE_PREFIXES: &[&str] = &[
    "please search for all ",
    "can you search for all ",
    "could you search for all ",
    "would you search for all ",
    "please find all ",
    "can you find all ",
    "could you find all ",
    "would you find all ",
    "please show me all ",
    "can you show me all ",
    "could you show me all ",
    "would you show me all ",
    "please search for ",
    "can you search for ",
    "could you search for ",
    "would you search for ",
    "please find ",
    "can you find ",
    "could you find ",
    "would you find ",
    "please show me ",
    "can you show me ",
    "could you show me ",
    "would you show me ",
    "i want to find ",
    "i would like to find ",
    "i'd like to find ",
    "i want to search for ",
    "i would like to search for ",
    "i'd like to search for ",
    "search for all files named ",
    "search for all files ",
    "search for all ",
    "show me all files named ",
    "show me all files ",
    "show me all ",
    "find all files named ",
    "find all files ",
    "find all ",
    "find my files for ",
    "find my ",
    "search for files named ",
    "search for file named ",
    "search my files for ",
    "search files for ",
    "search for ",
    "find files named ",
    "find a file called ",
    "find file called ",
    "find files matching ",
    "find files for ",
    "find file ",
    "find files ",
    "find ",
    "locate file ",
    "locate ",
];
const VOICE_FILE_PREFIXES: &[&str] = &[
    "i would like to find ",
    "i'd like to find ",
    "i want to find ",
    "i would like to search ",
    "i'd like to search ",
    "i want to search ",
    "please search for all files named ",
    "can you search for all files named ",
    "could you search for all files named ",
    "would you search for all files named ",
    "search for all files named ",
    "search for all files ",
    "search for all ",
    "please show me all files named ",
    "show me all files named ",
    "show me all files ",
    "show me all ",
    "please find all files named ",
    "find all files named ",
    "find all files ",
    "find all ",
    "find my files for ",
    "find my ",
    "please ",
    "can you ",
    "could you ",
    "would you ",
    "search for files named ",
    "search for file named ",
    "search my files for ",
    "search files for ",
    "search for ",
    "find files named ",
    "find a file called ",
    "find file called ",
    "find files matching ",
    "find files for ",
    "find file ",
    "find files ",
    "find a file ",
    "find the file ",
    "find ",
    "locate file ",
    "locate the file ",
    "locate ",
];
const ALL_QUOTE_MARKS: &[char] = &['"', '\'', '`'];
const TYPED_FILE_QUOTE_MARKS: &[char] = &['"', '\''];

#[derive(Debug, Clone)]
struct ExtractedRange {
    span: std::ops::Range<usize>,
    quoted: bool,
}

pub fn process_application_request(
    raw: &str,
    source: RequestSource,
    load_catalog: impl FnOnce() -> AppCatalog,
) -> Result<ProcessedRequest, SpanError> {
    let prefixes = match source {
        RequestSource::Typed => TYPED_APP_PREFIXES,
        RequestSource::Voice => VOICE_APP_PREFIXES,
    };
    let range = extract_entity_range(
        raw,
        prefixes,
        ALL_QUOTE_MARKS,
        false,
        source == RequestSource::Typed,
    )
    .filter(|range| !range.span.is_empty());
    let (request, query, extraction_failed) = match range {
        Some(range) => {
            let query = raw.get(range.span.clone()).ok_or(SpanError::TextMismatch)?;
            let entity = make_entity(raw, range.span, EntityKind::ApplicationName)?
                .with_quoted(range.quoted)
                .with_normalized_text(compact_app_name(query));
            let request = ParsedRequest::new(RequestAction::LaunchApplication, raw, vec![entity])?;
            (request, query, false)
        }
        None => (
            ParsedRequest::new(RequestAction::LaunchApplication, raw, Vec::new())?,
            "",
            true,
        ),
    };

    if extraction_failed {
        return Ok(ProcessedRequest {
            request,
            outcome: ProcessingOutcome::ExtractionFailure {
                reason: "application name could not be extracted",
            },
        });
    }
    let resolution = load_catalog().resolve_explainable(query);
    let outcome = outcome_from_resolution(resolution);
    Ok(ProcessedRequest { request, outcome })
}

pub fn has_application_request_prefix(raw: &str, source: RequestSource) -> bool {
    let prefixes = match source {
        RequestSource::Typed => TYPED_APP_PREFIXES,
        RequestSource::Voice => VOICE_APP_PREFIXES,
    };
    let trimmed = raw.trim_start();
    prefixes.iter().any(|prefix| {
        trimmed
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    })
}

/// Identifies a concrete file-search verb before allowing the voice file
/// extractor's polite lead-in patterns. Generic phrases such as "please open"
/// must never be treated as file searches merely because they are polite.
pub fn has_file_search_request_prefix(raw: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "please find ",
        "can you find ",
        "could you find ",
        "would you find ",
        "please search ",
        "can you search ",
        "could you search ",
        "would you search ",
        "i want to find ",
        "i would like to find ",
        "i'd like to find ",
        "i want to search ",
        "i would like to search ",
        "i'd like to search ",
        "please show me ",
        "can you show me ",
        "could you show me ",
        "would you show me ",
        "find ",
        "search ",
        "locate ",
        "show me ",
    ];
    let trimmed = raw.trim_start();
    PREFIXES.iter().any(|prefix| {
        trimmed
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    })
}

pub fn process_file_search_request(
    raw: &str,
    source: RequestSource,
) -> Result<Option<ProcessedRequest>, SpanError> {
    let (prefixes, strip_sentence_punctuation) = match source {
        RequestSource::Typed => (TYPED_FILE_PREFIXES, false),
        RequestSource::Voice => (VOICE_FILE_PREFIXES, true),
    };
    let quote_marks = match source {
        RequestSource::Typed => TYPED_FILE_QUOTE_MARKS,
        RequestSource::Voice => ALL_QUOTE_MARKS,
    };
    let Some(range) = extract_entity_range(
        raw,
        prefixes,
        quote_marks,
        strip_sentence_punctuation,
        source == RequestSource::Typed,
    ) else {
        return Ok(None);
    };
    let raw_query = raw.get(range.span.clone()).ok_or(SpanError::TextMismatch)?;
    if raw_query.is_empty() {
        return Ok(Some(ProcessedRequest {
            request: ParsedRequest::new(RequestAction::SearchFiles, raw, Vec::new())?,
            outcome: ProcessingOutcome::ExtractionFailure {
                reason: "file-search query could not be extracted",
            },
        }));
    }

    if is_file_system_path(raw_query) {
        let entity = make_entity(raw, range.span, EntityKind::FileSystemPath)?;
        let query = wildcard_query(raw_query);
        let request = ParsedRequest::new(RequestAction::SearchFiles, raw, vec![entity])?;
        return Ok(Some(ProcessedRequest {
            request,
            outcome: ProcessingOutcome::FileSearch {
                query,
                extensions: Vec::new(),
            },
        }));
    }

    let spoken_docs_filter = (source == RequestSource::Voice && !range.quoted)
        .then(|| spoken_docs_file_type(raw_query))
        .flatten();
    let type_pattern = (!range.quoted)
        .then(|| file_type_filter(raw_query))
        .flatten();
    let (query_text, extensions, entities) =
        if let Some((name_span, filter_span)) = spoken_docs_filter {
            let name_start = range
                .span
                .start
                .checked_add(name_span.start)
                .ok_or(SpanError::OffsetOverflow)?;
            let name_end = range
                .span
                .start
                .checked_add(name_span.end)
                .ok_or(SpanError::OffsetOverflow)?;
            let filter_start = range
                .span
                .start
                .checked_add(filter_span.start)
                .ok_or(SpanError::OffsetOverflow)?;
            let filter_end = range
                .span
                .start
                .checked_add(filter_span.end)
                .ok_or(SpanError::OffsetOverflow)?;
            let filter = make_entity(raw, filter_start..filter_end, EntityKind::FileTypeFilter)?
                .with_normalized_text("doc,docx");
            let name = make_entity(raw, name_start..name_end, EntityKind::FileName)?;
            (
                name.raw_text().to_string(),
                vec!["doc".into(), "docx".into()],
                vec![filter, name],
            )
        } else if let Some(filter) = type_pattern {
            let filter_start = range
                .span
                .start
                .checked_add(filter.type_span.start)
                .ok_or(SpanError::OffsetOverflow)?;
            let filter_end = range
                .span
                .start
                .checked_add(filter.type_span.end)
                .ok_or(SpanError::OffsetOverflow)?;
            let entity = make_entity(raw, filter_start..filter_end, EntityKind::FileTypeFilter)?
                .with_normalized_text(filter.extensions.join(","));
            let mut entities = vec![entity];
            if let Some(filename_span) = filter.filename_span {
                let filename_start = range
                    .span
                    .start
                    .checked_add(filename_span.start)
                    .ok_or(SpanError::OffsetOverflow)?;
                let filename_end = range
                    .span
                    .start
                    .checked_add(filename_span.end)
                    .ok_or(SpanError::OffsetOverflow)?;
                entities.push(make_entity(
                    raw,
                    filename_start..filename_end,
                    EntityKind::FileName,
                )?);
            }
            (filter.pattern, filter.extensions, entities)
        } else {
            let parts = split_file_extension(raw_query);
            if range.quoted
                && parts.extension_form() == Some(crate::normalization::ExtensionForm::Spoken)
            {
                (
                    raw_query.to_string(),
                    Vec::new(),
                    vec![make_entity(raw, range.span, EntityKind::FileName)?.with_quoted(true)],
                )
            } else {
                let entities = parts
                    .entities(raw, &TextSpan::new(raw, range.span.start, range.span.end)?)?
                    .into_iter()
                    .map(|entity| entity.with_quoted(range.quoted))
                    .collect();
                let query_text = search_text_from_parts(&parts);
                let extensions = parts
                    .extension()
                    .map(|extension| vec![extension.as_str().to_string()])
                    .unwrap_or_default();
                (query_text, extensions, entities)
            }
        };
    let query = wildcard_query(&query_text);
    let request = ParsedRequest::new(RequestAction::SearchFiles, raw, entities)?;
    Ok(Some(ProcessedRequest {
        request,
        outcome: ProcessingOutcome::FileSearch { query, extensions },
    }))
}

/// Recognizes an explicit open request as a file search only when the entity
/// has a supported file extension or a supported file-type phrase. This keeps
/// ordinary application names such as "Calculator" on the app resolver path.
pub fn process_open_file_request(
    raw: &str,
    source: RequestSource,
) -> Result<Option<ProcessedRequest>, SpanError> {
    const OPEN_PREFIXES: &[&str] = &[
        "please open ",
        "can you open ",
        "could you open ",
        "would you open ",
        "i want you to open ",
        "i want to open ",
        "i would like to open ",
        "i'd like to open ",
        "open ",
    ];
    let range = extract_entity_range(
        raw,
        OPEN_PREFIXES,
        ALL_QUOTE_MARKS,
        source == RequestSource::Voice,
        source == RequestSource::Typed,
    );
    let Some(range) = range.filter(|range| !range.span.is_empty()) else {
        return Ok(None);
    };
    let raw_query = raw.get(range.span.clone()).ok_or(SpanError::TextMismatch)?;
    if is_file_system_path(raw_query) {
        return Ok(None);
    }
    let type_filter = (!range.quoted)
        .then(|| file_type_filter(raw_query))
        .flatten();
    if type_filter
        .as_ref()
        .is_some_and(|filter| filter.filename_span.is_none() && !has_file_kind_noun(raw_query))
    {
        return Ok(None);
    }
    let (query, extensions, entities) = if let Some(filter) = type_filter {
        let type_start = range
            .span
            .start
            .checked_add(filter.type_span.start)
            .ok_or(SpanError::OffsetOverflow)?;
        let type_end = range
            .span
            .start
            .checked_add(filter.type_span.end)
            .ok_or(SpanError::OffsetOverflow)?;
        let filter_entity = make_entity(raw, type_start..type_end, EntityKind::FileTypeFilter)?
            .with_normalized_text(filter.extensions.join(","));
        let mut entities = vec![filter_entity];
        if let Some(name_span) = filter.filename_span {
            let name_start = range
                .span
                .start
                .checked_add(name_span.start)
                .ok_or(SpanError::OffsetOverflow)?;
            let name_end = range
                .span
                .start
                .checked_add(name_span.end)
                .ok_or(SpanError::OffsetOverflow)?;
            entities.push(make_entity(
                raw,
                name_start..name_end,
                EntityKind::FileName,
            )?);
        }
        (filter.pattern, filter.extensions, entities)
    } else {
        let parts = split_file_extension(raw_query);
        if range.quoted
            && parts.extension_form() == Some(crate::normalization::ExtensionForm::Spoken)
        {
            return Ok(None);
        }
        let Some(extension) = parts.extension() else {
            return Ok(None);
        };
        let entities = parts
            .entities(raw, &TextSpan::new(raw, range.span.start, range.span.end)?)?
            .into_iter()
            .map(|entity| entity.with_quoted(range.quoted))
            .collect();
        let query = wildcard_query(&search_text_from_parts(&parts));
        (query, vec![extension.as_str().to_string()], entities)
    };
    let request = ParsedRequest::new(RequestAction::SearchFiles, raw, entities)?;
    Ok(Some(ProcessedRequest {
        request,
        outcome: ProcessingOutcome::FileSearch { query, extensions },
    }))
}

fn has_file_kind_noun(query: &str) -> bool {
    let normalized = query.to_lowercase();
    [
        "file",
        "document",
        "doc",
        "docs",
        "spreadsheet",
        "presentation",
        "image",
    ]
    .iter()
    .any(|noun| {
        normalized
            .split_whitespace()
            .any(|word| word == *noun || word == format!("{noun}s"))
    })
}

pub fn process_explicit_path(
    raw: &str,
    prefix: &str,
    action: RequestAction,
) -> Result<Option<ProcessedRequest>, SpanError> {
    let Some(range) = extract_entity_range(raw, &[prefix], &[], false, true) else {
        return Ok(None);
    };
    if range.span.is_empty() {
        return Ok(Some(ProcessedRequest {
            request: ParsedRequest::new(action, raw, Vec::new())?,
            outcome: ProcessingOutcome::ExtractionFailure {
                reason: "path could not be extracted",
            },
        }));
    }
    let kind =
        if prefix.eq_ignore_ascii_case("open folder ") || prefix.eq_ignore_ascii_case("go to ") {
            EntityKind::FolderPath
        } else {
            EntityKind::FileSystemPath
        };
    let entity = make_entity(raw, range.span, kind)?;
    let request = ParsedRequest::new(action, raw, vec![entity])?;
    Ok(Some(ProcessedRequest {
        request,
        outcome: ProcessingOutcome::ExplicitPath,
    }))
}

#[cfg(test)]
pub fn resolved_candidate(outcome: &ProcessingOutcome) -> Option<&MatchCandidate> {
    match outcome {
        ProcessingOutcome::ApplicationResolved(candidate) => Some(candidate),
        _ => None,
    }
}

#[cfg(test)]
pub fn file_search_query(outcome: &ProcessingOutcome) -> Option<&str> {
    match outcome {
        ProcessingOutcome::FileSearch { query, .. } => Some(query),
        _ => None,
    }
}

fn outcome_from_resolution(resolution: ExplainableResolution) -> ProcessingOutcome {
    match resolution.kind {
        ResolutionKind::NoMatch => ProcessingOutcome::ApplicationNotFound,
        ResolutionKind::FuzzySuggestions => ProcessingOutcome::ApplicationSuggestions(resolution),
        ResolutionKind::Ambiguous | ResolutionKind::UniquePrefix => {
            ProcessingOutcome::ApplicationNeedsClarification(resolution)
        }
        ResolutionKind::CanonicalExact
        | ResolutionKind::CompactExact
        | ResolutionKind::CatalogAlias
        | ResolutionKind::CuratedAlias => resolution
            .candidates
            .into_iter()
            .next()
            .map(ProcessingOutcome::ApplicationResolved)
            .unwrap_or(ProcessingOutcome::ApplicationNotFound),
    }
}

pub fn fuzzy_suggestion_message(resolution: &ExplainableResolution) -> String {
    let suggestions = resolution
        .candidates
        .iter()
        .map(|candidate| {
            format!(
                "{} (edit distance {})",
                candidate.app.name,
                candidate.evidence.fuzzy_distance.unwrap_or(0)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "No safe exact application match was found. Possible names: {suggestions}. Repeat the full application name to request it."
    )
}

fn extract_entity_range(
    raw: &str,
    prefixes: &[&str],
    quote_marks: &[char],
    strip_sentence_punctuation: bool,
    require_prefix: bool,
) -> Option<ExtractedRange> {
    let mut start = raw.len() - raw.trim_start().len();
    let mut end = raw.trim_end().len();
    loop {
        let remaining = raw.get(start..end)?;
        let matched = prefixes.iter().find(|prefix| {
            remaining
                .get(..prefix.len())
                .is_some_and(|part| part.eq_ignore_ascii_case(prefix))
        });
        let Some(prefix) = matched else {
            break;
        };
        start = start.checked_add(prefix.len())?;
        while raw
            .get(start..end)?
            .chars()
            .next()
            .is_some_and(char::is_whitespace)
        {
            start = start.checked_add(raw[start..end].chars().next()?.len_utf8())?;
        }
    }

    if require_prefix && start == raw.len() - raw.trim_start().len() {
        return None;
    }
    let mut quoted = false;
    while start < end {
        let ch = raw.get(start..end)?.chars().next()?;
        if ch.is_whitespace() || quote_marks.contains(&ch) {
            quoted |= quote_marks.contains(&ch);
            start = start.checked_add(ch.len_utf8())?;
        } else {
            break;
        }
    }
    while start < end {
        let ch = raw.get(start..end)?.chars().next_back()?;
        if ch.is_whitespace() || quote_marks.contains(&ch) {
            quoted |= quote_marks.contains(&ch);
            end = end.checked_sub(ch.len_utf8())?;
        } else {
            break;
        }
    }
    if strip_sentence_punctuation {
        while start < end {
            let ch = raw.get(start..end)?.chars().next_back()?;
            if matches!(ch, '.' | ',' | '!' | '?') {
                end = end.checked_sub(ch.len_utf8())?;
            } else {
                break;
            }
        }
        // Strip whitespace immediately preceding sentence punctuation using
        // character indices, never a guessed byte offset.
        loop {
            let Some((idx, ch)) = raw.get(start..end)?.char_indices().next_back() else {
                break;
            };
            if ch.is_whitespace() {
                end = start.checked_add(idx)?;
            } else {
                break;
            }
        }
        // Sentence punctuation may follow the closing quote (`"name".`).
        // Re-apply the quote trim after punctuation so the entity span covers
        // the quoted content, while retaining that provenance separately.
        while start < end {
            let ch = raw.get(start..end)?.chars().next_back()?;
            if ch.is_whitespace() || quote_marks.contains(&ch) {
                quoted |= quote_marks.contains(&ch);
                end = end.checked_sub(ch.len_utf8())?;
            } else {
                break;
            }
        }
    }
    (start <= end).then_some(ExtractedRange {
        span: start..end,
        quoted,
    })
}

fn make_entity(
    raw: &str,
    range: std::ops::Range<usize>,
    kind: EntityKind,
) -> Result<RequestEntity, SpanError> {
    let text = raw.get(range.clone()).ok_or(SpanError::TextMismatch)?;
    RequestEntity::new(kind, text)
        .with_source_span(raw, TextSpan::new(raw, range.start, range.end)?)
}

fn search_text_from_parts(parts: &FileNameParts) -> String {
    match (parts.extension_form(), parts.extension()) {
        (Some(crate::normalization::ExtensionForm::Spoken), Some(extension)) => {
            format!("{}.{}", parts.file_name(), extension.as_str())
        }
        _ => parts.raw_text().to_string(),
    }
}

fn wildcard_query(query: &str) -> String {
    if query.contains('*') || query.contains('?') {
        query.to_string()
    } else {
        format!("*{query}*")
    }
}

fn is_file_system_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    value.starts_with('\\')
        || value.starts_with('/')
        || value.starts_with("./")
        || value.starts_with(".\\")
        || value.starts_with("../")
        || value.starts_with("..\\")
        || value.contains('/')
        || value.contains('\\')
        || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FileTypeFilterSpec {
    extensions: Vec<String>,
    pattern: String,
    type_span: std::ops::Range<usize>,
    filename_span: Option<std::ops::Range<usize>>,
}

fn file_type_filter(query: &str) -> Option<FileTypeFilterSpec> {
    let query = query.trim().trim_end_matches(['.', ',', '!', '?']);
    let clause = find_file_name_clause(query);
    let (type_segment, filename_span) = match clause {
        Some((index, delimiter_len)) => {
            let filename_begin = index.checked_add(delimiter_len)?;
            let suffix = query.get(filename_begin..)?;
            let filename = suffix.trim();
            if filename.is_empty() {
                return None;
            }
            let leading = suffix.len() - suffix.trim_start().len();
            let start = filename_begin.checked_add(leading)?;
            let end = start.checked_add(filename.len())?;
            (query.get(..index)?.trim(), Some(start..end))
        }
        None => (query, None),
    };
    let article = ["the ", "a ", "an "].iter().find(|prefix| {
        type_segment
            .get(..prefix.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
    });
    let article_len = article.map_or(0, |value| value.len());
    let type_text = type_segment.get(article_len..)?.trim();
    let type_start = query
        .find(type_segment)?
        .checked_add(article_len)?
        .checked_add(
            type_segment.get(article_len..)?.len()
                - type_segment.get(article_len..)?.trim_start().len(),
        )?;
    let normalized = type_text.to_lowercase();
    let extensions = match normalized.as_str() {
        "pdf" | "pdf file" | "pdf files" | "pdf document" | "pdf documents" => vec!["pdf"],
        "word" | "word file" | "word files" | "word document" | "word documents" | "word docs" => {
            vec!["doc", "docx"]
        }
        "excel" | "excel file" | "excel files" | "excel document" | "excel documents"
        | "excel spreadsheet" | "excel spreadsheets" | "spreadsheet" | "spreadsheets" => {
            vec!["xls", "xlsx"]
        }
        "powerpoint"
        | "powerpoint file"
        | "powerpoint files"
        | "powerpoint document"
        | "powerpoint documents"
        | "powerpoint presentation"
        | "powerpoint presentations"
        | "presentation"
        | "presentations" => vec!["ppt", "pptx"],
        "text" | "text file" | "text files" | "text document" | "text documents" | "txt"
        | "txt file" | "txt files" => vec!["txt"],
        "csv" | "csv file" | "csv files" | "csv document" | "csv documents" => vec!["csv"],
        "jpg" | "jpeg" | "jpg file" | "jpg files" | "jpeg file" | "jpeg files" | "jpeg image"
        | "jpeg images" | "jpg image" | "jpg images" => vec!["jpg", "jpeg"],
        "png" | "png file" | "png files" | "png image" | "png images" => vec!["png"],
        _ => return None,
    };
    let extension_pattern = match extensions.as_slice() {
        [extension] => format!("*.{extension}"),
        ["doc", "docx"] => "*.doc*".into(),
        ["xls", "xlsx"] => "*.xls*".into(),
        ["ppt", "pptx"] => "*.ppt*".into(),
        ["jpg", "jpeg"] => "*".into(),
        _ => "*".into(),
    };
    let type_span = type_start..type_start.checked_add(type_text.len())?;
    let pattern = filename_span
        .as_ref()
        .and_then(|span| query.get(span.clone()))
        .map(wildcard_query)
        .unwrap_or(extension_pattern);
    Some(FileTypeFilterSpec {
        extensions: extensions.into_iter().map(str::to_string).collect(),
        pattern,
        type_span,
        filename_span,
    })
}

/// Some English ASR engines render a spoken `dot docx` suffix as `dot docs`.
/// Keep this correction narrow and voice-only, and search both Word extensions
/// so it does not guess between legacy `.doc` and `.docx` files.
fn spoken_docs_file_type(query: &str) -> Option<(std::ops::Range<usize>, std::ops::Range<usize>)> {
    let end = query.trim_end_matches(['.', ',', '!', '?']).len();
    let query = query.get(..end)?;
    let marker = query.rfind(" dot ")?;
    let filter_start = marker.checked_add(" dot ".len())?;
    if !query.get(filter_start..)?.eq_ignore_ascii_case("docs") {
        return None;
    }
    let filename = query.get(..marker)?.trim_end();
    if filename.is_empty() || is_file_system_path(filename) {
        return None;
    }
    let filename_end = query.get(..marker)?.trim_end().len();
    Some((0..filename_end, filter_start..end))
}

fn find_file_name_clause(query: &str) -> Option<(usize, usize)> {
    for phrase in [" named ", " called "] {
        for (index, _) in query.match_indices(' ') {
            let end = index.checked_add(phrase.len())?;
            if query
                .get(index..end)
                .is_some_and(|candidate| candidate.eq_ignore_ascii_case(phrase))
            {
                return Some((index, phrase.len()));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::{DiscoveredApp, LaunchType};

    fn catalog() -> AppCatalog {
        AppCatalog::from_apps(vec![DiscoveredApp {
            id: String::new(),
            name: "Google Chrome".into(),
            canonical_name: String::new(),
            aliases: vec!["Chrome Browser".into()],
            launch_type: LaunchType::Executable,
            target: r"C:\Apps\chrome.exe".into(),
            app_id: None,
            sources: vec!["test".into()],
        }])
    }

    #[test]
    fn typed_and_voice_app_requests_share_resolution_and_keep_spans() {
        for (raw, source, expected) in [
            (
                "open Chrome Browser",
                RequestSource::Typed,
                "Chrome Browser",
            ),
            (
                "Please open Chrome Browser",
                RequestSource::Voice,
                "Chrome Browser",
            ),
        ] {
            let result = process_application_request(raw, source, catalog).unwrap();
            assert_eq!(result.request.raw_text(), raw);
            let entity = &result.request.entities()[0];
            assert_eq!(entity.raw_text(), expected);
            let span = entity.source_span().unwrap();
            assert_eq!(raw.get(span.start()..span.end()), Some(expected));
            let candidate = resolved_candidate(&result.outcome).unwrap();
            assert_eq!(candidate.app.name, "Google Chrome");
            assert_eq!(candidate.evidence.matched_text, "Chrome Browser");
        }
    }

    #[test]
    fn application_processing_preserves_ambiguous_and_missing_outcomes() {
        let ambiguous = AppCatalog::from_apps(vec![
            app("Google Chrome", r"C:\one.exe"),
            app("Google Chrome Beta", r"C:\two.exe"),
        ]);
        assert!(matches!(
            process_application_request("open Google", RequestSource::Typed, || ambiguous.clone())
                .unwrap()
                .outcome,
            ProcessingOutcome::ApplicationNeedsClarification(_)
        ));
        assert!(matches!(
            process_application_request("open unknown", RequestSource::Typed, || ambiguous.clone())
                .unwrap()
                .outcome,
            ProcessingOutcome::ApplicationNotFound
        ));
        let failed = process_application_request("open ", RequestSource::Typed, || {
            panic!("empty app entity must not load the catalog")
        })
        .unwrap();
        assert!(matches!(
            failed.outcome,
            ProcessingOutcome::ExtractionFailure { .. }
        ));
    }

    #[test]
    fn typed_and_voice_browser_aliases_share_catalog_ambiguity() {
        let catalog = AppCatalog::from_apps(vec![
            app("Google Chrome", r"C:\Apps\chrome.exe"),
            app("Microsoft Edge", r"C:\Apps\msedge.exe"),
        ]);
        for (raw, source) in [
            ("run the browser", RequestSource::Typed),
            ("Can you open the browser", RequestSource::Voice),
        ] {
            let processed = process_application_request(raw, source, || catalog.clone()).unwrap();
            match processed.outcome {
                ProcessingOutcome::ApplicationNeedsClarification(resolution) => {
                    assert_eq!(resolution.kind, ResolutionKind::Ambiguous);
                    assert!(resolution.candidates.iter().all(|candidate| {
                        candidate.evidence.source == crate::discovery::MatchSource::CuratedAlias
                    }));
                }
                other => panic!("expected browser candidates to require clarification: {other:?}"),
            }
        }
    }

    #[test]
    fn file_search_keeps_raw_filename_entities_and_normalizes_only_spoken_suffix() {
        for (raw, expected) in [
            ("find report dot d o c x", "*report.docx*"),
            ("find report.DOCX", "*report.DOCX*"),
            ("find budget_v2 (final).xlsx", "*budget_v2 (final).xlsx*"),
            ("find Q3.report.pdf", "*Q3.report.pdf*"),
        ] {
            let result = process_file_search_request(raw, RequestSource::Typed)
                .unwrap()
                .unwrap();
            assert_eq!(file_search_query(&result.outcome), Some(expected));
            assert_eq!(result.request.raw_text(), raw);
            assert!(result.request.entities().iter().all(|entity| {
                let span = entity.source_span().unwrap();
                raw.get(span.start()..span.end()) == Some(entity.raw_text())
            }));
        }
    }

    #[test]
    fn voice_dot_docs_asr_variant_searches_both_word_file_extensions() {
        let raw = "Find front dot docs";
        let result = process_file_search_request(raw, RequestSource::Voice)
            .unwrap()
            .unwrap();
        assert_eq!(file_search_query(&result.outcome), Some("*front*"));
        assert!(matches!(
            &result.outcome,
            ProcessingOutcome::FileSearch { extensions, .. }
                if extensions == &["doc".to_string(), "docx".to_string()]
        ));
        assert_eq!(result.request.raw_text(), raw);
        assert_eq!(result.request.entities().len(), 2);
        assert_eq!(
            result.request.entities()[0].kind(),
            EntityKind::FileTypeFilter
        );
        assert_eq!(result.request.entities()[0].raw_text(), "docs");
        assert_eq!(
            result.request.entities()[0].normalized_text(),
            Some("doc,docx")
        );
        assert_eq!(result.request.entities()[1].kind(), EntityKind::FileName);
        assert_eq!(result.request.entities()[1].raw_text(), "front");

        let typed = process_file_search_request(raw, RequestSource::Typed)
            .unwrap()
            .unwrap();
        assert_eq!(file_search_query(&typed.outcome), Some("*front dot docs*"));
        assert!(matches!(
            &typed.outcome,
            ProcessingOutcome::FileSearch { extensions, .. } if extensions.is_empty()
        ));
    }

    #[test]
    fn unrecognized_written_docs_suffix_stays_a_literal_filename() {
        let raw = "Find front.docs";
        let result = process_file_search_request(raw, RequestSource::Voice)
            .unwrap()
            .unwrap();
        assert_eq!(file_search_query(&result.outcome), Some("*front.docs*"));
        assert!(matches!(
            &result.outcome,
            ProcessingOutcome::FileSearch { extensions, .. } if extensions.is_empty()
        ));
        assert_eq!(result.request.entities().len(), 1);
        assert_eq!(result.request.entities()[0].kind(), EntityKind::FileName);
        assert_eq!(result.request.entities()[0].raw_text(), "front.docs");
    }

    #[test]
    fn file_search_path_is_retained_as_an_opaque_path_entity() {
        let raw = r"find C:\Users\Ana\Q3.report.PDF";
        let result = process_file_search_request(raw, RequestSource::Typed)
            .unwrap()
            .unwrap();
        assert_eq!(
            file_search_query(&result.outcome),
            Some(r"*C:\Users\Ana\Q3.report.PDF*")
        );
        assert_eq!(result.request.entities().len(), 1);
        assert_eq!(
            result.request.entities()[0].kind(),
            EntityKind::FileSystemPath
        );
        assert_eq!(
            result.request.entities()[0].raw_text(),
            r"C:\Users\Ana\Q3.report.PDF"
        );
    }

    #[test]
    fn literal_words_and_malformed_spoken_extensions_are_not_guessed() {
        for raw in ["find report dot pdf notes", "find report dot p d f x"] {
            let result = process_file_search_request(raw, RequestSource::Typed)
                .unwrap()
                .unwrap();
            let expected = format!("*{}*", &raw[5..]);
            assert_eq!(file_search_query(&result.outcome), Some(expected.as_str()));
        }
    }

    #[test]
    fn quoted_spoken_extension_text_stays_literal_and_retains_quote_provenance() {
        for (raw, source, expected) in [
            (
                r#"find "report dot pdf""#,
                RequestSource::Voice,
                "*report dot pdf*",
            ),
            (
                r#"find "report dot pdf"."#,
                RequestSource::Voice,
                "*report dot pdf*",
            ),
            (
                "find 'report dot pdf'",
                RequestSource::Voice,
                "*report dot pdf*",
            ),
            (
                "find `report dot pdf`",
                RequestSource::Voice,
                "*report dot pdf*",
            ),
            (
                r#"find "report dot pdf""#,
                RequestSource::Typed,
                "*report dot pdf*",
            ),
            (
                "find 'report dot pdf'",
                RequestSource::Typed,
                "*report dot pdf*",
            ),
        ] {
            let result = process_file_search_request(raw, source).unwrap().unwrap();
            assert_eq!(file_search_query(&result.outcome), Some(expected));
            assert_eq!(result.request.raw_text(), raw);
            assert_eq!(result.request.entities().len(), 1);
            let entity = &result.request.entities()[0];
            assert_eq!(entity.kind(), EntityKind::FileName);
            assert!(entity.is_quoted());
            assert_eq!(entity.raw_text(), "report dot pdf");
            assert_eq!(entity.normalized_text(), None);
            let span = entity.source_span().unwrap();
            assert_eq!(raw.get(span.start()..span.end()), Some("report dot pdf"));
        }
    }

    #[test]
    fn typed_backticks_keep_the_legacy_literal_behavior() {
        let raw = "find `report dot pdf`";
        let result = process_file_search_request(raw, RequestSource::Typed)
            .unwrap()
            .unwrap();
        assert_eq!(
            file_search_query(&result.outcome),
            Some("*`report dot pdf`*")
        );
        assert_eq!(result.request.entities()[0].raw_text(), "`report dot pdf`");
        assert!(!result.request.entities()[0].is_quoted());
    }

    #[test]
    fn voice_file_type_phrase_has_a_filter_entity() {
        for (raw, expected) in [
            ("Find PDF files", "*.pdf"),
            ("Find all PDF documents", "*.pdf"),
            ("Find Word documents", "*.doc*"),
            ("Show me all Word documents", "*.doc*"),
            ("Find Excel files", "*.xls*"),
            ("Find Excel spreadsheets", "*.xls*"),
            ("Find PowerPoint files", "*.ppt*"),
            ("Search for PowerPoint presentations", "*.ppt*"),
            ("Find CSV files", "*.csv"),
            ("Search for text files", "*.txt"),
            ("Find JPEG files", "*"),
            ("Find PNG images", "*.png"),
        ] {
            let result = process_file_search_request(raw, RequestSource::Voice)
                .unwrap()
                .unwrap();
            assert_eq!(file_search_query(&result.outcome), Some(expected));
            assert_eq!(result.request.entities().len(), 1);
            let entity = &result.request.entities()[0];
            assert_eq!(entity.kind(), EntityKind::FileTypeFilter);
            let span = entity.source_span().unwrap();
            assert_eq!(raw.get(span.start()..span.end()), Some(entity.raw_text()));
            let normalized_extensions = match raw {
                "Find Word documents" | "Show me all Word documents" => "doc,docx",
                "Find Excel files" | "Find Excel spreadsheets" => "xls,xlsx",
                "Find PowerPoint files" | "Search for PowerPoint presentations" => "ppt,pptx",
                "Find CSV files" => "csv",
                "Search for text files" => "txt",
                "Find JPEG files" => "jpg,jpeg",
                "Find PNG images" => "png",
                _ => "pdf",
            };
            assert_eq!(entity.normalized_text(), Some(normalized_extensions));
            if let ProcessingOutcome::FileSearch { extensions, .. } = &result.outcome {
                assert_eq!(extensions.join(","), normalized_extensions);
            } else {
                panic!("file type phrase should produce file search");
            }
        }
    }

    #[test]
    fn supported_extensions_produce_separate_filename_and_extension_entities() {
        for (extension, spoken) in [
            ("docx", "d o c x"),
            ("pdf", "p d f"),
            ("xlsx", "x l s x"),
            ("pptx", "p p t x"),
            ("txt", "t x t"),
            ("csv", "c s v"),
            ("jpg", "j p g"),
            ("jpeg", "j p e g"),
            ("png", "p n g"),
        ] {
            let raw = format!("find annual report dot {spoken}");
            let result = process_file_search_request(&raw, RequestSource::Voice)
                .unwrap()
                .unwrap();
            assert_eq!(
                file_search_query(&result.outcome),
                Some(format!("*annual report.{extension}*").as_str())
            );
            assert_eq!(result.request.entities().len(), 2, "{extension}");
            assert_eq!(result.request.entities()[0].kind(), EntityKind::FileName);
            assert_eq!(result.request.entities()[0].raw_text(), "annual report");
            assert_eq!(
                result.request.entities()[1].kind(),
                EntityKind::FileExtension
            );
            let span = result.request.entities()[1].source_span().unwrap();
            assert_eq!(raw.get(span.start()..span.end()), Some(spoken));

            let written = format!("find annual report.{extension}");
            let result = process_file_search_request(&written, RequestSource::Typed)
                .unwrap()
                .unwrap();
            assert_eq!(result.request.entities().len(), 2, "{extension}");
            assert_eq!(
                result.request.entities()[1].kind(),
                EntityKind::FileExtension
            );
            assert_eq!(
                result.request.entities()[1].normalized_text(),
                Some(extension)
            );
        }
    }

    #[test]
    fn unicode_whitespace_before_trailing_sentence_punctuation_is_safe() {
        for raw in [
            "Find report\u{3000}.",
            "Find report\u{00a0}!",
            "Find report\u{2003},",
        ] {
            let result = process_file_search_request(raw, RequestSource::Voice)
                .unwrap()
                .unwrap();
            assert_eq!(file_search_query(&result.outcome), Some("*report*"));
            assert_eq!(result.request.entities()[0].raw_text(), "report");
            let span = result.request.entities()[0].source_span().unwrap();
            assert_eq!(raw.get(span.start()..span.end()), Some("report"));
        }
    }

    #[test]
    fn voice_file_search_preserves_legacy_file_type_and_suffix_behavior() {
        for (raw, expected) in [
            ("Find PDF files", "*.pdf"),
            ("Find a file called notes dot p d f", "*notes.pdf*"),
            ("Find report dot d o c", "*report.doc*"),
            ("Find report dot x l s", "*report.xls*"),
            ("Find report dot p p t", "*report.ppt*"),
            ("Search my files for roadmap.", "*roadmap*"),
            ("Look for a file", "*Look for a file*"),
        ] {
            let result = process_file_search_request(raw, RequestSource::Voice)
                .unwrap()
                .unwrap();
            assert_eq!(file_search_query(&result.outcome), Some(expected));
        }
    }

    #[test]
    fn typed_and_voice_file_type_searches_can_include_a_filename() {
        for (raw, source, expected_pattern, expected_extensions, expected_name) in [
            (
                "Find PDF files named invoice",
                RequestSource::Voice,
                "*invoice*",
                vec!["pdf"],
                "invoice",
            ),
            (
                "Find the Word document named Frank",
                RequestSource::Voice,
                "*Frank*",
                vec!["doc", "docx"],
                "Frank",
            ),
            (
                "find Excel files called Budget 2025",
                RequestSource::Typed,
                "*Budget 2025*",
                vec!["xls", "xlsx"],
                "Budget 2025",
            ),
        ] {
            let processed = process_file_search_request(raw, source).unwrap().unwrap();
            match &processed.outcome {
                ProcessingOutcome::FileSearch { query, extensions } => {
                    assert_eq!(query, expected_pattern);
                    assert_eq!(
                        extensions,
                        &expected_extensions
                            .iter()
                            .map(|extension| extension.to_string())
                            .collect::<Vec<_>>()
                    );
                }
                outcome => panic!("unexpected outcome: {outcome:?}"),
            }
            assert!(processed.request.entities().iter().any(|entity| {
                entity.kind() == EntityKind::FileName && entity.raw_text() == expected_name
            }));
            for entity in processed.request.entities() {
                let span = entity.source_span().unwrap();
                assert_eq!(raw.get(span.start()..span.end()), Some(entity.raw_text()));
            }
        }
    }

    #[test]
    fn explicit_open_becomes_file_search_only_for_supported_file_evidence() {
        let raw = "Open the Word document named Frank";
        let processed = process_open_file_request(raw, RequestSource::Voice)
            .unwrap()
            .unwrap();
        assert_eq!(
            processed.outcome,
            ProcessingOutcome::FileSearch {
                query: "*Frank*".into(),
                extensions: vec!["doc".into(), "docx".into()],
            }
        );
        assert!(processed.request.entities().iter().any(|entity| {
            entity.kind() == EntityKind::FileName && entity.raw_text() == "Frank"
        }));
        assert!(
            process_open_file_request("Open Calculator", RequestSource::Voice)
                .unwrap()
                .is_none()
        );
        assert!(
            process_open_file_request(r#"Open "C:\Users\Ana\report.pdf""#, RequestSource::Typed)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn explicit_path_processing_keeps_raw_source_and_path_entity() {
        let raw = r#"open "C:\Users\Ana\Q3.report.PDF""#;
        let processed = process_explicit_path(raw, "open ", RequestAction::OpenPath)
            .unwrap()
            .unwrap();
        assert_eq!(processed.request.raw_text(), raw);
        assert_eq!(processed.outcome, ProcessingOutcome::ExplicitPath);
        let path = &processed.request.entities()[0];
        assert_eq!(path.kind(), EntityKind::FileSystemPath);
        assert_eq!(path.raw_text(), r#""C:\Users\Ana\Q3.report.PDF""#);
        let span = path.source_span().unwrap();
        assert_eq!(raw.get(span.start()..span.end()), Some(path.raw_text()));
    }

    #[test]
    fn explicit_folder_commands_produce_a_folder_entity() {
        for (raw, prefix) in [
            (r"open folder C:\Users\Ana\Reports", "open folder "),
            (r"go to D:\Projects", "go to "),
        ] {
            let processed = process_explicit_path(raw, prefix, RequestAction::OpenPath)
                .unwrap()
                .unwrap();
            let entity = &processed.request.entities()[0];
            assert_eq!(entity.kind(), EntityKind::FolderPath);
            let span = entity.source_span().unwrap();
            assert_eq!(raw.get(span.start()..span.end()), Some(entity.raw_text()));
        }
    }

    fn app(name: &str, target: &str) -> DiscoveredApp {
        DiscoveredApp {
            id: String::new(),
            name: name.into(),
            canonical_name: String::new(),
            aliases: Vec::new(),
            launch_type: LaunchType::Executable,
            target: target.into(),
            app_id: None,
            sources: Vec::new(),
        }
    }
}
