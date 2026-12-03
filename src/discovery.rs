use serde::{Deserialize, Serialize, de::Error as _};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Supplemental user-facing variants. Catalog discovery remains the authority:
/// an alias is usable only when its canonical target exists in the catalog.
const CURATED_APP_ALIASES: &[(&str, &[&str])] = &[
    (
        "Google Chrome",
        &["chrome browser", "browser", "the browser"],
    ),
    ("Visual Studio Code", &["vs code"]),
    (
        "Microsoft Edge",
        &["edge browser", "browser", "the browser"],
    ),
    (
        "Mozilla Firefox",
        &["firefox browser", "browser", "the browser"],
    ),
    ("Brave Browser", &["brave", "browser", "the browser"]),
    ("Opera Browser", &["opera", "browser", "the browser"]),
];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum LaunchType {
    Executable,
    Aumid,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DiscoveredApp {
    pub id: String,
    pub name: String,
    pub canonical_name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub launch_type: LaunchType,
    /// A fully qualified executable path, or an AUMID for packaged apps.
    pub target: String,
    #[serde(default)]
    pub app_id: Option<String>,
    #[serde(default)]
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct AppCatalog {
    pub apps: Vec<DiscoveredApp>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)] // Kept as the M5 compatibility result for external callers.
pub enum Resolution {
    Resolved(DiscoveredApp),
    Ambiguous(Vec<DiscoveredApp>),
    NotFound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionKind {
    CanonicalExact,
    CompactExact,
    CatalogAlias,
    /// Reserved for the curated Rust-side alias table planned for a later phase.
    CuratedAlias,
    UniquePrefix,
    Ambiguous,
    FuzzySuggestions,
    NoMatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchMechanism {
    CanonicalExact,
    CompactExact,
    AliasExact,
    AliasCompactExact,
    Prefix,
    Fuzzy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchSource {
    CanonicalName,
    CatalogAlias,
    /// No producer exists yet; retained for the approved future alias table.
    #[allow(dead_code)]
    CuratedAlias,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchEvidence {
    /// Exact query passed to the resolver.
    pub query: String,
    /// Canonical comparison query used by the matching rules.
    pub normalized_query: String,
    /// Catalog name or alias that produced this candidate.
    pub matched_text: String,
    pub mechanism: MatchMechanism,
    pub source: MatchSource,
    /// Existing deterministic resolver rank; this is not a probability.
    pub rank: u8,
    /// Edit distance for suggestion-only fuzzy candidates; never a probability.
    pub fuzzy_distance: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchCandidate {
    pub app: DiscoveredApp,
    pub evidence: MatchEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplainableResolution {
    pub kind: ResolutionKind,
    pub query: String,
    pub normalized_query: String,
    /// One candidate for a match, tied best candidates for ambiguity, or empty for no match.
    pub candidates: Vec<MatchCandidate>,
}

/// Starts one background discovery pass. Callers get a catalog snapshot when
/// needed; normal startup and microphone initialization do not wait on PowerShell.
#[derive(Clone)]
pub struct AppCatalogLoader {
    result: Arc<(Mutex<Option<AppCatalog>>, Condvar)>,
}

impl AppCatalogLoader {
    pub fn start() -> Self {
        let result = Arc::new((Mutex::new(None), Condvar::new()));
        let worker = Arc::clone(&result);
        thread::spawn(move || {
            let catalog = AppCatalog::discover().unwrap_or_else(|error| {
                eprintln!("Application discovery failed: {error}");
                AppCatalog::default()
            });
            let (lock, ready) = &*worker;
            *lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(catalog);
            ready.notify_all();
        });
        Self { result }
    }

    pub fn wait(&self) -> AppCatalog {
        let (lock, ready) = &*self.result;
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let was_pending = state.is_none();
        let waiting_started = Instant::now();
        while state.is_none() {
            state = ready
                .wait(state)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        if was_pending {
            let waited = waiting_started.elapsed();
            if waited >= Duration::from_millis(1) {
                eprintln!(
                    "Application command waited {:.0} ms for discovery.",
                    waited.as_secs_f64() * 1000.0
                );
            }
        }
        state.as_ref().expect("catalog set before notify").clone()
    }
}

#[derive(Debug, Deserialize)]
struct DiscoveryOutput {
    #[serde(default, deserialize_with = "deserialize_apps")]
    apps: Vec<RawApp>,
    #[serde(default)]
    errors: Vec<String>,
}

fn deserialize_apps<'de, D>(deserializer: D) -> Result<Vec<RawApp>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = serde_json::Value::deserialize(deserializer)?;
    match value {
        serde_json::Value::Null => Ok(Vec::new()),
        serde_json::Value::Array(values) => values
            .into_iter()
            .map(|value| serde_json::from_value(value).map_err(D::Error::custom))
            .collect(),
        value @ serde_json::Value::Object(_) => serde_json::from_value(value)
            .map(|app| vec![app])
            .map_err(D::Error::custom),
        _ => Err(D::Error::custom(
            "application results must be an object or array",
        )),
    }
}

#[derive(Debug, Deserialize)]
struct RawApp {
    name: String,
    target: String,
    launch_type: LaunchType,
    source: String,
    #[serde(default)]
    app_id: Option<String>,
}

impl AppCatalog {
    /// Runs one bounded PowerShell collection pass at startup. The process is
    /// never invoked from a per-command lookup.
    pub fn discover() -> Result<Self, String> {
        let started = Instant::now();
        let mut command = Command::new("powershell.exe");
        command.args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            DISCOVERY_SCRIPT,
        ]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let output = match command.output() {
            Ok(output) => output,
            Err(error) => {
                return Ok(Self::fallback_path(&format!(
                    "PowerShell unavailable: {error}"
                )));
            }
        };
        if !output.status.success() {
            return Ok(Self::fallback_path(&format!(
                "PowerShell discovery failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        let json = String::from_utf8_lossy(&output.stdout);
        let result: DiscoveryOutput = match serde_json::from_str(json.trim()) {
            Ok(result) => result,
            Err(error) => {
                return Ok(Self::fallback_path(&format!(
                    "Malformed discovery output: {error}"
                )));
            }
        };
        for error in result.errors {
            eprintln!("Application discovery source skipped: {error}");
        }
        let catalog = Self::from_raw(result.apps);
        println!(
            "Application discovery loaded {} apps in {:.0} ms.",
            catalog.apps.len(),
            started.elapsed().as_secs_f64() * 1000.0
        );
        Ok(catalog)
    }

    fn from_raw(raw: Vec<RawApp>) -> Self {
        let mut by_identity: HashMap<String, DiscoveredApp> = HashMap::new();
        for item in raw {
            let name = item.name.trim();
            let target = item.target.trim();
            if name.is_empty() || target.is_empty() {
                continue;
            }
            if item.launch_type == LaunchType::Executable && !is_executable_target(target) {
                continue;
            }
            let app_id = item.app_id.filter(|s| !s.trim().is_empty());
            let key = app_id
                .as_ref()
                .map(|id| format!("aumid:{}", normalize(id)))
                .unwrap_or_else(|| format!("exe:{}", normalize_path(target)));
            let canonical_name = canonical_name(name);
            let app = by_identity
                .entry(key.clone())
                .or_insert_with(|| DiscoveredApp {
                    id: key.clone(),
                    name: name.to_string(),
                    canonical_name: canonical_name.clone(),
                    aliases: Vec::new(),
                    launch_type: item.launch_type,
                    target: target.to_string(),
                    app_id: app_id.clone(),
                    sources: Vec::new(),
                });
            add_unique(&mut app.aliases, name.to_string());
            if item.launch_type == LaunchType::Executable {
                if let Some(stem) = Path::new(target).file_stem().and_then(|s| s.to_str()) {
                    add_unique(&mut app.aliases, stem.to_string());
                }
            }
            if app.name != name {
                add_unique(&mut app.aliases, app.name.clone());
            }
            add_unique(&mut app.sources, item.source);
        }
        merge_packaged_executables(&mut by_identity);
        let mut apps: Vec<_> = by_identity.into_values().collect();
        apps.sort_by(|a, b| {
            a.canonical_name
                .cmp(&b.canonical_name)
                .then(a.id.cmp(&b.id))
        });
        Self { apps }
    }

    /// Test and embedding constructor: normalizes records and merges only by
    /// application identity (AUMID or executable path), never by display name.
    pub fn from_apps(apps: Vec<DiscoveredApp>) -> Self {
        let mut by_identity: HashMap<String, DiscoveredApp> = HashMap::new();
        for mut app in apps {
            app.name = app.name.trim().to_string();
            if app.name.is_empty() || app.target.trim().is_empty() {
                continue;
            }
            app.canonical_name = canonical_name(&app.name);
            if app.launch_type == LaunchType::Executable {
                if let Some(stem) = Path::new(&app.target).file_stem().and_then(|s| s.to_str()) {
                    add_unique(&mut app.aliases, stem.to_string());
                }
            }
            app.id = app
                .app_id
                .as_ref()
                .map(|id| format!("aumid:{}", normalize(id)))
                .unwrap_or_else(|| format!("exe:{}", normalize_path(&app.target)));
            let key = app.id.clone();
            if let Some(existing) = by_identity.get_mut(&key) {
                add_unique(&mut existing.aliases, app.name);
                for alias in app.aliases {
                    add_unique(&mut existing.aliases, alias);
                }
                for source in app.sources {
                    add_unique(&mut existing.sources, source);
                }
            } else {
                by_identity.insert(key, app);
            }
        }
        let mut apps: Vec<_> = by_identity.into_values().collect();
        apps.sort_by(|a, b| {
            a.canonical_name
                .cmp(&b.canonical_name)
                .then(a.id.cmp(&b.id))
        });
        Self { apps }
    }

    #[allow(dead_code)] // Typed and voice callers now retain evidence via resolve_explainable.
    pub fn resolve(&self, query: &str) -> Resolution {
        let result = self.resolve_explainable(query);
        match result.kind {
            ResolutionKind::NoMatch => Resolution::NotFound,
            ResolutionKind::FuzzySuggestions => Resolution::NotFound,
            ResolutionKind::Ambiguous => Resolution::Ambiguous(
                result
                    .candidates
                    .into_iter()
                    .map(|candidate| candidate.app)
                    .collect(),
            ),
            _ => result
                .candidates
                .into_iter()
                .next()
                .map(|candidate| Resolution::Resolved(candidate.app))
                .unwrap_or(Resolution::NotFound),
        }
    }

    /// Explains the same deterministic ranking used by `resolve`. This adds
    /// evidence without changing the legacy result or its launch eligibility.
    pub fn resolve_explainable(&self, query: &str) -> ExplainableResolution {
        let original_query = query.trim().trim_matches(['"', '\'', '`']);
        let normalized_query = canonical_name(original_query);
        let query_compact = normalize(&normalized_query);
        let query_length = query_compact.chars().count();
        let mut candidates: Vec<(&DiscoveredApp, MatchEvidence)> = Vec::new();

        if !normalized_query.is_empty() {
            for app in &self.apps {
                let canonical = canonical_name(&app.name);
                let mut best = None;

                if app.name.eq_ignore_ascii_case(original_query) || canonical == normalized_query {
                    consider_match(
                        &mut best,
                        0,
                        MatchMechanism::CanonicalExact,
                        MatchSource::CanonicalName,
                        &app.name,
                        query,
                        &normalized_query,
                    );
                }
                if normalize(&canonical) == query_compact {
                    consider_match(
                        &mut best,
                        1,
                        MatchMechanism::CompactExact,
                        MatchSource::CanonicalName,
                        &app.name,
                        query,
                        &normalized_query,
                    );
                }

                for alias in &app.aliases {
                    let alias_canonical = canonical_name(alias);
                    if alias.eq_ignore_ascii_case(original_query)
                        || alias_canonical == normalized_query
                    {
                        consider_match(
                            &mut best,
                            2,
                            MatchMechanism::AliasExact,
                            MatchSource::CatalogAlias,
                            alias,
                            query,
                            &normalized_query,
                        );
                    }
                    if normalize(&alias_canonical) == query_compact {
                        consider_match(
                            &mut best,
                            3,
                            MatchMechanism::AliasCompactExact,
                            MatchSource::CatalogAlias,
                            alias,
                            query,
                            &normalized_query,
                        );
                    }
                    if query_length >= 3 && alias_canonical.starts_with(&normalized_query) {
                        consider_match(
                            &mut best,
                            5,
                            MatchMechanism::Prefix,
                            MatchSource::CatalogAlias,
                            alias,
                            query,
                            &normalized_query,
                        );
                    }
                }
                for (target_name, aliases) in CURATED_APP_ALIASES {
                    if canonical_name(target_name) != canonical {
                        continue;
                    }
                    for alias in *aliases {
                        let alias_canonical = canonical_name(alias);
                        if alias_canonical == normalized_query {
                            consider_match(
                                &mut best,
                                2,
                                MatchMechanism::AliasExact,
                                MatchSource::CuratedAlias,
                                alias,
                                query,
                                &normalized_query,
                            );
                        }
                        if normalize(&alias_canonical) == query_compact {
                            consider_match(
                                &mut best,
                                3,
                                MatchMechanism::AliasCompactExact,
                                MatchSource::CuratedAlias,
                                alias,
                                query,
                                &normalized_query,
                            );
                        }
                    }
                }
                if query_length >= 3 && canonical.starts_with(&normalized_query) {
                    consider_match(
                        &mut best,
                        4,
                        MatchMechanism::Prefix,
                        MatchSource::CanonicalName,
                        &app.name,
                        query,
                        &normalized_query,
                    );
                }

                if let Some(evidence) = best {
                    candidates.push((app, evidence));
                }
            }
        }

        // Fuzzy candidates are considered only when no exact, alias or prefix
        // candidate exists. They remain suggestions and are never resolved.
        if candidates.is_empty() && query_length >= 5 {
            for app in &self.apps {
                let mut best: Option<MatchEvidence> = None;
                consider_fuzzy_match(
                    &mut best,
                    &app.name,
                    MatchSource::CanonicalName,
                    query,
                    &normalized_query,
                    &query_compact,
                );
                for alias in &app.aliases {
                    consider_fuzzy_match(
                        &mut best,
                        alias,
                        MatchSource::CatalogAlias,
                        query,
                        &normalized_query,
                        &query_compact,
                    );
                }
                for (target_name, aliases) in CURATED_APP_ALIASES {
                    if canonical_name(target_name) == app.canonical_name {
                        for alias in *aliases {
                            consider_fuzzy_match(
                                &mut best,
                                alias,
                                MatchSource::CuratedAlias,
                                query,
                                &normalized_query,
                                &query_compact,
                            );
                        }
                    }
                }
                if let Some(evidence) = best {
                    candidates.push((app, evidence));
                }
            }
        }

        candidates.sort_by_key(|(app, evidence)| (evidence.rank, app.canonical_name.clone()));

        if candidates.is_empty() {
            return ExplainableResolution {
                kind: ResolutionKind::NoMatch,
                query: query.to_string(),
                normalized_query,
                candidates: Vec::new(),
            };
        }

        let best_rank = candidates[0].1.rank;
        candidates.retain(|(_, evidence)| evidence.rank == best_rank);
        let kind = if candidates[0].1.mechanism == MatchMechanism::Fuzzy {
            ResolutionKind::FuzzySuggestions
        } else if candidates.len() > 1 {
            ResolutionKind::Ambiguous
        } else if candidates[0].1.mechanism == MatchMechanism::Prefix {
            ResolutionKind::UniquePrefix
        } else {
            match candidates[0].1.source {
                MatchSource::CuratedAlias => ResolutionKind::CuratedAlias,
                MatchSource::CatalogAlias => ResolutionKind::CatalogAlias,
                MatchSource::CanonicalName => match candidates[0].1.mechanism {
                    MatchMechanism::CanonicalExact => ResolutionKind::CanonicalExact,
                    MatchMechanism::CompactExact => ResolutionKind::CompactExact,
                    MatchMechanism::Prefix => unreachable!("prefix kind handled above"),
                    MatchMechanism::Fuzzy => unreachable!("fuzzy kind handled above"),
                    MatchMechanism::AliasExact | MatchMechanism::AliasCompactExact => {
                        unreachable!("alias evidence must identify an alias source")
                    }
                },
            }
        };
        let candidates = candidates
            .into_iter()
            .map(|(app, evidence)| MatchCandidate {
                app: app.clone(),
                evidence,
            })
            .collect();

        ExplainableResolution {
            kind,
            query: query.to_string(),
            normalized_query,
            candidates,
        }
    }

    fn fallback_path(reason: &str) -> Self {
        eprintln!("Application discovery source unavailable: {reason}");
        let blocked: HashSet<&str> = [
            "cmd",
            "powershell",
            "pwsh",
            "wt",
            "conhost",
            "rundll32",
            "reg",
            "regedit",
            "taskkill",
            "where",
            "whoami",
            "robocopy",
            "curl",
            "ssh",
            "git",
            "python",
            "python3",
            "node",
            "npm",
            "cargo",
            "rustc",
            "wsl",
            "bash",
            "sh",
            "tar",
            "findstr",
            "ping",
            "ipconfig",
            "net",
            "sc",
            "schtasks",
        ]
        .into_iter()
        .collect();
        let apps = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .filter(|dir| !dir.to_string_lossy().to_lowercase().contains("\\windows\\"))
            .flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten().flatten())
            .filter_map(|entry| {
                let path = entry.path();
                let stem = path.file_stem()?.to_string_lossy().to_string();
                let lower = stem.to_lowercase();
                if blocked.contains(lower.as_str())
                    || !is_executable_target(&path.to_string_lossy())
                    || lower.starts_with("unins")
                    || lower.starts_with("setup")
                    || lower.starts_with("update")
                {
                    return None;
                }
                Some(DiscoveredApp {
                    id: String::new(),
                    canonical_name: String::new(),
                    name: stem,
                    aliases: Vec::new(),
                    launch_type: LaunchType::Executable,
                    target: path.to_string_lossy().into_owned(),
                    app_id: None,
                    sources: vec!["path_fallback".into()],
                })
            })
            .collect();
        Self::from_apps(apps)
    }
}

fn consider_match(
    best: &mut Option<MatchEvidence>,
    rank: u8,
    mechanism: MatchMechanism,
    source: MatchSource,
    matched_text: &str,
    query: &str,
    normalized_query: &str,
) {
    if best.as_ref().is_some_and(|current| current.rank <= rank) {
        return;
    }
    *best = Some(MatchEvidence {
        query: query.to_string(),
        normalized_query: normalized_query.to_string(),
        matched_text: matched_text.to_string(),
        mechanism,
        source,
        rank,
        fuzzy_distance: None,
    });
}

fn consider_fuzzy_match(
    best: &mut Option<MatchEvidence>,
    matched_text: &str,
    source: MatchSource,
    query: &str,
    normalized_query: &str,
    compact_query: &str,
) {
    let compact_candidate = normalize(&canonical_name(matched_text));
    let distance = edit_distance(compact_query, &compact_candidate);
    let max_distance = if compact_query.chars().count() >= 8 {
        2
    } else {
        1
    };
    if distance == 0 || distance > max_distance {
        return;
    }
    let rank = 6 + distance as u8;
    if best.as_ref().is_some_and(|current| current.rank <= rank) {
        return;
    }
    *best = Some(MatchEvidence {
        query: query.to_string(),
        normalized_query: normalized_query.to_string(),
        matched_text: matched_text.to_string(),
        mechanism: MatchMechanism::Fuzzy,
        source,
        rank,
        fuzzy_distance: Some(distance),
    });
}

fn edit_distance(left: &str, right: &str) -> usize {
    let left_chars: Vec<char> = left.chars().collect();
    let right_chars: Vec<char> = right.chars().collect();
    if left_chars.is_empty() {
        return right_chars.len();
    }
    if right_chars.is_empty() {
        return left_chars.len();
    }
    let columns = right_chars.len() + 1;
    let mut distances = vec![0usize; (left_chars.len() + 1) * columns];
    for row in 0..=left_chars.len() {
        distances[row * columns] = row;
    }
    for column in 0..=right_chars.len() {
        distances[column] = column;
    }
    for row in 1..=left_chars.len() {
        for column in 1..=right_chars.len() {
            let index = row * columns + column;
            distances[index] = (distances[(row - 1) * columns + column] + 1)
                .min(distances[row * columns + column - 1] + 1)
                .min(
                    distances[(row - 1) * columns + column - 1]
                        + usize::from(left_chars[row - 1] != right_chars[column - 1]),
                );
            // Restricted Damerau-Levenshtein handles an adjacent transposition,
            // a common single-word transcription error.
            if row > 1
                && column > 1
                && left_chars[row - 1] == right_chars[column - 2]
                && left_chars[row - 2] == right_chars[column - 1]
            {
                distances[index] =
                    distances[index].min(distances[(row - 2) * columns + column - 2] + 1);
            }
        }
    }
    distances[left_chars.len() * columns + right_chars.len()]
}

fn add_unique(items: &mut Vec<String>, value: String) {
    if !items.iter().any(|item| item.eq_ignore_ascii_case(&value)) {
        items.push(value);
    }
}

pub fn normalize(value: &str) -> String {
    value
        .chars()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

pub fn canonical_name(value: &str) -> String {
    value
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn package_family_from_path(path: &str) -> Option<String> {
    for component in Path::new(path).components() {
        let component = component.as_os_str().to_str()?;
        let fields: Vec<_> = component.split('_').collect();
        if fields.len() < 5 {
            continue;
        }
        let publisher_id = *fields.last()?;
        if publisher_id.len() != 13 || !publisher_id.bytes().all(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        for version_index in 1..fields.len().saturating_sub(3) {
            let version: Vec<_> = fields[version_index].split('.').collect();
            let is_version = version.len() == 4
                && version
                    .iter()
                    .all(|part| !part.is_empty() && part.bytes().all(|c| c.is_ascii_digit()));
            let architecture = fields[version_index + 1];
            if is_version && matches!(architecture, "x86" | "x64" | "arm" | "arm64" | "neutral") {
                let package_name = fields[..version_index].join("_");
                return Some(format!("{package_name}_{publisher_id}").to_ascii_lowercase());
            }
        }
    }
    None
}

fn merge_packaged_executables(apps: &mut HashMap<String, DiscoveredApp>) {
    let mut registered_by_identity = HashMap::new();
    for (key, app) in apps.iter() {
        if app.launch_type != LaunchType::Aumid {
            continue;
        }
        let Some(app_id) = app.app_id.as_deref() else {
            continue;
        };
        let Some((family, _)) = app_id.split_once('!') else {
            continue;
        };
        registered_by_identity.insert(
            (family.to_ascii_lowercase(), canonical_name(&app.name)),
            key.clone(),
        );
    }

    let mut merges = Vec::new();
    for (key, app) in apps.iter() {
        if app.launch_type != LaunchType::Executable {
            continue;
        }
        let Some(family) = package_family_from_path(&app.target) else {
            continue;
        };
        let identity = (family, canonical_name(&app.name));
        if let Some(registered_key) = registered_by_identity.get(&identity) {
            merges.push((key.clone(), registered_key.clone()));
        }
    }

    for (executable_key, registered_key) in merges {
        let Some(executable) = apps.remove(&executable_key) else {
            continue;
        };
        if let Some(registered) = apps.get_mut(&registered_key) {
            add_unique(&mut registered.aliases, executable.name);
            for alias in executable.aliases {
                add_unique(&mut registered.aliases, alias);
            }
            for source in executable.sources {
                add_unique(&mut registered.sources, source);
            }
        }
    }
}

fn normalize_path(value: &str) -> String {
    let path = Path::new(value);
    path.canonicalize()
        .unwrap_or_else(|_| PathBuf::from(value))
        .to_string_lossy()
        .to_lowercase()
}

pub fn is_executable_target(target: &str) -> bool {
    Path::new(target)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
}

pub fn validate_launch_target(app: &DiscoveredApp) -> Result<(), String> {
    match app.launch_type {
        LaunchType::Executable => {
            let target = Path::new(&app.target);
            if !is_executable_target(&app.target) || !target.is_absolute() || !target.is_file() {
                return Err(format!(
                    "Application executable is missing or invalid: {}",
                    app.target
                ));
            }
        }
        LaunchType::Aumid => {
            let id = app.app_id.as_deref().unwrap_or(&app.target);
            if id.is_empty()
                || id.len() > 128
                || !id.bytes().all(|c| {
                    c.is_ascii_graphic()
                        && !matches!(
                            c,
                            b'"' | b'<' | b'>' | b':' | b'/' | b'|' | b'?' | b'*' | b'%' | b'^'
                        )
                })
                || id.starts_with('\\')
                || id.split('\\').any(|component| component == "..")
            {
                return Err(format!(
                    "Invalid registered application identifier for {}",
                    app.name
                ));
            }
        }
    }
    Ok(())
}

const DISCOVERY_SCRIPT: &str = r#"
$ErrorActionPreference = 'Continue'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$apps = [System.Collections.Generic.List[object]]::new()
$errors = [System.Collections.Generic.List[string]]::new()
function Add-App($name, $target, $type, $source, $appId) {
  if (-not [string]::IsNullOrWhiteSpace($name) -and -not [string]::IsNullOrWhiteSpace($target)) {
    $apps.Add([pscustomobject]@{name=$name.Trim(); target=$target.Trim(); launch_type=$type; source=$source; app_id=$appId})
  }
}
# Start Menu links: extract their target but deliberately discard shortcut arguments.
try {
  $shell = New-Object -ComObject WScript.Shell
  $roots = @([Environment]::GetFolderPath('StartMenu'), [Environment]::GetFolderPath('CommonStartMenu')) | Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -Unique
  foreach ($root in $roots) {
    Get-ChildItem -LiteralPath $root -Filter '*.lnk' -Recurse -File -ErrorAction SilentlyContinue | ForEach-Object {
      try { $link=$shell.CreateShortcut($_.FullName); if ($link.TargetPath -and [IO.Path]::GetExtension($link.TargetPath) -ieq '.exe') { Add-App ([IO.Path]::GetFileNameWithoutExtension($_.Name)) $link.TargetPath 'executable' 'start_menu' $null } } catch { }
    }
  }
} catch { $errors.Add("Start Menu: $($_.Exception.Message)") }
# Windows registered Start applications include packaged apps that have no useful .exe shortcut.
try {
  if (Get-Command Get-StartApps -ErrorAction SilentlyContinue) {
    Get-StartApps | ForEach-Object {
      if ($_.AppID) {
        if ($_.AppID -match '^[A-Za-z]:\\.*(?i:\.exe)$' -and (Test-Path -LiteralPath $_.AppID -PathType Leaf)) {
          Add-App $_.Name $_.AppID 'executable' 'start_apps' $null
        } elseif ($_.AppID -match '^[A-Za-z][A-Za-z0-9.+-]*://') {
          # Protocol handlers are not executable apps in this launch dispatcher.
        } elseif ($_.AppID -match '^[A-Za-z]:\\' -and $_.AppID -notmatch '(?i:\.exe$)') {
          # Start-menu items for documents/settings are not app launch targets.
        } else {
          Add-App $_.Name $_.AppID 'aumid' 'start_apps' $_.AppID
        }
      }
    }
  } else { $errors.Add('Get-StartApps is unavailable') }
} catch { $errors.Add("Get-StartApps: $($_.Exception.Message)") }
# App Paths registration provides a strong executable identity and explicit registration.
foreach ($hive in @('HKCU:', 'HKLM:')) {
  try {
    $base = Join-Path $hive 'Software\Microsoft\Windows\CurrentVersion\App Paths'
    if (Test-Path $base) { Get-ChildItem $base -ErrorAction SilentlyContinue | ForEach-Object {
      try {
        $raw=[string](Get-Item -LiteralPath $_.PSPath).GetValue('')
        $exe=$raw.Trim().Trim('"')
        if ($exe -match '^(.*?\.exe)(?:\s|$)') { $exe=$Matches[1].Trim('"') }
        if ([IO.Path]::GetExtension($exe) -ieq '.exe') { Add-App ([IO.Path]::GetFileNameWithoutExtension($_.PSChildName) -replace '\.exe$','') $exe 'executable' 'app_paths' $null }
      } catch { }
    } }
  } catch { $errors.Add("App Paths $hive`: $($_.Exception.Message)") }
}
# PATH is intentionally limited to non-Windows directories and common command hosts are filtered.
$blocked = @('cmd','powershell','pwsh','wt','conhost','rundll32','reg','regedit','taskkill','where','whoami','robocopy','curl','ssh','git','python','python3','node','npm','cargo','rustc','wsl','bash','sh','tar','findstr','ping','ipconfig','net','sc','schtasks')
try {
  $dirs = $env:Path -split ';' | ForEach-Object { $_.Trim().Trim('"') } | Where-Object { $_ -and (Test-Path -LiteralPath $_) -and ($_ -notmatch '(?i)\\Windows\\') } | Select-Object -Unique
  foreach ($dir in $dirs) {
    try { Get-ChildItem -LiteralPath $dir -Filter '*.exe' -File -ErrorAction SilentlyContinue | ForEach-Object {
      $stem=$_.BaseName.ToLowerInvariant()
      if ($stem -notin $blocked -and $_.Name -notmatch '(?i)^(unins|uninstall|setup|update|crash|werfault)') { Add-App $_.BaseName $_.FullName 'executable' 'path' $null }
    } } catch { }
  }
} catch { $errors.Add("PATH: $($_.Exception.Message)") }
[pscustomobject]@{apps=@($apps); errors=@($errors)} | ConvertTo-Json -Depth 4 -Compress
"#;

#[cfg(test)]
mod tests {
    use super::*;
    fn app(name: &str, target: &str, aliases: &[&str]) -> DiscoveredApp {
        DiscoveredApp {
            id: String::new(),
            name: name.into(),
            canonical_name: String::new(),
            aliases: aliases.iter().map(|s| s.to_string()).collect(),
            launch_type: LaunchType::Executable,
            target: target.into(),
            app_id: None,
            sources: vec!["test".into()],
        }
    }
    #[test]
    fn normalizes_punctuation_and_spacing() {
        assert_eq!(canonical_name("Visual Studio-Code!!"), "visual studio code");
    }
    #[test]
    fn deduplicates_by_path_and_keeps_aliases() {
        let catalog = AppCatalog::from_apps(vec![
            app("Code", r"C:\Apps\code.exe", &[]),
            app("Visual Studio Code", r"c:\apps\CODE.exe", &["VS Code"]),
        ]);
        assert_eq!(catalog.apps.len(), 1);
        assert!(matches!(
            catalog.resolve("VS Code"),
            Resolution::Resolved(_)
        ));
    }
    #[test]
    fn same_name_different_targets_remain_ambiguous() {
        let catalog = AppCatalog::from_apps(vec![
            app("Editor", r"C:\A\editor.exe", &[]),
            app("Editor", r"C:\B\editor.exe", &[]),
        ]);
        assert!(matches!(
            catalog.resolve("editor"),
            Resolution::Ambiguous(_)
        ));
    }
    #[test]
    fn resolves_exact_and_unique_partial_names() {
        let catalog = AppCatalog::from_apps(vec![
            app("Google Chrome", r"C:\Chrome\chrome.exe", &[]),
            app("Steam", r"C:\Steam\steam.exe", &[]),
        ]);
        assert!(matches!(
            catalog.resolve("Google-Chrome"),
            Resolution::Resolved(_)
        ));
        assert!(matches!(catalog.resolve("Chrome"), Resolution::Resolved(_)));
        assert!(matches!(catalog.resolve("Goog"), Resolution::Resolved(_)));
        assert_eq!(catalog.resolve("chromium"), Resolution::NotFound);
    }
    #[test]
    fn weak_prefix_word_match_does_not_resolve() {
        let catalog =
            AppCatalog::from_apps(vec![app("Visual Studio Code", r"C:\Apps\code.exe", &[])]);
        assert_eq!(catalog.resolve("studio"), Resolution::NotFound);
    }

    #[test]
    fn longer_query_never_resolves_to_shorter_application_name() {
        let catalog = AppCatalog::from_apps(vec![app("Chrome", r"C:\Apps\chrome.exe", &[])]);
        assert_eq!(catalog.resolve("Chrome Beta"), Resolution::NotFound);
    }

    #[test]
    fn ambiguous_prefix_and_similar_names_are_conservative() {
        let catalog = AppCatalog::from_apps(vec![
            app("Google Chrome", r"C:\Apps\chrome.exe", &[]),
            app("Google Chrome Beta", r"C:\Apps\chrome-beta.exe", &[]),
        ]);
        assert!(matches!(
            catalog.resolve("Google"),
            Resolution::Ambiguous(_)
        ));
        assert!(matches!(
            catalog.resolve("Google Chrome Beta"),
            Resolution::Resolved(_)
        ));
    }

    #[test]
    fn canonicalization_collisions_remain_ambiguous() {
        let catalog = AppCatalog::from_apps(vec![
            app("Alpha-Beta", r"C:\Apps\one.exe", &[]),
            app("Alpha Beta", r"C:\Apps\two.exe", &[]),
        ]);
        assert!(matches!(
            catalog.resolve("alpha beta"),
            Resolution::Ambiguous(_)
        ));
    }

    #[test]
    fn canonical_name_match_outranks_another_apps_alias() {
        let catalog = AppCatalog::from_apps(vec![
            app("Editor", r"C:\Apps\editor.exe", &[]),
            app("Code Studio", r"C:\Apps\code.exe", &["Editor"]),
        ]);
        match catalog.resolve("Editor") {
            Resolution::Resolved(app) => assert_eq!(app.name, "Editor"),
            other => panic!("Expected canonical exact match, got {other:?}"),
        }
    }

    #[test]
    fn explainable_resolution_reports_canonical_exact_evidence() {
        let catalog = AppCatalog::from_apps(vec![app("Google Chrome", r"C:\Apps\chrome.exe", &[])]);
        let result = catalog.resolve_explainable("Google-Chrome");

        assert_eq!(result.kind, ResolutionKind::CanonicalExact);
        assert_eq!(result.query, "Google-Chrome");
        assert_eq!(result.normalized_query, "google chrome");
        assert_eq!(result.candidates.len(), 1);
        assert_eq!(result.candidates[0].app.name, "Google Chrome");
        assert_eq!(result.candidates[0].evidence.matched_text, "Google Chrome");
        assert_eq!(
            result.candidates[0].evidence.mechanism,
            MatchMechanism::CanonicalExact
        );
        assert_eq!(
            result.candidates[0].evidence.source,
            MatchSource::CanonicalName
        );
        assert_eq!(result.candidates[0].evidence.rank, 0);
    }

    #[test]
    fn explainable_resolution_reports_compact_exact_evidence() {
        let catalog =
            AppCatalog::from_apps(vec![app("Visual Studio Code", r"C:\Apps\code.exe", &[])]);
        let result = catalog.resolve_explainable("visualstudiocode");

        assert_eq!(result.kind, ResolutionKind::CompactExact);
        assert_eq!(
            result.candidates[0].evidence.mechanism,
            MatchMechanism::CompactExact
        );
        assert_eq!(
            result.candidates[0].evidence.matched_text,
            "Visual Studio Code"
        );
        assert_eq!(result.candidates[0].evidence.rank, 1);
    }

    #[test]
    fn explainable_resolution_identifies_existing_catalog_alias() {
        let catalog = AppCatalog::from_apps(vec![app("Editor Suite", r"C:\Apps\editor.exe", &[])]);
        let result = catalog.resolve_explainable("editor");

        assert_eq!(result.kind, ResolutionKind::CatalogAlias);
        assert_eq!(result.candidates[0].app.name, "Editor Suite");
        assert_eq!(result.candidates[0].evidence.matched_text, "editor");
        assert_eq!(
            result.candidates[0].evidence.source,
            MatchSource::CatalogAlias
        );
        assert_eq!(
            result.candidates[0].evidence.mechanism,
            MatchMechanism::AliasExact
        );
        assert_eq!(result.candidates[0].evidence.rank, 2);
    }

    #[test]
    fn explainable_resolution_identifies_compact_catalog_alias_match() {
        let catalog = AppCatalog::from_apps(vec![app(
            "Visual Studio Code",
            r"C:\Apps\code.exe",
            &["VS Code"],
        )]);
        let result = catalog.resolve_explainable("vscode");

        assert_eq!(result.kind, ResolutionKind::CatalogAlias);
        assert_eq!(result.candidates[0].evidence.matched_text, "VS Code");
        assert_eq!(
            result.candidates[0].evidence.mechanism,
            MatchMechanism::AliasCompactExact
        );
        assert_eq!(result.candidates[0].evidence.rank, 3);
    }

    #[test]
    fn curated_browser_alias_uses_discovered_catalog_and_clarifies_multiple_apps() {
        let catalog = AppCatalog::from_apps(vec![
            app("Microsoft Edge", r"C:\Apps\msedge.exe", &[]),
            app("Mozilla Firefox", r"C:\Apps\firefox.exe", &[]),
        ]);
        let result = catalog.resolve_explainable("browser");
        assert_eq!(result.kind, ResolutionKind::Ambiguous);
        assert_eq!(result.candidates.len(), 2);
        assert!(result.candidates.iter().all(|candidate| {
            candidate.evidence.source == MatchSource::CuratedAlias
                && candidate.evidence.mechanism == MatchMechanism::AliasExact
        }));
    }

    #[test]
    fn canonical_exact_match_outranks_curated_aliases() {
        let catalog = AppCatalog::from_apps(vec![
            app("Browser", r"C:\Apps\browser.exe", &[]),
            app("Microsoft Edge", r"C:\Apps\msedge.exe", &[]),
        ]);
        let result = catalog.resolve_explainable("browser");
        assert_eq!(result.kind, ResolutionKind::CanonicalExact);
        assert_eq!(result.candidates.len(), 1);
        assert_eq!(result.candidates[0].app.name, "Browser");
    }

    #[test]
    fn fuzzy_typos_are_suggestions_only_and_explain_distance() {
        let catalog = AppCatalog::from_apps(vec![app("Steam", r"C:\Apps\steam.exe", &[])]);
        let result = catalog.resolve_explainable("Steem");
        assert_eq!(result.kind, ResolutionKind::FuzzySuggestions);
        assert_eq!(result.candidates.len(), 1);
        assert_eq!(result.candidates[0].app.name, "Steam");
        assert_eq!(
            result.candidates[0].evidence.mechanism,
            MatchMechanism::Fuzzy
        );
        assert_eq!(result.candidates[0].evidence.fuzzy_distance, Some(1));
        assert_eq!(catalog.resolve("Steem"), Resolution::NotFound);
    }

    #[test]
    fn fuzzy_candidates_are_not_generated_for_short_or_unrelated_queries() {
        let catalog = AppCatalog::from_apps(vec![app("Steam", r"C:\Apps\steam.exe", &[])]);
        assert_eq!(
            catalog.resolve_explainable("St").kind,
            ResolutionKind::NoMatch
        );
        assert_eq!(
            catalog.resolve_explainable("completely unrelated").kind,
            ResolutionKind::NoMatch
        );
    }

    #[test]
    fn adjacent_transposed_letters_produce_only_a_fuzzy_suggestion() {
        let catalog = AppCatalog::from_apps(vec![app("Google Chrome", r"C:\Apps\chrome.exe", &[])]);
        let result = catalog.resolve_explainable("Chorme");
        assert_eq!(result.kind, ResolutionKind::FuzzySuggestions);
        assert_eq!(result.candidates[0].app.name, "Google Chrome");
        assert_eq!(result.candidates[0].evidence.fuzzy_distance, Some(1));
    }

    #[test]
    fn explainable_resolution_reports_unique_prefix_and_minimum_length() {
        let catalog = AppCatalog::from_apps(vec![app("Google Chrome", r"C:\Apps\chrome.exe", &[])]);
        assert_eq!(
            catalog.resolve_explainable("Go").kind,
            ResolutionKind::NoMatch
        );

        let result = catalog.resolve_explainable("Goo");
        assert_eq!(result.kind, ResolutionKind::UniquePrefix);
        assert_eq!(
            result.candidates[0].evidence.mechanism,
            MatchMechanism::Prefix
        );
        assert_eq!(
            result.candidates[0].evidence.source,
            MatchSource::CanonicalName
        );
        assert_eq!(result.candidates[0].evidence.rank, 4);
    }

    #[test]
    fn explainable_unique_prefix_identifies_catalog_alias_source() {
        let catalog =
            AppCatalog::from_apps(vec![app("Visual Studio Code", r"C:\Apps\code.exe", &[])]);
        let result = catalog.resolve_explainable("cod");

        assert_eq!(result.kind, ResolutionKind::UniquePrefix);
        assert_eq!(result.candidates[0].app.name, "Visual Studio Code");
        assert_eq!(result.candidates[0].evidence.matched_text, "code");
        assert_eq!(
            result.candidates[0].evidence.mechanism,
            MatchMechanism::Prefix
        );
        assert_eq!(
            result.candidates[0].evidence.source,
            MatchSource::CatalogAlias
        );
        assert_eq!(result.candidates[0].evidence.rank, 5);
    }

    #[test]
    fn explainable_ambiguity_retains_ranked_candidate_evidence() {
        let catalog = AppCatalog::from_apps(vec![
            app("Google Chrome", r"C:\Apps\chrome.exe", &[]),
            app("Google Chrome Beta", r"C:\Apps\chrome-beta.exe", &[]),
        ]);
        let result = catalog.resolve_explainable("Google");

        assert_eq!(result.kind, ResolutionKind::Ambiguous);
        assert_eq!(result.candidates.len(), 2);
        assert!(
            result
                .candidates
                .windows(2)
                .all(|pair| pair[0].evidence.rank <= pair[1].evidence.rank)
        );
        assert_eq!(result.candidates[0].app.name, "Google Chrome");
        assert_eq!(result.candidates[1].app.name, "Google Chrome Beta");
        for candidate in result.candidates {
            assert_eq!(candidate.evidence.query, "Google");
            assert_eq!(candidate.evidence.matched_text, candidate.app.name);
            assert_eq!(candidate.evidence.mechanism, MatchMechanism::Prefix);
            assert_eq!(candidate.evidence.source, MatchSource::CanonicalName);
            assert_eq!(candidate.evidence.rank, 4);
        }
    }

    #[test]
    fn explainable_no_match_is_explicit_and_has_no_candidates() {
        let catalog = AppCatalog::from_apps(vec![app("Notepad", r"C:\Windows\notepad.exe", &[])]);
        let result = catalog.resolve_explainable("unknown application");

        assert_eq!(result.kind, ResolutionKind::NoMatch);
        assert_eq!(result.query, "unknown application");
        assert!(result.candidates.is_empty());
        assert_eq!(catalog.resolve("unknown application"), Resolution::NotFound);
    }

    #[test]
    fn canonical_exact_evidence_beats_another_entries_alias() {
        let catalog = AppCatalog::from_apps(vec![
            app("Editor", r"C:\Apps\editor.exe", &[]),
            app("Code Studio", r"C:\Apps\code.exe", &["Editor"]),
        ]);
        let result = catalog.resolve_explainable("editor");

        assert_eq!(result.kind, ResolutionKind::CanonicalExact);
        assert_eq!(result.candidates.len(), 1);
        assert_eq!(result.candidates[0].app.name, "Editor");
        assert_eq!(
            result.candidates[0].evidence.source,
            MatchSource::CanonicalName
        );
        assert_eq!(result.candidates[0].evidence.rank, 0);
    }
    #[test]
    fn validates_executable_extension() {
        assert!(is_executable_target("C:\\app.exe"));
        assert!(!is_executable_target("C:\\app.bat"));
    }
    #[test]
    fn validates_registered_id_without_spawning() {
        let app = DiscoveredApp {
            id: String::new(),
            name: "Store app".into(),
            canonical_name: String::new(),
            aliases: Vec::new(),
            launch_type: LaunchType::Aumid,
            target: "Example.Package_123!App".into(),
            app_id: Some("Example.Package_123!App".into()),
            sources: Vec::new(),
        };
        assert!(validate_launch_target(&app).is_ok());
        let mut shell_item = app.clone();
        shell_item.app_id =
            Some(r"{6D809377-6AF0-444B-8957-A3773F02200E}\WSL\wslsettings\wslsettings.exe".into());
        assert!(validate_launch_target(&shell_item).is_ok());
        let mut invalid = app;
        invalid.app_id = Some("Example!App & calc".into());
        assert!(validate_launch_target(&invalid).is_err());
        invalid.app_id = Some("Example!App with spaces".into());
        assert!(validate_launch_target(&invalid).is_err());
        invalid.app_id = Some("Example!App:calc".into());
        assert!(validate_launch_target(&invalid).is_err());
    }
    #[test]
    fn missing_executable_is_rejected_before_spawn() {
        let app = app("Missing", r"Z:\NoSuchApp\missing.exe", &[]);
        assert!(validate_launch_target(&app).is_err());
    }

    #[test]
    fn parses_many_single_and_empty_source_results() {
        let app = r#"{"name":"Solo","target":"C:\\solo.exe","launch_type":"executable","source":"start_menu"}"#;
        let one: DiscoveryOutput =
            serde_json::from_str(&format!(r#"{{"apps":{app},"errors":[]}}"#)).unwrap();
        assert_eq!(one.apps.len(), 1);
        let none: DiscoveryOutput = serde_json::from_str(r#"{"apps":[],"errors":[]}"#).unwrap();
        assert!(none.apps.is_empty());
        let many: DiscoveryOutput =
            serde_json::from_str(&format!(r#"{{"apps":[{app},{app}],"errors":[]}}"#)).unwrap();
        assert_eq!(many.apps.len(), 2);
    }

    #[test]
    fn raw_identity_merges_sources_but_not_same_named_targets() {
        let catalog = AppCatalog::from_raw(vec![
            RawApp {
                name: "Packaged Editor".into(),
                target: "Vendor.Editor_1!App".into(),
                launch_type: LaunchType::Aumid,
                source: "start_apps".into(),
                app_id: Some("Vendor.Editor_1!App".into()),
            },
            RawApp {
                name: "Packaged Editor".into(),
                target: "Vendor.Editor_1!App".into(),
                launch_type: LaunchType::Aumid,
                source: "start_menu".into(),
                app_id: Some("Vendor.Editor_1!App".into()),
            },
            RawApp {
                name: "Packaged Editor".into(),
                target: "C:\\Other\\editor.exe".into(),
                launch_type: LaunchType::Executable,
                source: "app_paths".into(),
                app_id: None,
            },
        ]);
        assert_eq!(catalog.apps.len(), 2);
        assert!(catalog.apps.iter().any(|app| app.sources.len() == 2));
        assert!(matches!(
            catalog.resolve("Packaged Editor"),
            Resolution::Ambiguous(_)
        ));
    }

    #[test]
    fn merges_packaged_executable_only_with_matching_registered_identity() {
        let catalog = AppCatalog::from_raw(vec![
            RawApp {
                name: "Notepad".into(),
                target: "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into(),
                launch_type: LaunchType::Aumid,
                source: "start_apps".into(),
                app_id: Some("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".into()),
            },
            RawApp {
                name: "Notepad".into(),
                target: r"C:\Program Files\WindowsApps\Microsoft.WindowsNotepad_11.0.1.0_x64__8wekyb3d8bbwe\Notepad.exe".into(),
                launch_type: LaunchType::Executable,
                source: "start_apps".into(),
                app_id: None,
            },
            RawApp {
                name: "Notepad Beta".into(),
                target: r"C:\Program Files\WindowsApps\Microsoft.WindowsNotepad_11.0.1.0_x64__8wekyb3d8bbwe\NotepadBeta.exe".into(),
                launch_type: LaunchType::Executable,
                source: "start_apps".into(),
                app_id: None,
            },
        ]);

        assert_eq!(catalog.apps.len(), 2);
        let notepad = catalog
            .apps
            .iter()
            .find(|app| app.name == "Notepad")
            .unwrap();
        assert_eq!(notepad.launch_type, LaunchType::Aumid);
        assert!(notepad.sources.contains(&"start_apps".to_string()));
        assert!(matches!(
            catalog.resolve("Notepad"),
            Resolution::Resolved(_)
        ));
    }
}
