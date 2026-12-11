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

/// Stream complete lines from `path` starting at byte `offset`, invoking
/// `f` per line. Memory is O(longest line): file contents are never
/// materialized whole (transcripts can be 300MB+; whole-file reads get
/// the process jetsam-killed on memory-constrained machines).
/// Returns (next_offset_after_last_complete_line, restarted_from_zero).
/// A trailing partial line (no newline) is left for the next read. If the
/// file shrank below offset (rotation/rewrite), reading restarts at 0.
pub fn for_each_complete_line(
    path: &std::path::Path,
    offset: u64,
    mut f: impl FnMut(&str),
) -> Result<(u64, bool)> {
    use std::io::{BufRead, BufReader, Seek, SeekFrom};
    let metadata = std::fs::metadata(path)
        .map_err(|e| CollectorError::Io(format!("{}: {e}", path.display())))?;
    let (start, restarted) = if metadata.len() < offset {
        (0u64, true)
    } else {
        (offset, false)
    };
    if metadata.len() == start {
        return Ok((start, restarted));
    }
    let file = std::fs::File::open(path)
        .map_err(|e| CollectorError::Io(format!("{}: {e}", path.display())))?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    reader
        .seek(SeekFrom::Start(start))
        .map_err(|e| CollectorError::Io(e.to_string()))?;
    let mut pos = start;
    let mut complete = start;
    let mut buf: Vec<u8> = Vec::new();
    loop {
        buf.clear();
        let n = reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| CollectorError::Io(e.to_string()))?;
        if n == 0 {
            break;
        }
        pos += n as u64;
        if buf.last() == Some(&b'\n') {
            complete = pos;
            let text = String::from_utf8_lossy(&buf);
            let line = text.trim_end_matches(['\n', '\r']);
            if !line.is_empty() {
                f(line);
            }
        } else {
            break; // partial final line: leave for next read
        }
    }
    Ok((complete, restarted))
}

/// Read complete lines from `path` starting at byte `offset` into a Vec.
/// Convenience wrapper over `for_each_complete_line` (still O(file) memory;
/// prefer the streaming form for large files). Returns (lines, next_offset,
/// restarted_from_zero).
pub fn read_complete_lines(
    path: &std::path::Path,
    offset: u64,
) -> Result<(Vec<String>, u64, bool)> {
    let mut lines = Vec::new();
    let (next, restarted) = for_each_complete_line(path, offset, |l| lines.push(l.to_string()))?;
    Ok((lines, next, restarted))
}

/// Read at most the first `n` lines of a file (bounded; for version probes).
pub fn read_first_lines(path: &std::path::Path, n: usize) -> Vec<String> {
    use std::io::{BufRead, BufReader};
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in BufReader::with_capacity(64 * 1024, file).lines() {
        match line {
            Ok(l) => {
                out.push(l);
                if out.len() >= n {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streams_complete_lines_only() {
        let dir = std::env::temp_dir().join(format!("devmeter-stream-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("f.jsonl");
        std::fs::write(&p, "a\nb\npartial-no-newline").unwrap();
        let mut got = Vec::new();
        let (next, restarted) = for_each_complete_line(&p, 0, |l| got.push(l.to_string())).unwrap();
        assert_eq!(got, vec!["a", "b"]);
        assert_eq!(next, 4); // only complete lines consumed
        assert!(!restarted);
        // complete the partial line, resume from cursor
        std::fs::write(&p, "a\nb\npartial-no-newline\n").unwrap();
        let mut got2 = Vec::new();
        let (next2, _) = for_each_complete_line(&p, next, |l| got2.push(l.to_string())).unwrap();
        assert_eq!(got2, vec!["partial-no-newline"]);
        assert_eq!(next2, 23); // 4 + 18 + newline
        // truncation below offset restarts at 0
        std::fs::write(&p, "x\n").unwrap();
        let mut got3 = Vec::new();
        let (_, restarted3) =
            for_each_complete_line(&p, next2, |l| got3.push(l.to_string())).unwrap();
        assert!(restarted3);
        assert_eq!(got3, vec!["x"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn first_lines_bounded() {
        let dir = std::env::temp_dir().join(format!("devmeter-first-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("f.txt");
        std::fs::write(&p, "1\n2\n3\n4\n").unwrap();
        assert_eq!(read_first_lines(&p, 2), vec!["1", "2"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
