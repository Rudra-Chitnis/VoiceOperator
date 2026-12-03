use serde::Deserialize;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

pub const DEFAULT_RESULT_LIMIT: usize = 20;
pub const MAX_RESULT_LIMIT: usize = 100;
const MAX_LOCAL_SCAN_ENTRIES: usize = 250_000;
const MAX_LOCAL_SCAN_DURATION: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct FileSearchResult {
    pub name: String,
    pub path: String,
    pub is_directory: bool,
    pub size: u64,
    #[serde(default)]
    pub drive: String,
    #[serde(default)]
    pub malformed: bool,
    #[serde(default)]
    pub malformed_path: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSearchPage {
    pub results: Vec<FileSearchResult>,
    /// True when UFFS returned an additional raw row beyond the display limit.
    /// Some invalid/stale rows may have been dropped, so this deliberately means
    /// "more indexed matches may exist," not an exact total.
    pub may_have_more: bool,
    pub limit: usize,
    pub scope: String,
}

impl FileSearchPage {
    pub fn new(results: Vec<FileSearchResult>, may_have_more: bool, limit: usize) -> Self {
        Self {
            results,
            may_have_more,
            limit,
            scope: "drives currently indexed and loaded by the local UFFS service".into(),
        }
    }
}

/// Search the drives currently indexed and loaded by UFFS. UFFS is an MFT/index
/// search, so a row is retained only when its current path still exists and
/// agrees with the indexed file/directory type.
pub fn search_files(
    pattern: &str,
    extensions: &[String],
    requested_limit: usize,
) -> Result<FileSearchPage, String> {
    let limit = requested_limit.clamp(1, MAX_RESULT_LIMIT);
    let mut command = Command::new("uffs");
    command
        .arg(pattern)
        .arg("--format")
        .arg("json")
        .arg("--limit")
        .arg((limit + 1).to_string());
    if !extensions.is_empty() {
        command.arg("--ext").arg(extensions.join(","));
        command.arg("--files-only");
    }

    let output = match command.output() {
        Ok(output) => output,
        Err(error) => {
            eprintln!("UFFS unavailable ({error}); using the local-library search fallback.");
            return search_local_libraries(pattern, extensions, limit);
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        eprintln!(
            "UFFS search failed ({}); using the local-library search fallback.",
            stderr.trim()
        );
        return search_local_libraries(pattern, extensions, limit);
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut raw_results = Vec::new();
    for line in stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let result: FileSearchResult =
            serde_json::from_str(line).map_err(|e| format!("Failed to parse UFFS result: {e}"))?;
        raw_results.push(result);
    }
    let mut page = retain_current_results(raw_results, limit);
    page.scope = uffs_scope_description();
    Ok(page)
}

fn uffs_scope_description() -> String {
    let status = Command::new("uffs").arg("--daemon").arg("status").output();
    if let Ok(status) = status {
        let text = String::from_utf8_lossy(&status.stdout);
        if let Some(line) = text
            .lines()
            .find(|line| line.trim_start().starts_with("Drives:"))
        {
            return format!(
                "UFFS scope reported by its daemon: {} (drive letters are not exposed by this status output)",
                line.trim().trim_start_matches("Drives:").trim()
            );
        }
    }
    "drives currently indexed and loaded by the local UFFS service; exact drive coverage could not be queried".into()
}

fn search_local_libraries(
    pattern: &str,
    extensions: &[String],
    limit: usize,
) -> Result<FileSearchPage, String> {
    let roots = local_search_roots();
    if roots.is_empty() {
        return Err("UFFS is unavailable and no local library search roots were found. Set VOICEOPERATOR_SEARCH_ROOTS to one or more folders.".into());
    }
    search_local_roots(&roots, pattern, extensions, limit)
}

fn search_local_roots(
    roots: &[PathBuf],
    pattern: &str,
    extensions: &[String],
    limit: usize,
) -> Result<FileSearchPage, String> {
    let mut pending = roots.to_vec();
    let mut results = Vec::new();
    let mut scanned = 0usize;
    let mut capped = false;
    let started = Instant::now();
    while let Some(directory) = pending.pop() {
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(_) => continue,
        };
        for entry in entries.flatten() {
            scanned += 1;
            if scanned >= MAX_LOCAL_SCAN_ENTRIES || started.elapsed() >= MAX_LOCAL_SCAN_DURATION {
                capped = true;
                break;
            }
            let path = entry.path();
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(_) => continue,
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if !name.starts_with('.')
                    && !matches!(
                        name.as_str(),
                        "appdata"
                            | "windows"
                            | "$recycle.bin"
                            | "system volume information"
                            | "node_modules"
                            | ".git"
                    )
                {
                    pending.push(path);
                }
                continue;
            }
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(_) => continue,
            };
            if !extensions.is_empty()
                && !path.extension().is_some_and(|extension| {
                    extensions
                        .iter()
                        .any(|wanted| extension.eq_ignore_ascii_case(wanted))
                })
            {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if !wildcard_matches(pattern, &name) {
                continue;
            }
            let drive = path
                .components()
                .next()
                .map(|component| {
                    component
                        .as_os_str()
                        .to_string_lossy()
                        .trim_end_matches(['\\', '/'])
                        .to_string()
                })
                .unwrap_or_default();
            results.push(FileSearchResult {
                name,
                path: path.to_string_lossy().into_owned(),
                is_directory: false,
                size: metadata.len(),
                drive,
                malformed: false,
                malformed_path: false,
            });
        }
        if capped {
            break;
        }
    }
    results.sort_by(|a, b| a.path.to_lowercase().cmp(&b.path.to_lowercase()));
    let mut page = retain_current_results(results, limit);
    page.may_have_more |= capped;
    page.scope = format!(
        "local folders: {} ({} entries scanned{})",
        roots
            .iter()
            .map(|root| root.to_string_lossy())
            .collect::<Vec<_>>()
            .join(", "),
        scanned,
        if capped {
            "; scan safety cap reached"
        } else {
            ""
        }
    );
    Ok(page)
}

fn local_search_roots() -> Vec<PathBuf> {
    if let Some(configured) = std::env::var_os("VOICEOPERATOR_SEARCH_ROOTS") {
        return std::env::split_paths(&configured)
            .filter(|path| path.is_dir())
            .collect();
    }
    let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from) else {
        return Vec::new();
    };
    [
        "Desktop",
        "Documents",
        "Downloads",
        "Pictures",
        "Music",
        "Videos",
        "OneDrive",
    ]
    .into_iter()
    .map(|folder| profile.join(folder))
    .filter(|path| path.is_dir())
    .collect()
}

fn wildcard_matches(pattern: &str, value: &str) -> bool {
    let pattern: Vec<char> = pattern.to_lowercase().chars().collect();
    let value: Vec<char> = value.to_lowercase().chars().collect();
    let (mut p, mut v, mut star, mut retry) = (0usize, 0usize, None, 0usize);
    while v < value.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == value[v]) {
            p += 1;
            v += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            p += 1;
            retry = v;
        } else if let Some(star_index) = star {
            p = star_index + 1;
            retry += 1;
            v = retry;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

fn retain_current_results(
    raw_results: Vec<FileSearchResult>,
    requested_limit: usize,
) -> FileSearchPage {
    let limit = requested_limit.clamp(1, MAX_RESULT_LIMIT);
    let may_have_more = raw_results.len() > limit;
    let mut seen = HashSet::new();
    let mut results = Vec::new();
    for result in raw_results {
        if !is_noise_result(&result.path)
            && let Some(key) = validated_result_key(&result)
        {
            if seen.insert(key) {
                results.push(result);
                if results.len() == limit {
                    break;
                }
            }
        }
    }

    FileSearchPage::new(results, may_have_more, limit)
}

fn is_noise_result(path: &str) -> bool {
    let normalized = path.replace('/', "\\").to_lowercase();
    [
        "\\windows\\prefetch\\",
        "\\windows\\temp\\",
        "\\$recycle.bin\\",
        "\\system volume information\\",
        "\\appdata\\local\\temp\\",
        "\\appdata\\local\\crashdumps\\",
        "\\appdata\\local\\microsoft\\windows\\wer\\",
        "\\programdata\\microsoft\\windows\\wer\\",
    ]
    .iter()
    .any(|fragment| normalized.contains(fragment))
}

/// Validate a stored UFFS record again immediately before opening it.
pub fn validate_result(result: &FileSearchResult) -> Result<PathBuf, String> {
    validated_result_key(result)
        .map(|_| PathBuf::from(&result.path))
        .ok_or_else(|| format!("Search result is no longer available: {}", result.path))
}

fn validated_result_key(result: &FileSearchResult) -> Option<String> {
    if result.malformed || result.malformed_path {
        return None;
    }
    let path = Path::new(&result.path);
    if !path.is_absolute() || has_alternate_stream_suffix(&result.path) {
        return None;
    }
    let metadata = path.metadata().ok()?;
    if metadata.is_dir() != result.is_directory {
        return None;
    }
    if !result.is_directory && metadata.len() != result.size {
        return None;
    }
    let name = path.file_name()?.to_string_lossy();
    if !name.eq_ignore_ascii_case(&result.name) {
        return None;
    }
    let canonical = path.canonicalize().ok()?;
    Some(canonical.to_string_lossy().to_lowercase())
}

fn has_alternate_stream_suffix(path: &str) -> bool {
    let after_drive = path.get(2..).unwrap_or(path);
    after_drive.contains(':')
}

pub fn print_results(page: &FileSearchPage, label: &str) {
    println!(
        "Search coverage: {}. This is not a whole-machine guarantee.",
        page.scope
    );
    if page.results.is_empty() {
        println!("No current files or folders matched {label} in the reported search scope.");
        if page.may_have_more {
            println!("Some indexed results were unavailable; refine the search and try again.");
        }
        return;
    }

    println!(
        "\nFound {} current result(s) for {label}:",
        page.results.len()
    );
    if page.may_have_more {
        if page.limit >= MAX_RESULT_LIMIT {
            println!(
                "Showing at most {} results; more matches may exist. Refine the search to narrow the results.",
                page.limit
            );
        } else {
            println!(
                "Showing at most {} results; more matches may exist. Say or type 'show more' to expand the list, or refine the search.",
                page.limit
            );
        }
    }
    for (index, result) in page.results.iter().enumerate() {
        let kind = if result.is_directory {
            "Folder"
        } else {
            "File"
        };
        println!("\n{}. [{kind}] {}", index + 1, result.name);
        println!("   Path: {}", result.path);
        if !result.is_directory {
            println!("   Size: {} bytes", result.size);
        }
    }
    println!("\nSay or type a result number or unique filename, or say 'cancel'.");
}

#[cfg(test)]
mod tests {
    use super::*;

    static TEMP_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn temp_dir() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "voiceoperator-file-search-test-{}-{}",
            std::process::id(),
            TEMP_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn file_results_require_current_matching_absolute_paths() {
        let root = temp_dir();
        let file = root.join("report.pdf");
        std::fs::write(&file, b"fixture").unwrap();
        let good = FileSearchResult {
            name: "report.pdf".into(),
            path: file.to_string_lossy().into_owned(),
            is_directory: false,
            size: 7,
            drive: String::new(),
            malformed: false,
            malformed_path: false,
        };
        assert!(validate_result(&good).is_ok());

        let mut wrong_name = good.clone();
        wrong_name.name = "other.pdf".into();
        assert!(validate_result(&wrong_name).is_err());
        let mut wrong_kind = good.clone();
        wrong_kind.is_directory = true;
        assert!(validate_result(&wrong_kind).is_err());
        let mut stale_size = good.clone();
        stale_size.size += 1;
        assert!(validate_result(&stale_size).is_err());
        let mut malformed = good.clone();
        malformed.malformed = true;
        assert!(validate_result(&malformed).is_err());
        let mut missing = good;
        missing.path = root.join("gone.pdf").to_string_lossy().into_owned();
        missing.name = "gone.pdf".into();
        assert!(validate_result(&missing).is_err());

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn result_page_preserves_order_limit_and_more_indicator() {
        let item = |name: &str| FileSearchResult {
            name: name.into(),
            path: format!("C:\\{name}"),
            is_directory: false,
            size: 0,
            drive: "C".into(),
            malformed: false,
            malformed_path: false,
        };
        let page = FileSearchPage::new(vec![item("b"), item("a")], true, 2);
        assert_eq!(page.results[0].name, "b");
        assert_eq!(page.results[1].name, "a");
        assert!(page.may_have_more);
    }

    #[test]
    fn local_fallback_searches_only_configured_roots_and_reports_scope() {
        let root = temp_dir();
        let nested = root.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("invoice-final.PDF"), b"fixture").unwrap();
        std::fs::write(nested.join("invoice.txt"), b"fixture").unwrap();
        let page =
            search_local_roots(&[root.clone()], "*invoice*.pdf*", &["pdf".into()], 10).unwrap();
        assert_eq!(page.results.len(), 1);
        assert_eq!(page.results[0].name, "invoice-final.PDF");
        assert!(page.scope.contains(&root.to_string_lossy().to_string()));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn local_wildcard_matching_is_case_insensitive_without_changing_filename() {
        assert!(wildcard_matches("*front.pdf*", "Front.PDF"));
        assert!(!wildcard_matches("*.csv", "CSV findings.txt"));
        assert!(is_noise_result(r"C:\Windows\Prefetch\voiceoperator.pf"));
        assert!(!is_noise_result(
            r"C:\Users\Ana\Documents\voiceoperator.txt"
        ));
    }

    #[test]
    fn result_retention_deduplicates_valid_paths_and_applies_clamped_limit() {
        let root = temp_dir();
        let first = root.join("first.pdf");
        let second = root.join("second.pdf");
        std::fs::write(&first, b"one").unwrap();
        std::fs::write(&second, b"two").unwrap();
        let first_result = FileSearchResult {
            name: "first.pdf".into(),
            path: first.to_string_lossy().into_owned(),
            is_directory: false,
            size: 3,
            drive: String::new(),
            malformed: false,
            malformed_path: false,
        };
        let second_result = FileSearchResult {
            name: "second.pdf".into(),
            path: second.to_string_lossy().into_owned(),
            is_directory: false,
            size: 3,
            drive: String::new(),
            malformed: false,
            malformed_path: false,
        };
        let page =
            retain_current_results(vec![first_result.clone(), first_result, second_result], 0);
        assert_eq!(page.limit, 1);
        assert_eq!(page.results.len(), 1);
        assert_eq!(page.results[0].name, "first.pdf");
        assert!(page.may_have_more);

        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    #[ignore = "requires the local UFFS daemon and indexed Windows drives"]
    fn live_uffs_search_and_extension_filter_smoke_test() {
        let broad = search_files("*VoiceOperator*", &[], 5).unwrap();
        assert!(!broad.results.is_empty());
        assert!(
            broad
                .results
                .iter()
                .all(|result| Path::new(&result.path).exists())
        );

        let pdf = search_files("*.pdf", &["pdf".into()], 5).unwrap();
        assert!(pdf.results.iter().all(|result| {
            !result.is_directory
                && Path::new(&result.path)
                    .extension()
                    .is_some_and(|extension| {
                        extension.to_string_lossy().eq_ignore_ascii_case("pdf")
                    })
        }));
    }
}
