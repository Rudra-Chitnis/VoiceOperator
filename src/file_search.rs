use serde::Deserialize;
use std::process::Command;

#[derive(Debug, Deserialize)]
pub struct FileSearchResult {
    pub name: String,
    pub path: String,
    pub is_directory: bool,
    pub size: u64,
    pub drive: String,
}

pub fn search_files(
    pattern: &str,
    limit: usize,
) -> Result<Vec<FileSearchResult>, String> {
    let limit = limit.clamp(1, 100);

    let output = Command::new("uffs")
        .arg(pattern)
        .arg("--format")
        .arg("json")
        .arg("--limit")
        .arg(limit.to_string())
        .output()
        .map_err(|e| format!("Failed to launch UFFS: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("UFFS search failed: {}", stderr.trim()));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut results = Vec::new();

    for line in stdout.lines() {
        let line = line.trim();

        if line.is_empty() {
            continue;
        }

        let result: FileSearchResult = serde_json::from_str(line)
            .map_err(|e| format!("Failed to parse UFFS result: {e}"))?;

        results.push(result);
    }

    Ok(results)
}

pub fn print_results(results: &[FileSearchResult]) {
    if results.is_empty() {
        println!("No matching files or folders found.");
        return;
    }

    println!("\nFound {} result(s):", results.len());

    for (index, result) in results.iter().enumerate() {
        let kind = if result.is_directory {
            "Folder"
        } else {
            "File"
        };

        println!("\n{}. [{}] {}", index + 1, kind, result.name);
        println!("   Path: {}", result.path);

        if !result.is_directory {
            println!("   Size: {} bytes", result.size);
        }

        println!("   Drive: {}", result.drive);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_uffs_search_returns_results() {
        let results = search_files("*VoiceOperator*", 5)
            .expect("UFFS search should succeed");

        assert!(!results.is_empty(), "Expected search results");

        println!("\nUFFS test results:");
        print_results(&results);
    }
}
