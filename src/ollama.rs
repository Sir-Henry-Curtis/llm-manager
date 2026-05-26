use anyhow::Result;
use serde::Deserialize;
use std::io::BufRead;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Deserialize)]
struct TagsResponse {
    models: Vec<OllamaTag>,
}

#[derive(Deserialize)]
struct OllamaTag {
    name: String,
}

fn client(timeout_secs: u64) -> reqwest::blocking::Client {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent("llm-manager/0.1")
        .build()
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Ollama model registry (ollama.com)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct RegistryModel {
    pub name: String,
    pub description: String,
}

/// Search the Ollama library by scraping `https://ollama.com/search?q=<query>`.
/// Returns all model families whose names contain the query keyword.
pub fn search_registry(query: &str) -> Result<Vec<RegistryModel>> {
    if query.trim().is_empty() {
        return Ok(vec![]);
    }
    let html = client(10)
        .get("https://ollama.com/search")
        .query(&[("q", query.trim())])
        .send()?
        .text()?;

    let mut seen = std::collections::HashSet::new();
    let mut results = Vec::new();

    // Library search page links look like: href="/library/llama3.2"
    for chunk in html.split("href=\"/library/").skip(1) {
        if let Some(end) = chunk.find('"') {
            let name = chunk[..end].trim().to_string();
            // Ignore anything with a sub-path (e.g. /library/model/tags)
            if !name.is_empty() && !name.contains('/') && seen.insert(name.clone()) {
                results.push(RegistryModel {
                    name,
                    description: String::new(),
                });
            }
        }
    }

    // Fallback: if the page returned nothing treat the query as an exact name
    if results.is_empty() {
        results.push(RegistryModel {
            name: query.trim().to_string(),
            description: String::new(),
        });
    }

    Ok(results)
}

/// Return `Some(true)` if the model has a published `:latest` manifest in the
/// Ollama registry, `Some(false)` if it explicitly 404s (announced but not yet
/// uploaded), or `None` on a transient network / server error.
pub fn check_registry_available(model_name: &str) -> Option<bool> {
    match client(5)
        .head(format!(
            "https://registry.ollama.ai/v2/library/{}/manifests/latest",
            model_name
        ))
        .send()
    {
        Ok(r) => match r.status().as_u16() {
            200 => Some(true),
            404 => Some(false),
            _ => None, // server error — don't filter the model out
        },
        Err(_) => None, // network error — don't filter
    }
}

/// Fetch trending models from ollama.com/api/tags, deduplicate by family name,
/// and return those where at least one variant's estimated VRAM fits `gpu_total_mb`.
/// Pass `gpu_total_mb = 0` to skip VRAM filtering.
pub fn list_popular_families(gpu_total_mb: u64) -> Result<Vec<RegistryModel>> {
    let json: serde_json::Value = client(10)
        .get("https://ollama.com/api/tags")
        .query(&[("p", "1")])
        .send()?
        .json()?;

    let arr = json
        .get("models")
        .and_then(|m| m.as_array())
        .cloned()
        .unwrap_or_default();

    let mut seen = std::collections::HashSet::new();
    let mut results = Vec::new();

    for v in arr {
        let full_name = match v.get("name").and_then(|n| n.as_str()) {
            Some(n) => n.to_string(),
            None => continue,
        };

        // Split "gemma3:4b" → family="gemma3", tag="4b"
        let (family, tag) = match full_name.find(':') {
            Some(pos) => (full_name[..pos].to_string(), full_name[pos + 1..].to_string()),
            None => (full_name.clone(), String::new()),
        };

        // Filter by GPU VRAM estimate from the tag name
        let fits = if gpu_total_mb == 0 {
            true
        } else if let Some(vram_gb) = estimate_vram_gb(&tag) {
            (vram_gb * 1024.0) as u64 <= gpu_total_mb
        } else {
            // No parseable size in the tag name — include; tag-fetch will filter later
            true
        };

        if fits && seen.insert(family.clone()) {
            results.push(RegistryModel {
                name: family,
                description: String::new(),
            });
        }
    }

    Ok(results)
}

/// List the canonical size variants for a model family by scraping the Ollama
/// library page. Returns tags sorted smallest-first by estimated VRAM.
pub fn list_registry_tags(model_name: &str) -> Result<Vec<String>> {
    let html = client(15)
        .get(format!("https://ollama.com/library/{}/tags", model_name))
        .send()?
        .text()?;

    // The page marks canonical sizes with an `x-test-size` attribute:
    // <span x-test-size class="...">7b</span>
    let mut tags: Vec<String> = html
        .split("x-test-size")
        .skip(1)
        .filter_map(|chunk| {
            let gt = chunk.find('>')?;
            let lt = chunk[gt..].find('<')?;
            let tag = chunk[gt + 1..gt + lt].trim().to_string();
            if tag.is_empty() { None } else { Some(tag) }
        })
        .collect();

    tags.sort_by(|a, b| {
        let va = estimate_vram_gb(a).unwrap_or(f32::MAX);
        let vb = estimate_vram_gb(b).unwrap_or(f32::MAX);
        va.partial_cmp(&vb).unwrap_or(std::cmp::Ordering::Equal)
    });

    Ok(tags)
}

/// Estimate VRAM requirement in GB from an Ollama tag name.
/// Heuristic: ~0.6 GB per billion parameters (4-bit quantization).
/// Examples: "8b" → 4.8 GB, "30b" → 18 GB, "480b" → 288 GB.
pub fn estimate_vram_gb(tag: &str) -> Option<f32> {
    let lower = tag.to_lowercase();
    let bytes = lower.as_bytes();
    let n = bytes.len();
    let mut i = 0;

    while i < n {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < n && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i < n && (bytes[i] == b'b' || bytes[i] == b't') {
                let suffix = bytes[i];
                let after = bytes.get(i + 1).copied().unwrap_or(0);
                if matches!(after, 0 | b'-' | b'_' | b':' | b'.') {
                    if let Ok(params) = lower[start..i].parse::<f32>() {
                        // 't' = trillion parameters; scale accordingly
                        let billions = if suffix == b't' { params * 1000.0 } else { params };
                        return Some(billions * 0.6);
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

pub fn is_online(base: &str) -> bool {
    client(2)
        .get(format!("{}/api/tags", base))
        .send()
        .map(|r| r.status().is_success())
        .unwrap_or(false)
}

pub fn list_local_models(base: &str) -> Result<Vec<String>> {
    let resp: TagsResponse = client(5)
        .get(format!("{}/api/tags", base))
        .send()?
        .json()?;
    Ok(resp.models.into_iter().map(|m| m.name).collect())
}

/// Delete a model from the local Ollama library.
pub fn delete_model(base: &str, model: &str) -> Result<()> {
    client(30)
        .delete(format!("{}/api/delete", base))
        .json(&serde_json::json!({ "model": model }))
        .send()?
        .error_for_status()?;
    Ok(())
}

/// Pull a model from the Ollama registry, calling `on_progress(fraction 0..=1, status_text)`
/// for each progress update from the streaming API.
pub fn pull_model<F>(base: &str, model: &str, mut on_progress: F) -> Result<()>
where
    F: FnMut(f32, &str),
{
    let response = client(3600)
        .post(format!("{}/api/pull", base))
        .json(&serde_json::json!({ "model": model, "stream": true }))
        .send()?
        .error_for_status()?;

    let reader = std::io::BufReader::new(response);
    for line in reader.lines() {
        let line = line?;
        if line.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&line) {
            let status = val["status"].as_str().unwrap_or("").to_string();
            let completed = val["completed"].as_u64().unwrap_or(0);
            let total = val["total"].as_u64().unwrap_or(0);
            let fraction = if total > 0 {
                (completed as f32 / total as f32).min(1.0)
            } else {
                0.0
            };
            on_progress(fraction, &status);
        }
    }
    on_progress(1.0, "complete");
    Ok(())
}

// ---------------------------------------------------------------------------
// Currently-loaded models (/api/ps)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct LoadedModel {
    pub name: String,
    /// VRAM consumed by this model in MiB.
    pub size_vram_mb: u64,
}

pub fn list_loaded_models(base: &str) -> Result<Vec<LoadedModel>> {
    #[derive(Deserialize)]
    struct Resp {
        #[serde(default)]
        models: Vec<Entry>,
    }
    #[derive(Deserialize)]
    struct Entry {
        name: String,
        #[serde(default)]
        size_vram: u64,
    }

    let resp: Resp = client(5)
        .get(format!("{}/api/ps", base))
        .send()?
        .json()?;

    Ok(resp
        .models
        .into_iter()
        .map(|e| LoadedModel {
            name: e.name,
            size_vram_mb: e.size_vram / (1024 * 1024),
        })
        .collect())
}

/// Force-unload a model from VRAM by sending a generate request with keep_alive=0.
pub fn unload_model(base: &str, model: &str) -> Result<()> {
    client(10)
        .post(format!("{}/api/generate", base))
        .json(&serde_json::json!({ "model": model, "keep_alive": 0 }))
        .send()?;
    Ok(())
}

/// Returns the directory where Ollama stores model blobs.
/// Respects the OLLAMA_MODELS env var; falls back to the platform default.
pub fn models_dir() -> PathBuf {
    if let Ok(p) = std::env::var("OLLAMA_MODELS") {
        return PathBuf::from(p);
    }
    if let Some(home) = dirs::home_dir() {
        if cfg!(windows) {
            // %USERPROFILE%\.ollama\models
            home.join(".ollama").join("models")
        } else if cfg!(target_os = "macos") {
            home.join(".ollama").join("models")
        } else {
            home.join(".ollama").join("models")
        }
    } else {
        PathBuf::from(".ollama/models")
    }
}

/// Fetch the short description for a model from its ollama.com library page.
/// Returns `None` if the page is unreachable or has no description meta tag.
pub fn fetch_model_description(model_name: &str) -> Option<String> {
    let html = client(10)
        .get(format!("https://ollama.com/library/{}", model_name))
        .send()
        .ok()?
        .text()
        .ok()?;

    // Try og:description first (always present when description exists)
    for marker in &["property=\"og:description\"", "name=\"description\""] {
        if let Some(pos) = html.find(marker) {
            let after = &html[pos..];
            if let Some(c) = after.find("content=\"") {
                let start = pos + c + 9;
                if let Some(end) = html[start..].find('"') {
                    let raw = &html[start..start + end];
                    if !raw.is_empty() {
                        return Some(decode_html_entities(raw));
                    }
                }
            }
        }
    }
    None
}

fn decode_html_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

// ---------------------------------------------------------------------------
// HuggingFace Hub
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct HfModel {
    pub model_id: String,  // "bartowski/Meta-Llama-3.1-8B-Instruct-GGUF"
    pub downloads: u64,
}

#[derive(Debug, Clone)]
pub struct HfFile {
    pub rfilename: String, // "Meta-Llama-3.1-8B-Instruct-Q4_K_M.gguf"
    pub size_bytes: u64,
}

impl HfFile {
    pub fn size_gb(&self) -> f32 {
        self.size_bytes as f32 / (1024.0 * 1024.0 * 1024.0)
    }

    pub fn quant_label(&self) -> String {
        extract_quant_label(&self.rfilename)
    }
}

/// Extract the quantization label from a GGUF filename.
/// "Meta-Llama-3.1-8B-Instruct-Q4_K_M.gguf" → "Q4_K_M"
pub fn extract_quant_label(filename: &str) -> String {
    let stem = filename.trim_end_matches(".gguf");
    let upper = stem.to_uppercase();
    for q in &[
        "Q2_K_L", "Q3_K_XL", "Q3_K_L", "Q3_K_M", "Q3_K_S",
        "Q4_K_XL", "Q4_K_L", "Q4_K_M", "Q4_K_S", "Q4_0", "Q4_1",
        "Q5_K_M", "Q5_K_S", "Q5_0", "Q5_1",
        "Q6_K_L", "Q6_K", "Q8_0",
        "IQ1_S", "IQ1_M", "IQ2_M", "IQ2_S", "IQ2_XS", "IQ2_XXS",
        "IQ3_M", "IQ3_S", "IQ3_XS", "IQ3_XXS", "IQ4_NL", "IQ4_XS",
        "BF16", "F16", "FP16",
    ] {
        if upper.contains(q) {
            return q.to_string();
        }
    }
    stem.rsplit('-').next().unwrap_or(stem).to_string()
}

/// Search HuggingFace Hub for GGUF models matching `query`, sorted by downloads.
pub fn search_hf_gguf(query: &str) -> Result<Vec<HfModel>> {
    if query.trim().is_empty() {
        return Ok(vec![]);
    }
    let json: serde_json::Value = client(15)
        .get("https://huggingface.co/api/models")
        .query(&[
            ("search", query.trim()),
            ("filter", "gguf"),
            ("sort", "downloads"),
            ("limit", "20"),
            ("full", "false"),
        ])
        .send()?
        .json()?;
    parse_hf_models(&json)
}

/// Fetch the most-downloaded GGUF models from HuggingFace Hub.
pub fn list_hf_popular_gguf() -> Result<Vec<HfModel>> {
    let json: serde_json::Value = client(15)
        .get("https://huggingface.co/api/models")
        .query(&[
            ("filter", "gguf"),
            ("sort", "downloads"),
            ("limit", "30"),
            ("full", "false"),
        ])
        .send()?
        .json()?;
    parse_hf_models(&json)
}

fn parse_hf_models(json: &serde_json::Value) -> Result<Vec<HfModel>> {
    let arr = json.as_array().cloned().unwrap_or_default();
    Ok(arr
        .into_iter()
        .filter_map(|v| {
            let model_id = v.get("id")
                .or_else(|| v.get("modelId"))
                .and_then(|n| n.as_str())?
                .to_string();
            let downloads = v.get("downloads").and_then(|d| d.as_u64()).unwrap_or(0);
            Some(HfModel { model_id, downloads })
        })
        .collect())
}

/// List GGUF files in a HuggingFace repository, sorted by size ascending.
pub fn list_hf_repo_files(model_id: &str) -> Result<Vec<HfFile>> {
    let json: serde_json::Value = client(15)
        .get(format!("https://huggingface.co/api/models/{}", model_id))
        .query(&[("blobs", "true")])
        .send()?
        .json()?;

    let siblings = json
        .get("siblings")
        .and_then(|s| s.as_array())
        .cloned()
        .unwrap_or_default();

    let mut files: Vec<HfFile> = siblings
        .iter()
        .filter_map(|s| {
            let name = s.get("rfilename")?.as_str()?;
            if !name.ends_with(".gguf") {
                return None;
            }
            let size = s.get("size").and_then(|sz| sz.as_u64()).unwrap_or(0);
            Some(HfFile { rfilename: name.to_string(), size_bytes: size })
        })
        .collect();

    files.sort_by_key(|f| f.size_bytes);
    Ok(files)
}

/// Shorten a HF model_id to a display-friendly name.
/// "bartowski/Meta-Llama-3.1-8B-Instruct-GGUF" → "Meta-Llama-3.1-8B-Instruct"
pub fn hf_short_name(model_id: &str) -> String {
    let repo = model_id.splitn(2, '/').nth(1).unwrap_or(model_id);
    repo.trim_end_matches("-GGUF")
        .trim_end_matches("-gguf")
        .to_string()
}

/// Format a download count for display: 1_234_567 → "1.2M", 45_000 → "45K".
pub fn format_downloads(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.0}K", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// "qwen3-coder:30b" matches "qwen3-coder:30b".
/// "phi4-mini:latest" matches configured tag "phi4-mini" (no explicit tag → :latest).
pub fn tag_matches(local: &str, configured: &str) -> bool {
    if local == configured {
        return true;
    }
    if !configured.contains(':') {
        return local == format!("{}:latest", configured)
            || local.split(':').next() == Some(configured);
    }
    false
}
