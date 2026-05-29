//! Health checks and model discovery for non-Ollama backends.
//!
//! Supported backends: llama.cpp, OpenAI-compatible (LM Studio, vLLM, Llamafile).
//! Each backend is reached at a user-configured `api_base` URL; health is polled
//! on the same cycle as the Ollama status check.

use std::path::PathBuf;
use std::time::Duration;

// ---------------------------------------------------------------------------
// Health check
// ---------------------------------------------------------------------------

/// Ping a non-Ollama backend and return `true` if it is reachable.
///
/// Strategy (both attempts time out at 3 s):
/// 1. `GET {base}/health`       — llama.cpp server endpoint
/// 2. `GET {base}/v1/models`    — OpenAI-compatible standard endpoint
pub fn check_backend_health(base_url: &str) -> bool {
    let client = match reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()
    {
        Ok(c) => c,
        Err(_) => return false,
    };
    let base = base_url.trim_end_matches('/');

    // llama.cpp exposes /health
    if client
        .get(format!("{base}/health"))
        .send()
        .map(|r| r.status().as_u16() < 400)
        .unwrap_or(false)
    {
        return true;
    }

    // OpenAI-compatible /v1/models (vLLM, LM Studio, Llamafile)
    client
        .get(format!("{base}/v1/models"))
        .send()
        .map(|r| r.status().as_u16() < 400)
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// LM Studio model discovery
// ---------------------------------------------------------------------------

/// A GGUF model file discovered in an LM Studio models directory.
#[derive(Debug, Clone)]
pub struct LmStudioModel {
    /// Short display name derived from the parent directory (minus `-GGUF` suffix).
    pub name: String,
    /// Full path to the `.gguf` file.
    pub path: PathBuf,
    /// File size in bytes.
    pub size_bytes: u64,
    /// Quantisation label extracted from the filename (e.g. `"Q4_K_M"`).
    pub quant: String,
}

/// Default OpenAI-compatible API base URL that LM Studio listens on.
pub fn lmstudio_api_base() -> String {
    "http://localhost:1234/v1".to_string()
}

/// Platform-specific candidate directories where LM Studio stores model files.
fn lmstudio_model_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = dirs::home_dir() {
        // Used by LM Studio on all platforms (older and current releases)
        dirs.push(home.join(".lmstudio").join("models"));
        // Linux/macOS XDG cache path used by newer LM Studio builds
        dirs.push(home.join(".cache").join("lm-studio").join("models"));
    }
    #[cfg(target_os = "macos")]
    if let Some(home) = dirs::home_dir() {
        dirs.push(
            home.join("Library")
                .join("Application Support")
                .join("LM Studio")
                .join("models"),
        );
    }
    #[cfg(target_os = "windows")]
    if let Some(local) = dirs::data_local_dir() {
        dirs.push(local.join("LM Studio").join("models"));
    }
    dirs
}

/// Scan all candidate LM Studio model directories for `.gguf` files.
/// Returns an empty `Vec` when LM Studio is not installed or has no models.
pub fn discover_lmstudio_models() -> Vec<LmStudioModel> {
    let mut models = Vec::new();
    for dir in lmstudio_model_dirs() {
        if dir.is_dir() {
            scan_for_gguf(&dir, &mut models);
        }
    }
    // Stable order; deduplicate by path in case multiple candidate dirs overlap.
    models.sort_by(|a, b| a.path.cmp(&b.path));
    models.dedup_by(|a, b| a.path == b.path);
    models
}

fn scan_for_gguf(dir: &PathBuf, out: &mut Vec<LmStudioModel>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            scan_for_gguf(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("gguf") {
            let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let file_stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown")
                .to_string();
            let quant = extract_quant_from_stem(&file_stem);
            // Display name from the parent repo directory, sans the "-GGUF" suffix.
            let name = path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .map(|n| n.trim_end_matches("-GGUF").to_string())
                .unwrap_or_else(|| file_stem.clone());
            out.push(LmStudioModel {
                name,
                path,
                size_bytes,
                quant,
            });
        }
    }
}

/// Extract a quantisation label from a GGUF filename stem.
///
/// GGUF quant labels (e.g. `Q4_K_M`, `IQ3_M`, `BF16`) are dash-separated
/// tokens that may themselves contain underscores.  We split only on `-` so
/// that `Q4_K_M` is treated as one token rather than three.  Scan right-to-left
/// so the rightmost quant-like token wins (e.g. the `-instruct` variant still
/// picks up the quant suffix).
fn extract_quant_from_stem(stem: &str) -> String {
    for part in stem.split('-').rev() {
        let up = part.to_uppercase();
        if up == "BF16"
            || up == "F16"
            || up == "F32"
            || (up.starts_with('Q')
                && up.len() >= 2
                && up
                    .chars()
                    .nth(1)
                    .map(|c| c.is_ascii_digit())
                    .unwrap_or(false))
            || (up.starts_with("IQ")
                && up.len() >= 3
                && up
                    .chars()
                    .nth(2)
                    .map(|c| c.is_ascii_digit())
                    .unwrap_or(false))
        {
            return up;
        }
    }
    String::new()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // ── LM Studio discovery ────────────────────────────────────────────────

    #[test]
    fn discover_lmstudio_returns_no_panic_when_absent() {
        // Always passes — confirms no panic when LM Studio is not installed.
        let _ = discover_lmstudio_models();
    }

    #[test]
    fn extract_quant_finds_q4_k_m() {
        assert_eq!(extract_quant_from_stem("Meta-Llama-3-8B-Q4_K_M"), "Q4_K_M");
    }

    #[test]
    fn extract_quant_finds_bf16() {
        assert_eq!(extract_quant_from_stem("Mistral-7B-BF16"), "BF16");
    }

    #[test]
    fn extract_quant_finds_iq3() {
        assert_eq!(extract_quant_from_stem("some-model-IQ3_M"), "IQ3_M");
    }

    #[test]
    fn extract_quant_returns_empty_for_no_match() {
        assert_eq!(extract_quant_from_stem("some-model-name"), "");
    }

    // ── Backend health check ───────────────────────────────────────────────

    #[test]
    fn check_backend_health_true_on_health_200() {
        let mut server = mockito::Server::new();
        let _m = server.mock("GET", "/health").with_status(200).create();
        assert!(check_backend_health(&server.url()));
    }

    #[test]
    fn check_backend_health_falls_back_to_v1_models() {
        let mut server = mockito::Server::new();
        let _health = server.mock("GET", "/health").with_status(404).create();
        let _models = server.mock("GET", "/v1/models").with_status(200).create();
        assert!(check_backend_health(&server.url()));
    }

    #[test]
    fn check_backend_health_false_when_both_fail() {
        let mut server = mockito::Server::new();
        let _health = server.mock("GET", "/health").with_status(503).create();
        let _models = server.mock("GET", "/v1/models").with_status(503).create();
        assert!(!check_backend_health(&server.url()));
    }
}
