use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Deserialize)]
struct TagsResponse {
    models: Vec<OllamaTag>,
}

#[derive(Deserialize)]
struct OllamaTag {
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: String,
}

/// A model present in the local Ollama library.
#[derive(Debug, Clone)]
pub struct LocalModel {
    pub name: String,
    /// Disk footprint in bytes as reported by Ollama's /api/tags.
    pub size_bytes: u64,
    /// Content-digest of the local manifest (e.g. "sha256:abc123…").
    pub digest: String,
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

/// Search the Ollama library using the JSON search API.
/// Falls back to treating the query as an exact model name if the API returns nothing.
pub fn search_registry(query: &str) -> Result<Vec<RegistryModel>> {
    if query.trim().is_empty() {
        return Ok(vec![]);
    }
    search_registry_at("https://ollama.com", query)
}

fn search_registry_at(base: &str, query: &str) -> Result<Vec<RegistryModel>> {
    let json: serde_json::Value = client(10)
        .get(format!("{}/api/search", base))
        .query(&[("q", query.trim()), ("p", "1")])
        .send()?
        .json()?;

    let arr = json
        .get("models")
        .and_then(|m| m.as_array())
        .cloned()
        .unwrap_or_default();

    let mut seen = std::collections::HashSet::new();
    let mut results: Vec<RegistryModel> = arr
        .into_iter()
        .filter_map(|v| {
            let full_name = v.get("name")?.as_str()?.to_string();
            // Entries are "family:tag" — extract just the family name.
            let family = full_name
                .split(':')
                .next()
                .unwrap_or(&full_name)
                .to_string();
            let description = v
                .get("description")
                .and_then(|d| d.as_str())
                .unwrap_or("")
                .to_string();
            if family.is_empty() || !seen.insert(family.clone()) {
                return None;
            }
            Some(RegistryModel {
                name: family,
                description,
            })
        })
        .collect();

    // Fallback: treat the query as an exact name when the API returns nothing.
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
    check_registry_at("https://registry.ollama.ai", model_name)
}

fn check_registry_at(registry_base: &str, model_name: &str) -> Option<bool> {
    match client(5)
        .head(format!(
            "{}/v2/library/{}/manifests/latest",
            registry_base, model_name
        ))
        .send()
    {
        Ok(r) => match r.status().as_u16() {
            200 => Some(true),
            404 => Some(false),
            _ => None,
        },
        Err(_) => None,
    }
}

/// Fetch trending Ollama models, deduplicate by family name, and apply a
/// GPU VRAM filter.  Results are cached in `{data_dir}/model_index.json`
/// for up to 24 hours so the popular panel works offline.
/// Pass `gpu_total_mb = 0` to skip VRAM filtering.
pub fn list_popular_families(gpu_total_mb: u64) -> Result<Vec<RegistryModel>> {
    list_popular_families_at("https://ollama.com", gpu_total_mb)
}

fn list_popular_families_at(base: &str, gpu_total_mb: u64) -> Result<Vec<RegistryModel>> {
    // Try network; on failure fall back to disk cache.
    let raw = fetch_popular_raw(base).or_else(|_| load_popular_cache())?;
    Ok(filter_popular_results(raw, gpu_total_mb))
}

/// Cache path for the raw popular-models JSON.
fn popular_cache_path() -> PathBuf {
    crate::config::data_dir().join("model_index.json")
}

/// Fetch fresh JSON from the API and update the on-disk cache.
fn fetch_popular_raw(base: &str) -> Result<serde_json::Value> {
    let json: serde_json::Value = client(10)
        .get(format!("{}/api/tags", base))
        .query(&[("p", "1")])
        .send()?
        .json()?;
    // Persist for offline use (best-effort; ignore write errors).
    if let Ok(text) = serde_json::to_string(&json) {
        let _ = std::fs::write(popular_cache_path(), text);
    }
    Ok(json)
}

/// Load the cached JSON if it exists and was written within the last 24 hours.
fn load_popular_cache() -> Result<serde_json::Value> {
    let path = popular_cache_path();
    let metadata = std::fs::metadata(&path)?;
    let age = metadata
        .modified()
        .ok()
        .and_then(|t| t.elapsed().ok())
        .unwrap_or(std::time::Duration::MAX);
    anyhow::ensure!(
        age < std::time::Duration::from_secs(86_400),
        "model index cache is stale"
    );
    let text = std::fs::read_to_string(&path)?;
    Ok(serde_json::from_str(&text)?)
}

fn filter_popular_results(json: serde_json::Value, gpu_total_mb: u64) -> Vec<RegistryModel> {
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
        let (family, tag) = match full_name.find(':') {
            Some(pos) => (
                full_name[..pos].to_string(),
                full_name[pos + 1..].to_string(),
            ),
            None => (full_name.clone(), String::new()),
        };
        let fits = if gpu_total_mb == 0 {
            true
        } else if let Some(vram_gb) = estimate_vram_gb(&tag) {
            (vram_gb * 1024.0) as u64 <= gpu_total_mb
        } else {
            true // include unknown-size families; tag-fetch will filter later
        };
        let description = v
            .get("description")
            .and_then(|d| d.as_str())
            .unwrap_or("")
            .to_string();
        if fits && seen.insert(family.clone()) {
            results.push(RegistryModel {
                name: family,
                description,
            });
        }
    }

    results
}

/// List the size variants for a model family using the OCI registry tags API.
/// Returns tags that have a parseable VRAM estimate, sorted smallest-first.
pub fn list_registry_tags(model_name: &str) -> Result<Vec<String>> {
    list_registry_tags_at("https://registry.ollama.ai", model_name)
}

fn list_registry_tags_at(registry_base: &str, model_name: &str) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct TagList {
        #[serde(default)]
        tags: Vec<String>,
    }

    let resp: TagList = client(15)
        .get(format!(
            "{}/v2/library/{}/tags/list",
            registry_base, model_name
        ))
        .header("Accept", "application/json")
        .send()?
        .json()?;

    // Keep only tags that look like size variants (have a VRAM estimate).
    // This filters out "latest", digest-style hashes, and preview/rc suffixes
    // that don't carry size information.
    let mut tags: Vec<String> = resp
        .tags
        .into_iter()
        .filter(|t| t != "latest" && estimate_vram_gb(t).is_some())
        .collect();

    tags.dedup();
    tags.sort_by(|a, b| {
        estimate_vram_gb(a)
            .unwrap_or(f32::MAX)
            .partial_cmp(&estimate_vram_gb(b).unwrap_or(f32::MAX))
            .unwrap_or(std::cmp::Ordering::Equal)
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
                        let billions = if suffix == b't' {
                            params * 1000.0
                        } else {
                            params
                        };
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

pub fn list_local_models(base: &str) -> Result<Vec<LocalModel>> {
    let resp: TagsResponse = client(5).get(format!("{}/api/tags", base)).send()?.json()?;
    Ok(resp
        .models
        .into_iter()
        .map(|m| LocalModel {
            name: m.name,
            size_bytes: m.size,
            digest: m.digest,
        })
        .collect())
}

/// Returns the `Docker-Content-Digest` header value from a registry manifest HEAD
/// request, or `None` on network error, non-success status, or missing header.
pub fn fetch_manifest_digest(model_name: &str, tag: &str) -> Option<String> {
    fetch_manifest_digest_at("https://registry.ollama.ai", model_name, tag)
}

fn fetch_manifest_digest_at(registry_base: &str, model_name: &str, tag: &str) -> Option<String> {
    let resp = client(8)
        .head(format!(
            "{}/v2/library/{}/manifests/{}",
            registry_base, model_name, tag
        ))
        .send()
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.headers()
        .get("Docker-Content-Digest")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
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
///
/// Setting `cancel` to `true` between chunks aborts the pull and returns an error
/// whose message contains "cancelled".
pub fn pull_model<F>(
    base: &str,
    model: &str,
    cancel: &std::sync::atomic::AtomicBool,
    mut on_progress: F,
) -> Result<()>
where
    F: FnMut(f32, &str),
{
    use std::sync::atomic::Ordering;

    let response = client(3600)
        .post(format!("{}/api/pull", base))
        .json(&serde_json::json!({ "model": model, "stream": true }))
        .send()?
        .error_for_status()?;

    let reader = std::io::BufReader::new(response);
    for line in reader.lines() {
        if cancel.load(Ordering::Relaxed) {
            return Err(anyhow::anyhow!("cancelled"));
        }
        let line = line?;
        if line.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&line) {
            if let Some(err) = val["error"].as_str() {
                return Err(anyhow::anyhow!("{}", err));
            }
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

    let resp: Resp = client(5).get(format!("{}/api/ps", base)).send()?.json()?;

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
    pub model_id: String, // "bartowski/Meta-Llama-3.1-8B-Instruct-GGUF"
    pub downloads: u64,
    pub description: Option<String>,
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

    /// `true` when this file is one shard of a multi-part split.
    /// Ollama cannot pull split GGUFs (ollama/ollama#5245).
    #[allow(dead_code)]
    pub fn is_split(&self) -> bool {
        is_split_gguf(&self.rfilename)
    }
}

/// A group of split GGUF shards that together form one quantization variant.
/// llama.cpp loads all shards by passing only the first (`-00001-of-N`).
#[derive(Debug, Clone, Default)]
pub struct HfFileSplit {
    /// Quantization label shared by all shards (e.g. `"Q5_K_S"`).
    pub quant: String,
    /// Shards in index order (`00001` → `0000N`). Used by the M9 download thread.
    #[allow(dead_code)]
    pub parts: Vec<HfFile>,
    /// Sum of `size_bytes` across all shards.
    pub total_bytes: u64,
    /// Number of shards (equal to `parts.len()`).
    pub shard_count: u32,
}

impl HfFileSplit {
    pub fn size_gb(&self) -> f32 {
        self.total_bytes as f32 / (1024.0 * 1024.0 * 1024.0)
    }
}

/// Combined result from [`list_hf_repo_files`].
#[derive(Debug, Default)]
pub struct HfRepoInfo {
    /// Single-file GGUFs that Ollama can pull directly, sorted by size.
    pub files: Vec<HfFile>,
    /// Multi-shard groups that require llama.cpp, sorted by total size.
    pub split_groups: Vec<HfFileSplit>,
    pub description: Option<String>,
}

/// Returns `true` for split-shard GGUF filenames like
/// `model-Q5_K_S-00001-of-00003.gguf`.
fn is_split_gguf(name: &str) -> bool {
    let stem = name.trim_end_matches(".gguf");
    let Some(of_pos) = stem.find("-of-") else {
        return false;
    };
    let after = &stem[of_pos + 4..];
    let before = &stem[..of_pos];
    !after.is_empty()
        && after.chars().all(|c| c.is_ascii_digit())
        && before
            .rfind('-')
            .map(|dash| {
                let idx = &before[dash + 1..];
                !idx.is_empty() && idx.chars().all(|c| c.is_ascii_digit())
            })
            .unwrap_or(false)
}

/// Extract the quantization label from a GGUF filename.
/// "Meta-Llama-3.1-8B-Instruct-Q4_K_M.gguf" → "Q4_K_M"
pub fn extract_quant_label(filename: &str) -> String {
    let stem = filename.trim_end_matches(".gguf");
    let upper = stem.to_uppercase();
    for q in &[
        "Q2_K_L", "Q3_K_XL", "Q3_K_L", "Q3_K_M", "Q3_K_S", "Q4_K_XL", "Q4_K_L", "Q4_K_M", "Q4_K_S",
        "Q4_0", "Q4_1", "Q5_K_M", "Q5_K_S", "Q5_0", "Q5_1", "Q6_K_L", "Q6_K", "Q8_0", "IQ1_S",
        "IQ1_M", "IQ2_M", "IQ2_S", "IQ2_XS", "IQ2_XXS", "IQ3_M", "IQ3_S", "IQ3_XS", "IQ3_XXS",
        "IQ4_NL", "IQ4_XS", "BF16", "F16", "FP16",
    ] {
        if upper.contains(q) {
            return q.to_string();
        }
    }
    stem.rsplit('-').next().unwrap_or(stem).to_string()
}

/// Search HuggingFace Hub for GGUF models matching `query`, sorted by downloads.
pub fn search_hf_gguf(query: &str) -> Result<Vec<HfModel>> {
    search_hf_gguf_at("https://huggingface.co", query)
}

fn search_hf_gguf_at(hf_base: &str, query: &str) -> Result<Vec<HfModel>> {
    if query.trim().is_empty() {
        return Ok(vec![]);
    }
    let json: serde_json::Value = client(15)
        .get(format!("{}/api/models", hf_base))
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
    list_hf_popular_gguf_at("https://huggingface.co")
}

fn list_hf_popular_gguf_at(hf_base: &str) -> Result<Vec<HfModel>> {
    let json: serde_json::Value = client(15)
        .get(format!("{}/api/models", hf_base))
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
            let model_id = v
                .get("id")
                .or_else(|| v.get("modelId"))
                .and_then(|n| n.as_str())?
                .to_string();
            let downloads = v.get("downloads").and_then(|d| d.as_u64()).unwrap_or(0);
            let description = v
                .get("description")
                .and_then(|d| d.as_str())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            Some(HfModel {
                model_id,
                downloads,
                description,
            })
        })
        .collect())
}

/// List GGUF files in a HuggingFace repository.
/// Returns single-file GGUFs (Ollama-pullable) and split-shard groups
/// (llama.cpp only) separately, plus the model card description.
pub fn list_hf_repo_files(model_id: &str) -> Result<HfRepoInfo> {
    list_hf_repo_files_at("https://huggingface.co", model_id)
}

fn list_hf_repo_files_at(hf_base: &str, model_id: &str) -> Result<HfRepoInfo> {
    let json: serde_json::Value = client(15)
        .get(format!("{}/api/models/{}", hf_base, model_id))
        .query(&[("blobs", "true")])
        .send()?
        .json()?;

    let description = json
        .get("description")
        .and_then(|d| d.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let siblings = json
        .get("siblings")
        .and_then(|s| s.as_array())
        .cloned()
        .unwrap_or_default();

    let mut singles: Vec<HfFile> = Vec::new();
    let mut shards: Vec<HfFile> = Vec::new();

    for s in &siblings {
        let Some(name) = s.get("rfilename").and_then(|n| n.as_str()) else {
            continue;
        };
        if !name.ends_with(".gguf") {
            continue;
        }
        let size = s.get("size").and_then(|sz| sz.as_u64()).unwrap_or(0);
        let file = HfFile {
            rfilename: name.to_string(),
            size_bytes: size,
        };
        if is_split_gguf(name) {
            shards.push(file);
        } else {
            singles.push(file);
        }
    }

    singles.sort_by_key(|f| f.size_bytes);
    let split_groups = group_split_shards(shards);

    Ok(HfRepoInfo {
        files: singles,
        split_groups,
        description,
    })
}

/// Extract the 1-based shard index from a split GGUF filename.
/// `"model-Q5_K_S-00002-of-00003.gguf"` → `2`
fn shard_index(name: &str) -> u32 {
    let stem = name.trim_end_matches(".gguf");
    stem.rfind("-of-")
        .and_then(|of_pos| {
            let before = &stem[..of_pos];
            before
                .rfind('-')
                .and_then(|dash| before[dash + 1..].parse().ok())
        })
        .unwrap_or(0)
}

/// Group raw shard files by quant label, sort shards within each group
/// by index, and return groups sorted by total size ascending.
fn group_split_shards(shards: Vec<HfFile>) -> Vec<HfFileSplit> {
    use std::collections::HashMap;
    let mut by_quant: HashMap<String, Vec<HfFile>> = HashMap::new();
    for file in shards {
        by_quant.entry(file.quant_label()).or_default().push(file);
    }
    let mut groups: Vec<HfFileSplit> = by_quant
        .into_iter()
        .map(|(quant, mut parts)| {
            parts.sort_by_key(|f| shard_index(&f.rfilename));
            let total_bytes = parts.iter().map(|f| f.size_bytes).sum();
            let shard_count = parts.len() as u32;
            HfFileSplit {
                quant,
                parts,
                total_bytes,
                shard_count,
            }
        })
        .collect();
    groups.sort_by_key(|g| g.total_bytes);
    groups
}

/// Shorten a HF model_id to a display-friendly name.
/// "bartowski/Meta-Llama-3.1-8B-Instruct-GGUF" → "Meta-Llama-3.1-8B-Instruct"
pub fn hf_short_name(model_id: &str) -> String {
    let repo = model_id.split_once('/').map(|x| x.1).unwrap_or(model_id);
    repo.trim_end_matches("-GGUF")
        .trim_end_matches("-gguf")
        .to_string()
}

// ---------------------------------------------------------------------------
// Split GGUF download
// ---------------------------------------------------------------------------

/// Persisted state for an in-progress or completed split download.
/// Written to `.manifest.json` inside the shard directory after each
/// shard completes so interrupted downloads can resume from where they left off.
#[derive(Debug, Serialize, Deserialize)]
pub struct SplitManifest {
    pub model_id: String,
    pub quant: String,
    pub total_bytes: u64,
    pub parts: Vec<ManifestPart>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ManifestPart {
    pub rfilename: String,
    pub size_bytes: u64,
    pub done: bool,
}

/// Local directory for storing the shards of one quant variant.
/// `{data_dir}/models/{sanitized_model_id}/{quant}/`
pub fn split_download_dir(data_dir: &Path, model_id: &str, quant: &str) -> PathBuf {
    let safe_id = model_id.replace('/', "_");
    data_dir.join("models").join(safe_id).join(quant)
}

/// Download one GGUF shard from the HuggingFace CDN with streaming progress.
/// `on_progress` receives the number of bytes received so far for this shard.
pub fn download_hf_shard<F>(
    model_id: &str,
    rfilename: &str,
    dest: &Path,
    cancel: &std::sync::atomic::AtomicBool,
    mut on_progress: F,
) -> Result<()>
where
    F: FnMut(u64),
{
    use std::io::{Read, Write};
    use std::sync::atomic::Ordering;

    let url = format!(
        "https://huggingface.co/{}/resolve/main/{}",
        model_id, rfilename
    );
    let mut response = client(7200).get(&url).send()?.error_for_status()?;

    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut file = std::fs::File::create(dest)?;
    let mut received: u64 = 0;
    let mut buf = vec![0u8; 65536]; // 64 KB chunks

    loop {
        if cancel.load(Ordering::Relaxed) {
            drop(file);
            let _ = std::fs::remove_file(dest); // clean up partial file
            return Err(anyhow::anyhow!("cancelled"));
        }
        let n = response.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        received += n as u64;
        on_progress(received);
    }
    Ok(())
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // --- estimate_vram_gb ---

    #[test]
    fn split_gguf_detected() {
        assert!(is_split_gguf("model-Q5_K_S-00001-of-00003.gguf"));
        assert!(is_split_gguf("Qwen3-Coder-Next-Q8_0-00002-of-00005.gguf"));
        assert!(!is_split_gguf("model-Q5_K_M.gguf"));
        assert!(!is_split_gguf("model-F16.gguf"));
        // "-of-" present but not digit-only parts — not a split shard
        assert!(!is_split_gguf("model-state-of-the-art-Q4_K_M.gguf"));
    }

    #[test]
    fn vram_estimate_common_sizes() {
        assert!((estimate_vram_gb("8b").unwrap() - 4.8).abs() < 0.01);
        assert!((estimate_vram_gb("30b").unwrap() - 18.0).abs() < 0.01);
        assert!((estimate_vram_gb("72b").unwrap() - 43.2).abs() < 0.1);
        assert!((estimate_vram_gb("671b").unwrap() - 402.6).abs() < 0.1);
    }

    #[test]
    fn vram_estimate_trillions() {
        // "1t" → 1 * 1000 * 0.6 = 600 GB
        let v = estimate_vram_gb("1t").unwrap();
        assert!((v - 600.0).abs() < 1.0);
    }

    #[test]
    fn vram_estimate_unknown_tags_return_none() {
        assert!(estimate_vram_gb("latest").is_none());
        assert!(estimate_vram_gb("").is_none());
        assert!(estimate_vram_gb("preview").is_none());
        assert!(estimate_vram_gb("instruct").is_none());
    }

    #[test]
    fn vram_estimate_returns_some_for_decimal_param_tags() {
        // "3.8b" — parser finds the "8" digit group before 'b'; returns Some
        assert!(estimate_vram_gb("3.8b").is_some());
    }

    // --- extract_quant_label ---

    #[test]
    fn quant_label_common_types() {
        assert_eq!(extract_quant_label("model-Q4_K_M.gguf"), "Q4_K_M");
        assert_eq!(extract_quant_label("model-Q8_0.gguf"), "Q8_0");
        assert_eq!(extract_quant_label("model-BF16.gguf"), "BF16");
        assert_eq!(extract_quant_label("model-IQ3_M.gguf"), "IQ3_M");
        assert_eq!(extract_quant_label("model-F16.gguf"), "F16");
        assert_eq!(extract_quant_label("model-Q2_K_L.gguf"), "Q2_K_L");
        assert_eq!(extract_quant_label("model-Q5_K_M.gguf"), "Q5_K_M");
    }

    #[test]
    fn quant_label_unknown_falls_back_to_last_segment() {
        assert_eq!(extract_quant_label("mymodel-custom.gguf"), "custom");
    }

    // --- hf_short_name ---

    #[test]
    fn hf_short_name_strips_gguf_suffix() {
        assert_eq!(
            hf_short_name("bartowski/Meta-Llama-3.1-8B-Instruct-GGUF"),
            "Meta-Llama-3.1-8B-Instruct"
        );
    }

    #[test]
    fn hf_short_name_no_gguf_suffix() {
        assert_eq!(
            hf_short_name("mistralai/Mistral-7B-Instruct-v0.3"),
            "Mistral-7B-Instruct-v0.3"
        );
    }

    #[test]
    fn hf_short_name_no_username_prefix() {
        assert_eq!(hf_short_name("SomeModel-GGUF"), "SomeModel");
    }

    // --- format_downloads ---

    #[test]
    fn format_downloads_millions() {
        assert_eq!(format_downloads(1_234_567), "1.2M");
        assert_eq!(format_downloads(1_000_000), "1.0M");
    }

    #[test]
    fn format_downloads_thousands() {
        assert_eq!(format_downloads(45_000), "45K");
        assert_eq!(format_downloads(1_000), "1K");
    }

    #[test]
    fn format_downloads_small() {
        assert_eq!(format_downloads(999), "999");
        assert_eq!(format_downloads(0), "0");
    }

    // --- tag_matches ---

    #[test]
    fn tag_matches_exact() {
        assert!(tag_matches("qwen3-coder:30b", "qwen3-coder:30b"));
    }

    #[test]
    fn tag_matches_implicit_latest() {
        assert!(tag_matches("phi4-mini:latest", "phi4-mini"));
        assert!(tag_matches("phi4-mini", "phi4-mini"));
    }

    #[test]
    fn tag_matches_no_match() {
        assert!(!tag_matches("phi4-mini:3.8b", "phi4-mini:latest"));
        assert!(!tag_matches("llama3:8b", "llama3:70b"));
    }

    // --- Ollama HTTP API (integration, mockito) ---

    #[test]
    fn list_local_models_parses_response() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("GET", "/api/tags")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"models":[{"name":"llama3:8b","size":4831838208,"digest":"sha256:abc"},{"name":"phi4-mini:latest","size":0,"digest":""}]}"#)
            .create();

        let models = list_local_models(&server.url()).unwrap();
        assert_eq!(models.len(), 2);
        assert!(models.iter().any(|m| m.name == "llama3:8b"));
        assert!(models.iter().any(|m| m.name == "phi4-mini:latest"));
        let llama = models.iter().find(|m| m.name == "llama3:8b").unwrap();
        assert_eq!(llama.size_bytes, 4831838208);
        assert_eq!(llama.digest, "sha256:abc");
    }

    #[test]
    fn list_loaded_models_parses_vram_size() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("GET", "/api/ps")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"models":[{"name":"llama3:8b","size_vram":4831838208}]}"#)
            .create();

        let loaded = list_loaded_models(&server.url()).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "llama3:8b");
        // 4831838208 bytes / (1024*1024) ≈ 4608 MiB
        assert!(loaded[0].size_vram_mb > 4000);
    }

    #[test]
    fn list_loaded_models_empty_ps() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("GET", "/api/ps")
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"{"models":[]}"#)
            .create();

        let loaded = list_loaded_models(&server.url()).unwrap();
        assert!(loaded.is_empty());
    }

    #[test]
    fn pull_model_reports_progress_and_completes() {
        let mut server = mockito::Server::new();
        let body = concat!(
            "{\"status\":\"pulling manifest\"}\n",
            "{\"status\":\"downloading\",\"completed\":500,\"total\":1000}\n",
            "{\"status\":\"success\",\"completed\":1000,\"total\":1000}\n",
        );
        let _m = server
            .mock("POST", "/api/pull")
            .with_status(200)
            .with_body(body)
            .create();

        let cancel = std::sync::atomic::AtomicBool::new(false);
        let mut fractions: Vec<f32> = vec![];
        pull_model(&server.url(), "test-model", &cancel, |f, _| {
            fractions.push(f)
        })
        .unwrap();

        assert!(fractions.contains(&0.5));
        // final "complete" callback always fires at 1.0
        assert_eq!(*fractions.last().unwrap(), 1.0);
    }

    #[test]
    fn pull_model_cancel_flag_aborts_mid_stream() {
        let mut server = mockito::Server::new();
        // Three lines: cancel is set during line-2 callback; line-3 triggers the check.
        let body = concat!(
            "{\"status\":\"pulling manifest\"}\n",
            "{\"status\":\"downloading\",\"completed\":100,\"total\":1000}\n",
            "{\"status\":\"downloading\",\"completed\":200,\"total\":1000}\n",
        );
        let _m = server
            .mock("POST", "/api/pull")
            .with_status(200)
            .with_body(body)
            .create();

        let cancel = std::sync::atomic::AtomicBool::new(false);
        let result = pull_model(&server.url(), "test-model", &cancel, |f, _| {
            if f > 0.0 {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        });
        assert!(result.is_err());
        assert!(result.unwrap_err().to_string().contains("cancelled"));
    }

    // --- Manifest digest (integration, mockito) ---

    #[test]
    fn fetch_manifest_digest_returns_header_value() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("HEAD", "/v2/library/llama3/manifests/8b")
            .with_status(200)
            .with_header("Docker-Content-Digest", "sha256:deadbeef")
            .create();

        let digest = fetch_manifest_digest_at(&server.url(), "llama3", "8b");
        assert_eq!(digest, Some("sha256:deadbeef".to_string()));
    }

    #[test]
    fn fetch_manifest_digest_returns_none_on_404() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("HEAD", "/v2/library/unknown/manifests/8b")
            .with_status(404)
            .create();

        let digest = fetch_manifest_digest_at(&server.url(), "unknown", "8b");
        assert!(digest.is_none());
    }

    // --- Registry availability (integration, mockito) ---

    #[test]
    fn registry_200_means_available() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("HEAD", "/v2/library/llama3/manifests/latest")
            .with_status(200)
            .create();

        assert_eq!(check_registry_at(&server.url(), "llama3"), Some(true));
    }

    #[test]
    fn registry_404_means_unavailable() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("HEAD", "/v2/library/nonexistent/manifests/latest")
            .with_status(404)
            .create();

        assert_eq!(check_registry_at(&server.url(), "nonexistent"), Some(false));
    }

    #[test]
    fn registry_500_returns_none() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("HEAD", "/v2/library/broken/manifests/latest")
            .with_status(500)
            .create();

        assert_eq!(check_registry_at(&server.url(), "broken"), None);
    }

    // --- HuggingFace API (integration, mockito) ---

    #[test]
    fn search_hf_gguf_parses_model_list() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("GET", mockito::Matcher::Any)
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(r#"[{"id":"bartowski/Llama-3-GGUF","downloads":500000,"description":"Llama 3 GGUF quants"},{"id":"TheBloke/Mistral-GGUF","downloads":200000}]"#)
            .create();

        let models = search_hf_gguf_at(&server.url(), "llama").unwrap();
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].model_id, "bartowski/Llama-3-GGUF");
        assert_eq!(models[0].downloads, 500_000);
        assert_eq!(
            models[0].description.as_deref(),
            Some("Llama 3 GGUF quants")
        );
        assert!(models[1].description.is_none());
    }

    #[test]
    fn search_hf_gguf_empty_query_returns_empty() {
        // Should short-circuit without making a network call
        let models = search_hf_gguf_at("http://127.0.0.1:1", "  ").unwrap();
        assert!(models.is_empty());
    }

    #[test]
    fn list_hf_repo_files_filters_to_gguf_sorted_by_size() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("GET", mockito::Matcher::Any)
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                r#"{
                "siblings": [
                    {"rfilename": "README.md", "size": 1000},
                    {"rfilename": "model-Q8_0.gguf", "size": 8000000000},
                    {"rfilename": "model-Q4_K_M.gguf", "size": 4000000000}
                ]
            }"#,
            )
            .create();

        let info = list_hf_repo_files_at(&server.url(), "test/repo").unwrap();
        assert_eq!(info.files.len(), 2);
        assert!(info.split_groups.is_empty());
        // sorted by size ascending
        assert_eq!(info.files[0].rfilename, "model-Q4_K_M.gguf");
        assert_eq!(info.files[1].rfilename, "model-Q8_0.gguf");
        assert_eq!(info.files[0].quant_label(), "Q4_K_M");
    }

    #[test]
    fn list_hf_repo_files_groups_split_shards() {
        let mut server = mockito::Server::new();
        let _m = server
            .mock("GET", mockito::Matcher::Any)
            .with_status(200)
            .with_header("content-type", "application/json")
            .with_body(
                r#"{
                "description": "Large model repo",
                "siblings": [
                    {"rfilename": "model-Q4_K_M.gguf", "size": 4000000000},
                    {"rfilename": "model-Q5_K_S-00001-of-00003.gguf", "size": 5000000000},
                    {"rfilename": "model-Q5_K_S-00002-of-00003.gguf", "size": 5000000000},
                    {"rfilename": "model-Q5_K_S-00003-of-00003.gguf", "size": 5000000000},
                    {"rfilename": "README.md", "size": 1000}
                ]
            }"#,
            )
            .create();

        let info = list_hf_repo_files_at(&server.url(), "test/big-repo").unwrap();
        // Single-file GGUF goes into files
        assert_eq!(info.files.len(), 1);
        assert_eq!(info.files[0].rfilename, "model-Q4_K_M.gguf");
        // Three shards are grouped into one HfFileSplit
        assert_eq!(info.split_groups.len(), 1);
        let g = &info.split_groups[0];
        assert_eq!(g.quant, "Q5_K_S");
        assert_eq!(g.shard_count, 3);
        assert_eq!(g.total_bytes, 15_000_000_000);
        // Shards sorted by index
        assert_eq!(g.parts[0].rfilename, "model-Q5_K_S-00001-of-00003.gguf");
        assert_eq!(g.parts[2].rfilename, "model-Q5_K_S-00003-of-00003.gguf");
        assert_eq!(info.description.as_deref(), Some("Large model repo"));
    }

    #[test]
    fn shard_index_extracts_correctly() {
        assert_eq!(shard_index("model-Q5_K_S-00001-of-00003.gguf"), 1);
        assert_eq!(shard_index("model-Q5_K_S-00003-of-00003.gguf"), 3);
        assert_eq!(shard_index("model-Q4_K_M.gguf"), 0); // not a shard
    }

    #[test]
    fn split_manifest_round_trips_through_json() {
        let manifest = SplitManifest {
            model_id: "unsloth/Qwen3-Coder-Next-GGUF".to_string(),
            quant: "Q5_K_S".to_string(),
            total_bytes: 15_000_000_000,
            parts: vec![
                ManifestPart {
                    rfilename: "model-Q5_K_S-00001-of-00003.gguf".to_string(),
                    size_bytes: 5_000_000_000,
                    done: true,
                },
                ManifestPart {
                    rfilename: "model-Q5_K_S-00002-of-00003.gguf".to_string(),
                    size_bytes: 5_000_000_000,
                    done: false,
                },
                ManifestPart {
                    rfilename: "model-Q5_K_S-00003-of-00003.gguf".to_string(),
                    size_bytes: 5_000_000_000,
                    done: false,
                },
            ],
        };

        let json = serde_json::to_string_pretty(&manifest).unwrap();
        let restored: SplitManifest = serde_json::from_str(&json).unwrap();

        assert_eq!(restored.model_id, manifest.model_id);
        assert_eq!(restored.quant, manifest.quant);
        assert_eq!(restored.total_bytes, 15_000_000_000);
        assert_eq!(restored.parts.len(), 3);
        assert!(restored.parts[0].done);
        assert!(!restored.parts[1].done);
    }
}
