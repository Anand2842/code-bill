//! DevMeter collectors. Each coding agent has an independent collector
//! implementing `UsageCollector`. Collectors are synchronous (file/SQLite
//! IO) — the CLI drives them from a poll loop and the file watcher.
//!
//! Localization of deviation from PRD 5: the PRD sketches an async trait;
//! a sync trait is used because all sources are local files/databases and
//! it keeps incremental cursors transactional with insertion.

pub mod claude;
pub mod codex;
pub mod generic;
pub mod opencode;

use devmeter_core::UsageEvent;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CollectorError {
    #[error("io: {0}")]
    Io(String),
    #[error("parse: {0}")]
    Parse(String),
    #[error("unsupported schema: {0}")]
    UnsupportedSchema(String),
    #[error("not detected: {0}")]
    NotDetected(String),
}

pub type Result<T> = std::result::Result<T, CollectorError>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectionResult {
    pub agent_id: String,
    pub detected: bool,
    pub version: Option<String>,
    pub data_dir: Option<PathBuf>,
    pub source_count: usize,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageSource {
    pub agent: String,
    /// Stable cursor key (usually the absolute source path).
    pub key: String,
    pub path: PathBuf,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectionResult {
    pub events: Vec<UsageEvent>,
    /// Opaque per-source cursor to persist.
    pub cursor: serde_json::Value,
    pub skipped_malformed: usize,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollectorHealth {
    pub agent_id: String,
    pub ok: bool,
    pub detail: String,
}

/// Maps a working directory to (project_id, client_id) when registered.
pub type AttributionFn<'a> = &'a (dyn Fn(&str) -> Option<(String, Option<String>)> + Send + Sync);

pub trait UsageCollector: Send + Sync {
    fn id(&self) -> &'static str;
    fn display_name(&self) -> &'static str;
    fn detect(&self) -> Result<DetectionResult>;
    fn discover_sources(&self) -> Result<Vec<UsageSource>>;
    fn collect(
        &self,
        source: &UsageSource,
        cursor: Option<&serde_json::Value>,
        attribute: AttributionFn<'_>,
    ) -> Result<CollectionResult>;
    fn health_check(&self) -> Result<CollectorHealth>;
}

/// Read complete lines from `path` starting at byte `offset`.
/// Returns (lines, next_offset). A trailing partial line (no newline) is
/// left for the next read. If the file shrank below offset (rotation /
/// rewrite), reading restarts at 0 and `restarted` is true.
pub fn read_complete_lines(
    path: &std::path::Path,
    offset: u64,
) -> Result<(Vec<String>, u64, bool)> {
    let metadata = std::fs::metadata(path)
        .map_err(|e| CollectorError::Io(format!("{}: {e}", path.display())))?;
    let (start, restarted) = if metadata.len() < offset {
        (0u64, true)
    } else {
        (offset, false)
    };
    if metadata.len() == start {
        return Ok((Vec::new(), start, restarted));
    }
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path)
        .map_err(|e| CollectorError::Io(format!("{}: {e}", path.display())))?;
    f.seek(SeekFrom::Start(start))
        .map_err(|e| CollectorError::Io(e.to_string()))?;
    let mut buf = vec![0u8; (metadata.len() - start) as usize];
    f.read_exact(&mut buf)
        .map_err(|e| CollectorError::Io(e.to_string()))?;
    let text = String::from_utf8_lossy(&buf);
    let last_nl = text.rfind('\n');
    match last_nl {
        None => Ok((Vec::new(), start, restarted)),
        Some(idx) => {
            let complete = &text[..=idx];
            let lines: Vec<String> = complete
                .lines()
                .map(|l| l.trim_end_matches('\r').to_string())
                .filter(|l| !l.is_empty())
                .collect();
            Ok((lines, start + (idx + 1) as u64, restarted))
        }
    }
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Recursively collect files with `ext` under `root` (bounded depth 8).
pub fn walk_files(root: &std::path::Path, ext: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    fn rec(dir: &std::path::Path, ext: &str, depth: usize, out: &mut Vec<PathBuf>) {
        if depth == 0 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                rec(&p, ext, depth - 1, out);
            } else if p.extension().map(|e| e == ext).unwrap_or(false) {
                out.push(p);
            }
        }
    }
    rec(root, ext, 8, &mut out);
    out.sort();
    out
}

pub fn collected_now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// All built-in collectors.
pub fn all_collectors() -> Vec<Box<dyn UsageCollector>> {
    vec![
        Box::new(claude::ClaudeCollector::new()),
        Box::new(codex::CodexCollector::new()),
        Box::new(opencode::OpenCodeCollector::new()),
    ]
}

pub fn collector_by_id(id: &str) -> Option<Box<dyn UsageCollector>> {
    match id {
        "claude-code" => Some(Box::new(claude::ClaudeCollector::new())),
        "codex" => Some(Box::new(codex::CodexCollector::new())),
        "opencode" => Some(Box::new(opencode::OpenCodeCollector::new())),
        _ => None,
    }
}
