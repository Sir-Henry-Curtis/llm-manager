use anyhow::{Context, Result};
use rusqlite::{params, Connection};
use std::path::Path;

// ---------------------------------------------------------------------------
// Database
// ---------------------------------------------------------------------------

pub struct StatsDb {
    conn: Connection,
}

impl StatsDb {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)
            .with_context(|| format!("Opening stats DB at {}", path.display()))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS requests (
                 id         INTEGER PRIMARY KEY AUTOINCREMENT,
                 model      TEXT    NOT NULL,
                 ts         TEXT    NOT NULL DEFAULT (datetime('now')),
                 tokens_in  INTEGER NOT NULL DEFAULT 0,
                 tokens_out INTEGER NOT NULL DEFAULT 0,
                 latency_ms REAL    NOT NULL DEFAULT 0.0
             );",
        )?;
        Ok(Self { conn })
    }

    pub fn record(&self, rec: &RequestRecord) -> Result<()> {
        self.conn.execute(
            "INSERT INTO requests (model, ts, tokens_in, tokens_out, latency_ms)
             VALUES (?1, datetime('now'), ?2, ?3, ?4)",
            params![
                rec.model,
                rec.tokens_in as i64,
                rec.tokens_out as i64,
                rec.latency_ms
            ],
        )?;
        Ok(())
    }

    pub fn get_stats(&self, model: &str) -> Result<ModelStats> {
        let (requests, tokens_in, tokens_out): (u64, u64, u64) = self.conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(tokens_in),0), COALESCE(SUM(tokens_out),0)
             FROM requests WHERE model = ?1",
            params![model],
            |row| {
                Ok((
                    row.get::<_, i64>(0)? as u64,
                    row.get::<_, i64>(1)? as u64,
                    row.get::<_, i64>(2)? as u64,
                ))
            },
        )?;

        // All latencies in sorted order for percentile calculation.
        let mut stmt = self
            .conn
            .prepare("SELECT latency_ms FROM requests WHERE model = ?1 ORDER BY latency_ms")?;
        let sorted: Vec<f64> = stmt
            .query_map(params![model], |row| row.get(0))?
            .filter_map(|r| r.ok())
            .collect();

        // Last 50 in insertion order for sparkline.
        let mut stmt2 = self.conn.prepare(
            "SELECT latency_ms FROM requests WHERE model = ?1 ORDER BY id DESC LIMIT 50",
        )?;
        let mut recent: Vec<f64> = stmt2
            .query_map(params![model], |row| row.get(0))?
            .filter_map(|r| r.ok())
            .collect();
        recent.reverse();

        Ok(ModelStats {
            requests,
            tokens_in,
            tokens_out,
            latency_p50_ms: percentile(&sorted, 50.0),
            latency_p95_ms: percentile(&sorted, 95.0),
            recent_latencies: recent,
        })
    }

    /// Names of all models that have at least one recorded request.
    #[allow(dead_code)]
    pub fn model_names(&self) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT DISTINCT model FROM requests ORDER BY model")?;
        let names = stmt
            .query_map([], |row| row.get(0))?
            .filter_map(|r| r.ok())
            .collect();
        Ok(names)
    }
}

// ---------------------------------------------------------------------------
// Data types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct RequestRecord {
    pub model: String,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub latency_ms: f64,
}

#[derive(Debug, Clone, Default)]
pub struct ModelStats {
    pub requests: u64,
    // Captured by the log parser; available for future display panels.
    #[allow(dead_code)]
    pub tokens_in: u64,
    #[allow(dead_code)]
    pub tokens_out: u64,
    pub latency_p50_ms: f64,
    // Captured by the log parser; available for future display panels.
    #[allow(dead_code)]
    pub latency_p95_ms: f64,
    /// Last ≤50 latencies in insertion order, used for the sparkline.
    pub recent_latencies: Vec<f64>,
}

// ---------------------------------------------------------------------------
// Percentile (pure — testable without a database)
// ---------------------------------------------------------------------------

/// Return the `p`-th percentile (0–100) of a **sorted** slice using the nearest-rank method.
/// Returns 0.0 for an empty slice.
pub fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = (p / 100.0 * sorted.len() as f64).ceil() as usize;
    let idx = rank.saturating_sub(1).min(sorted.len() - 1);
    sorted[idx]
}

// ---------------------------------------------------------------------------
// Log parsing
// ---------------------------------------------------------------------------

/// Classify a log line as "ERROR", "WARNING", or "INFO".
pub fn classify_level(line: &str) -> &'static str {
    if line.contains("ERROR") || line.contains(" error:") || line.contains("Exception") {
        "ERROR"
    } else if line.contains("WARNING") || line.contains("WARN") || line.contains(" warning:") {
        "WARNING"
    } else {
        "INFO"
    }
}

/// Try to parse a LiteLLM log line into a `RequestRecord`.
/// Returns `None` if the line doesn't contain recognizable request statistics.
///
/// Two strategies are tried in order:
/// 1. Parse a JSON object (entire line or embedded after the first `{`).
/// 2. Match text patterns used in LiteLLM's prose log output.
pub fn parse_log_line(line: &str) -> Option<RequestRecord> {
    // Strategy 1: full-line JSON
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(line) {
        if let Some(rec) = parse_from_json(&v) {
            return Some(rec);
        }
    }
    // Strategy 2: JSON embedded in a longer log line
    if let Some(idx) = line.find('{') {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line[idx..]) {
            if let Some(rec) = parse_from_json(&v) {
                return Some(rec);
            }
        }
    }
    // Strategy 3: text patterns
    parse_from_text(line)
}

fn parse_from_json(v: &serde_json::Value) -> Option<RequestRecord> {
    let model = v.get("model")?.as_str()?.to_string();
    let model = model.trim_start_matches("ollama/").to_string();

    let usage = v.get("usage")?;
    let tokens_in = usage
        .get("prompt_tokens")
        .and_then(|t| t.as_u64())
        .unwrap_or(0);
    let tokens_out = usage
        .get("completion_tokens")
        .and_then(|t| t.as_u64())
        .unwrap_or(0);

    let latency_ms = v
        .get("response_ms")
        .and_then(|t| t.as_f64())
        .or_else(|| {
            v.get("latency")
                .and_then(|t| t.as_f64())
                .map(|s| s * 1000.0)
        })
        .or_else(|| v.get("latency_ms").and_then(|t| t.as_f64()))
        .unwrap_or(0.0);

    if model.is_empty() {
        return None;
    }
    Some(RequestRecord {
        model,
        tokens_in,
        tokens_out,
        latency_ms,
    })
}

fn parse_from_text(line: &str) -> Option<RequestRecord> {
    let model = extract_field(line, &["model: ", "model=", "Model: ", "Model="])?;
    let model = model
        .trim_start_matches("ollama/")
        .trim_end_matches([',', ' '])
        .to_string();

    let tokens_in =
        extract_number(line, &["prompt_tokens=", "Input tokens: ", "input_tokens="]).unwrap_or(0);
    let tokens_out = extract_number(
        line,
        &["completion_tokens=", "Output tokens: ", "output_tokens="],
    )
    .unwrap_or(0);
    let latency_ms =
        extract_float(line, &["response_ms=", "Latency: ", "latency_ms="]).unwrap_or(0.0);

    if model.is_empty() {
        return None;
    }
    Some(RequestRecord {
        model,
        tokens_in,
        tokens_out,
        latency_ms,
    })
}

fn extract_field(line: &str, prefixes: &[&str]) -> Option<String> {
    for prefix in prefixes {
        if let Some(idx) = line.find(prefix) {
            let rest = &line[idx + prefix.len()..];
            let end = rest
                .find([',', '\n', '"', '\''])
                .or_else(|| rest.find(' '))
                .unwrap_or(rest.len());
            let val = rest[..end].trim().to_string();
            if !val.is_empty() {
                return Some(val);
            }
        }
    }
    None
}

fn extract_number(line: &str, prefixes: &[&str]) -> Option<u64> {
    for prefix in prefixes {
        if let Some(idx) = line.find(prefix) {
            let rest = &line[idx + prefix.len()..].trim_start();
            let end = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            if let Ok(n) = rest[..end].parse::<u64>() {
                return Some(n);
            }
        }
    }
    None
}

fn extract_float(line: &str, prefixes: &[&str]) -> Option<f64> {
    for prefix in prefixes {
        if let Some(idx) = line.find(prefix) {
            let rest = &line[idx + prefix.len()..].trim_start();
            let end = rest
                .find(|c: char| !c.is_ascii_digit() && c != '.')
                .unwrap_or(rest.len());
            if let Ok(f) = rest[..end].parse::<f64>() {
                return Some(f);
            }
        }
    }
    None
}

/// Detect known Ollama/LiteLLM error signatures in a log line.
/// Returns a user-readable message or `None`.
pub fn detect_ollama_error(line: &str) -> Option<String> {
    let lower = line.to_lowercase();
    if lower.contains("cuda error")
        || lower.contains("cuda failed")
        || lower.contains("cuda: no device")
        || lower.contains("failed to initialize cuda")
    {
        return Some(
            "GPU error: CUDA failed to initialize. Check nvidia-smi and GPU drivers.".to_string(),
        );
    }
    if lower.contains("out of memory")
        && (lower.contains("gpu") || lower.contains("cuda") || lower.contains("vram"))
    {
        return Some(
            "GPU out of memory — unload running models or choose a smaller variant.".to_string(),
        );
    }
    if lower.contains("version mismatch") && lower.contains("ollama") {
        return Some("Ollama version mismatch detected — consider updating Ollama.".to_string());
    }
    None
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    // --- percentile ---

    #[test]
    fn percentile_p50_of_sorted_list() {
        let vals = vec![1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(percentile(&vals, 50.0), 3.0);
    }

    #[test]
    fn percentile_p95_of_twenty_values() {
        let vals: Vec<f64> = (1..=20).map(|i| i as f64 * 10.0).collect();
        // p95 index = (20-1) * 0.95 = 18.05 → 18
        assert_eq!(percentile(&vals, 95.0), 190.0);
    }

    #[test]
    fn percentile_empty_returns_zero() {
        assert_eq!(percentile(&[], 50.0), 0.0);
    }

    // --- StatsDb ---

    #[test]
    fn stats_db_record_and_query() {
        let dir = TempDir::new().unwrap();
        let db = StatsDb::open(&dir.path().join("test.db")).unwrap();

        db.record(&RequestRecord {
            model: "qwen3".to_string(),
            tokens_in: 100,
            tokens_out: 200,
            latency_ms: 1500.0,
        })
        .unwrap();
        db.record(&RequestRecord {
            model: "qwen3".to_string(),
            tokens_in: 50,
            tokens_out: 100,
            latency_ms: 500.0,
        })
        .unwrap();

        let stats = db.get_stats("qwen3").unwrap();
        assert_eq!(stats.requests, 2);
        assert_eq!(stats.tokens_in, 150);
        assert_eq!(stats.tokens_out, 300);
        assert_eq!(stats.latency_p50_ms, 500.0); // sorted: [500, 1500] → idx 0
        assert_eq!(stats.latency_p95_ms, 1500.0);
        assert_eq!(stats.recent_latencies.len(), 2);
    }

    #[test]
    fn stats_db_unknown_model_returns_zeros() {
        let dir = TempDir::new().unwrap();
        let db = StatsDb::open(&dir.path().join("test.db")).unwrap();
        let stats = db.get_stats("nonexistent").unwrap();
        assert_eq!(stats.requests, 0);
        assert_eq!(stats.tokens_in, 0);
        assert_eq!(stats.latency_p50_ms, 0.0);
    }

    #[test]
    fn model_names_lists_distinct_models() {
        let dir = TempDir::new().unwrap();
        let db = StatsDb::open(&dir.path().join("test.db")).unwrap();
        for model in &["alpha", "beta", "alpha"] {
            db.record(&RequestRecord {
                model: model.to_string(),
                tokens_in: 10,
                tokens_out: 10,
                latency_ms: 100.0,
            })
            .unwrap();
        }
        let names = db.model_names().unwrap();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"alpha".to_string()));
        assert!(names.contains(&"beta".to_string()));
    }

    // --- parse_log_line ---

    #[test]
    fn parse_json_log_line_with_usage() {
        let line = r#"{"model":"qwen3-coder","usage":{"prompt_tokens":123,"completion_tokens":456},"response_ms":1234.5}"#;
        let rec = parse_log_line(line).unwrap();
        assert_eq!(rec.model, "qwen3-coder");
        assert_eq!(rec.tokens_in, 123);
        assert_eq!(rec.tokens_out, 456);
        assert!((rec.latency_ms - 1234.5).abs() < 0.01);
    }

    #[test]
    fn parse_json_strips_ollama_prefix() {
        let line = r#"{"model":"ollama/phi4-mini","usage":{"prompt_tokens":10,"completion_tokens":20},"response_ms":200.0}"#;
        let rec = parse_log_line(line).unwrap();
        assert_eq!(rec.model, "phi4-mini");
    }

    #[test]
    fn parse_text_log_line() {
        let line = "model: deepseek-r1, Input tokens: 50, Output tokens: 100, Latency: 800.0ms";
        let rec = parse_log_line(line).unwrap();
        assert_eq!(rec.model, "deepseek-r1");
        assert_eq!(rec.tokens_in, 50);
        assert_eq!(rec.tokens_out, 100);
    }

    #[test]
    fn parse_log_line_no_match_returns_none() {
        let line = "INFO: POST /v1/chat/completions HTTP/1.1 200 OK";
        assert!(parse_log_line(line).is_none());
    }

    // --- classify_level ---

    #[test]
    fn classify_level_detects_error() {
        assert_eq!(classify_level("ERROR: something broke"), "ERROR");
        assert_eq!(
            classify_level("2024 - LiteLLM.proxy error: timeout"),
            "ERROR"
        );
    }

    #[test]
    fn classify_level_detects_warning() {
        assert_eq!(classify_level("WARNING: rate limit approaching"), "WARNING");
    }

    #[test]
    fn classify_level_defaults_to_info() {
        assert_eq!(classify_level("INFO: startup complete"), "INFO");
        assert_eq!(classify_level("something with no level marker"), "INFO");
    }

    // --- detect_ollama_error ---

    #[test]
    fn detect_cuda_error() {
        let line = "CUDA error: no kernel image is available for execution on the device";
        assert!(detect_ollama_error(line).is_some());
        assert!(detect_ollama_error(line).unwrap().contains("CUDA"));
    }

    #[test]
    fn detect_oom_error() {
        let line = "RuntimeError: CUDA out of memory. Tried to allocate 2.0 GiB GPU memory";
        assert!(detect_ollama_error(line).is_some());
    }

    #[test]
    fn detect_no_error_on_normal_line() {
        let line = "INFO: model loaded successfully";
        assert!(detect_ollama_error(line).is_none());
    }
}
