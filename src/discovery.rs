use serde::{Deserialize, Serialize, de::Error as _};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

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
pub enum Resolution {
    Resolved(DiscoveredApp),
    Ambiguous(Vec<DiscoveredApp>),
    NotFound,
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

    pub fn resolve(&self, query: &str) -> Resolution {
        let original_query = query.trim().trim_matches(['"', '\'', '`']);
        let query = canonical_name(original_query);
        if query.is_empty() {
            return Resolution::NotFound;
        }
        let query_compact = normalize(&query);
        let query_length = query_compact.chars().count();
        let mut candidates: Vec<(&DiscoveredApp, u8)> = self
            .apps
            .iter()
            .filter_map(|app| {
                let canonical = canonical_name(&app.name);
                let mut ranks = vec![
                    if app.name.eq_ignore_ascii_case(original_query) || canonical == query {
                        Some(0)
                    } else {
                        None
                    },
                    if normalize(&canonical) == query_compact {
                        Some(1)
                    } else {
                        None
                    },
                ];
                for alias in &app.aliases {
                    let alias_canonical = canonical_name(alias);
                    ranks.push(if alias.eq_ignore_ascii_case(original_query) {
                        Some(2)
                    } else {
                        None
                    });
                    ranks.push(if alias_canonical == query {
                        Some(2)
                    } else {
                        None
                    });
                    ranks.push(if normalize(&alias_canonical) == query_compact {
                        Some(3)
                    } else {
                        None
                    });
                    if query_length >= 3 && alias_canonical.starts_with(&query) {
                        ranks.push(Some(5));
                    }
                }
                if query_length >= 3 && canonical.starts_with(&query) {
                    ranks.push(Some(4));
                }
                ranks.into_iter().flatten().min().map(|rank| (app, rank))
            })
            .collect();
        if candidates.is_empty() {
            return Resolution::NotFound;
        }
        candidates.sort_by_key(|(app, rank)| (*rank, app.canonical_name.clone()));
        let best = candidates[0].1;
        let winners: Vec<_> = candidates
            .into_iter()
            .filter(|(_, rank)| *rank == best)
            .map(|(app, _)| app.clone())
            .collect();
        if winners.len() == 1 && best <= 5 {
            Resolution::Resolved(winners[0].clone())
        } else {
            Resolution::Ambiguous(winners)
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
