use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// App config (stored as TOML in the data directory)
// ---------------------------------------------------------------------------

/// Root configuration for llm-manager, stored as TOML in the platform data
/// directory (e.g. `~/.local/share/llm-manager/config.toml` on Linux).
///
/// All fields have `#[serde(default)]` so an empty or partial TOML file is
/// valid — missing fields are filled from defaults.  Adding new fields is
/// always backward-compatible.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    /// LiteLLM proxy server configuration (host, port, API key, database URL).
    #[serde(default)]
    pub server: ServerConfig,
    /// Configured models exposed through the LiteLLM proxy.
    #[serde(default)]
    pub models: Vec<ModelConfig>,
    /// MCP server definitions forwarded to LiteLLM.
    #[serde(default)]
    pub mcp_servers: Vec<McpServerConfig>,
    /// Hide the main window on launch when the proxy is already running.
    #[serde(default)]
    pub start_minimized: bool,
    /// Register llm-manager to start with the OS (platform-specific).
    #[serde(default)]
    pub launch_at_login: bool,
    /// Check GitHub releases for updates on startup.  Set to `false` to opt out.
    #[serde(default = "default_true")]
    pub auto_check_updates: bool,
}

fn default_true() -> bool {
    true
}

// ---------------------------------------------------------------------------
// Backend type
// ---------------------------------------------------------------------------

/// Routing backend for a configured model.
///
/// Controls which LiteLLM provider prefix is used in the generated YAML and
/// which health-check endpoint is polled for each server.  Defaults to
/// `Ollama` so that all existing `config.toml` files continue to work without
/// any migration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackendType {
    /// Local or remote Ollama server — uses `ollama/<tag>` provider prefix.
    #[default]
    Ollama,
    /// llama.cpp HTTP server (`llama-server`) — uses `openai/<name>` prefix.
    LlamaCpp,
    /// Generic OpenAI-compatible server: LM Studio, Llamafile, text-generation-webui.
    OpenAiCompat,
    /// vLLM serving engine — uses `openai/<name>` prefix (listed separately for display clarity).
    VLlm,
}

impl BackendType {
    /// Human-readable label shown in the GUI dropdown.
    pub fn label(&self) -> &'static str {
        match self {
            BackendType::Ollama => "Ollama",
            BackendType::LlamaCpp => "llama.cpp",
            BackendType::OpenAiCompat => "OpenAI-compatible",
            BackendType::VLlm => "vLLM",
        }
    }

    /// Default server base URL for each backend type.
    pub fn default_base(&self) -> String {
        match self {
            BackendType::Ollama => "http://localhost:11434".into(),
            BackendType::LlamaCpp => "http://localhost:8080".into(),
            BackendType::OpenAiCompat => "http://localhost:1234/v1".into(),
            BackendType::VLlm => "http://localhost:8000".into(),
        }
    }

    /// Returns `true` for the Ollama backend (Ollama-specific APIs available).
    pub fn is_ollama(&self) -> bool {
        matches!(self, BackendType::Ollama)
    }

    /// All variants in display order for GUI iteration.
    pub fn all() -> &'static [BackendType] {
        &[
            BackendType::Ollama,
            BackendType::LlamaCpp,
            BackendType::OpenAiCompat,
            BackendType::VLlm,
        ]
    }
}

// Used by serde's `skip_serializing_if` to omit the `backend` field from
// TOML when the value is the default (`Ollama`), preserving backward compat.
fn is_ollama_backend(b: &BackendType) -> bool {
    *b == BackendType::Ollama
}

// ---------------------------------------------------------------------------
// MCP server config
// ---------------------------------------------------------------------------

/// One MCP server entry. Either `url` (HTTP/SSE) or `command` (stdio) must be set.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct McpServerConfig {
    /// Identifier used as the key in the LiteLLM `mcp_servers` map.
    pub name: String,
    /// HTTP/SSE endpoint for servers that expose a persistent HTTP endpoint.
    /// Mutually exclusive with `command`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Executable path for stdio-based servers (LiteLLM spawns as a subprocess).
    /// Mutually exclusive with `url`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Arguments passed to the stdio command.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Environment variables injected into the stdio subprocess.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub env: HashMap<String, String>,
}

/// LiteLLM proxy server parameters stored under the `[server]` TOML section.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    /// Host address the LiteLLM process binds to. Defaults to `"localhost"`.
    #[serde(default = "default_host")]
    pub host: String,
    /// TCP port the LiteLLM proxy listens on. Defaults to `4000`.
    #[serde(default = "default_port")]
    pub port: u16,
    /// Bearer token required by the LiteLLM proxy (`master_key`).
    /// Generated on first run and persisted in `config.toml`.
    #[serde(default = "generate_api_key")]
    pub api_key: String,
    /// Optional database URL forwarded to LiteLLM.  When `None`, the proxy
    /// runs without a database (API works; admin UI and virtual keys require
    /// a database).  Accepts both PostgreSQL and SQLite URLs.
    #[serde(default)]
    pub database_url: Option<String>,
}

fn default_host() -> String {
    "localhost".into()
}
fn default_port() -> u16 {
    4000
}

/// Generates a cryptographically random 48-character hex key.
pub fn generate_api_key() -> String {
    use rand::Rng;
    let bytes: [u8; 24] = rand::rng().random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: default_host(),
            port: default_port(),
            api_key: generate_api_key(),
            database_url: None,
        }
    }
}

/// Returns the configured database URL, if any.
/// When None, LiteLLM runs without a database — the API works but the admin UI is disabled.
/// Set `database_url = "postgresql://user:pass@localhost/litellm"` in [server] to enable the UI.
pub fn effective_db_url(cfg: &ServerConfig) -> Option<String> {
    cfg.database_url
        .as_deref()
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(ToOwned::to_owned)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ModelConfig {
    /// Display name used as the model identifier in API calls.
    pub name: String,
    /// For Ollama: model tag, e.g. `"qwen3-coder:30b"`.
    /// For other backends: the model name as the server knows it.
    pub ollama_model: String,
    /// Server base URL.
    /// For Ollama: `"http://localhost:11434"`.
    /// For non-Ollama backends: the server's API base (e.g. `"http://localhost:8080"`).
    #[serde(default = "default_ollama_base")]
    pub ollama_base: String,
    /// Optional human-readable description.
    #[serde(default)]
    pub description: String,
    /// Approximate download size shown next to the Download button, e.g. `"19 GB"`.
    /// Empty for non-Ollama backends (nothing to download through llm-manager).
    #[serde(default)]
    pub size_hint: String,
    /// Routing backend.  Defaults to `Ollama`; omitted from TOML for Ollama
    /// models so that existing configs load without modification.
    #[serde(default, skip_serializing_if = "is_ollama_backend")]
    pub backend: BackendType,
    /// Optional per-model API key sent to the backend in `litellm_params`.
    /// Leave `None` for Ollama (the app-level `master_key` is used instead).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// Absolute path to the first model shard for llama.cpp backends.
    /// Set automatically after a split GGUF download completes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_path: Option<std::path::PathBuf>,
    /// Additional API model names that route to this model.
    /// Each alias creates an extra `model_list` entry in the LiteLLM YAML
    /// so callers can reference the model by any of its names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// Known Ollama size tags for this model family, e.g. `["8b", "30b"]`.
    /// Each tag creates a concrete LiteLLM entry so clients can switch sizes
    /// by model name without requiring the proxy mapping to be restarted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variant_tags: Vec<String>,
    /// TCP port for the llama-server instance serving this LlamaCpp model.
    /// Assigned automatically at startup via `allocate_llama_ports()`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub llama_server_port: Option<u16>,
}

fn default_ollama_base() -> String {
    "http://localhost:11434".into()
}

/// Assign a unique TCP port (starting from 8080) to every `LlamaCpp` model
/// that doesn't already have one.  Returns `true` if any port was assigned
/// (the caller should then save the config to disk).
pub fn allocate_llama_ports(cfg: &mut AppConfig) -> bool {
    let mut used: std::collections::HashSet<u16> = cfg
        .models
        .iter()
        .filter_map(|m| m.llama_server_port)
        .collect();
    let mut changed = false;
    for model in &mut cfg.models {
        if model.backend != BackendType::LlamaCpp || model.llama_server_port.is_some() {
            continue;
        }
        let mut port = 8080u16;
        while used.contains(&port) {
            port += 1;
        }
        model.llama_server_port = Some(port);
        used.insert(port);
        changed = true;
    }
    changed
}

impl AppConfig {
    pub fn default_with_models() -> Self {
        Self {
            server: ServerConfig::default(),
            mcp_servers: vec![],
            start_minimized: false,
            launch_at_login: false,
            auto_check_updates: true,
            models: vec![
                ModelConfig {
                    name: "qwen3-coder".into(),
                    ollama_model: "qwen3-coder:30b".into(),
                    ollama_base: default_ollama_base(),
                    description: "Primary Rust coding assistant".into(),
                    size_hint: "19 GB".into(),
                    ..Default::default()
                },
                ModelConfig {
                    name: "devstral".into(),
                    ollama_model: "devstral:24b".into(),
                    ollama_base: default_ollama_base(),
                    description: "Autonomous repo engineering agent".into(),
                    size_hint: "14 GB".into(),
                    ..Default::default()
                },
                ModelConfig {
                    name: "deepseek-r1".into(),
                    ollama_model: "deepseek-r1:32b".into(),
                    ollama_base: default_ollama_base(),
                    description: "Heavy debugging and reasoning specialist".into(),
                    size_hint: "20 GB".into(),
                    ..Default::default()
                },
                ModelConfig {
                    name: "phi4-mini".into(),
                    ollama_model: "phi4-mini".into(),
                    ollama_base: default_ollama_base(),
                    description: "Lightweight fallback for low-resource tasks".into(),
                    size_hint: "2.5 GB".into(),
                    ..Default::default()
                },
            ],
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path)
            .with_context(|| format!("Reading config: {}", path.display()))?;
        let mut cfg: Self =
            toml::from_str(&text).with_context(|| format!("Parsing config: {}", path.display()))?;
        cfg.backfill_size_hints();
        // Generate a key and persist it if the loaded config had none.
        if cfg.server.api_key.is_empty() {
            cfg.server.api_key = generate_api_key();
            let _ = cfg.save(path);
        }
        Ok(cfg)
    }

    /// Fill in `size_hint` from built-in defaults for any model that has none.
    fn backfill_size_hints(&mut self) {
        let defaults = Self::default_with_models();
        for model in &mut self.models {
            if model.size_hint.is_empty() {
                if let Some(def) = defaults
                    .models
                    .iter()
                    .find(|d| d.ollama_model == model.ollama_model)
                {
                    model.size_hint = def.size_hint.clone();
                }
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = toml::to_string_pretty(self)?;
        fs::write(path, text)?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// LiteLLM config (written as YAML for the litellm process)
// ---------------------------------------------------------------------------

/// Generates the litellm_config.yaml content from our app config.
pub fn generate_litellm_yaml(cfg: &AppConfig) -> Result<String> {
    use serde_yaml::Value;

    let model_list: Vec<Value> = cfg
        .models
        .iter()
        .flat_map(|m| {
            // LiteLLM provider prefix depends on the backend type.
            let model_str = match m.backend {
                BackendType::Ollama => format!("ollama/{}", m.ollama_model),
                BackendType::LlamaCpp | BackendType::OpenAiCompat | BackendType::VLlm => {
                    format!("openai/{}", m.ollama_model)
                }
            };
            let mut params = serde_json::json!({
                "model": model_str,
                "api_base": m.ollama_base,
            });
            if let Some(key) = &m.api_key {
                params["api_key"] = serde_json::Value::String(key.clone());
            }
            let mut entries = vec![model_list_entry(&m.name, params.clone())];

            // One extra entry per alias — same litellm_params, different model_name.
            entries.extend(
                m.aliases
                    .iter()
                    .map(|alias| model_list_entry(alias, params.clone())),
            );

            // For Ollama, expose every known size as its own concrete model.
            // This lets callers switch from `family:8b` to `family:30b` by
            // changing the request model, without rewriting the running proxy
            // alias or restarting LiteLLM.
            if m.backend == BackendType::Ollama {
                entries.extend(
                    ollama_variant_model_names(m)
                        .into_iter()
                        .filter(|model_name| model_name != &m.name)
                        .map(|model_name| {
                            let variant_params = serde_json::json!({
                                "model": format!("ollama/{model_name}"),
                                "api_base": m.ollama_base,
                            });
                            model_list_entry(&model_name, variant_params)
                        }),
                );
            }

            entries
        })
        .collect();

    let mut general_settings = serde_json::json!({
        "master_key": cfg.server.api_key,
    });
    if let Some(db_url) = effective_db_url(&cfg.server) {
        general_settings["database_url"] = serde_json::Value::String(db_url);
    }

    let mut doc_json = serde_json::json!({
        "model_list": model_list,
        "general_settings": general_settings,
    });

    if !cfg.mcp_servers.is_empty() {
        let mut mcp_map = serde_json::Map::new();
        for mcp in &cfg.mcp_servers {
            let mut entry = serde_json::Map::new();
            if let Some(url) = &mcp.url {
                entry.insert("url".to_string(), serde_json::Value::String(url.clone()));
            }
            if let Some(cmd) = &mcp.command {
                entry.insert(
                    "command".to_string(),
                    serde_json::Value::String(cmd.clone()),
                );
            }
            if !mcp.args.is_empty() {
                entry.insert("args".to_string(), serde_json::json!(mcp.args));
            }
            if !mcp.env.is_empty() {
                entry.insert("env".to_string(), serde_json::json!(mcp.env));
            }
            mcp_map.insert(mcp.name.clone(), serde_json::Value::Object(entry));
        }
        doc_json["mcp_servers"] = serde_json::Value::Object(mcp_map);
    }

    let doc = serde_yaml::to_value(doc_json)?;
    serde_yaml::to_string(&doc).context("Serializing litellm config YAML")
}

fn model_list_entry(model_name: &str, litellm_params: serde_json::Value) -> serde_yaml::Value {
    serde_yaml::to_value(serde_json::json!({
        "model_name": model_name,
        "litellm_params": litellm_params,
    }))
    .unwrap()
}

fn ollama_variant_model_names(model: &ModelConfig) -> Vec<String> {
    let Some(family) = ollama_family(&model.ollama_model) else {
        return vec![];
    };
    let mut tags = model.variant_tags.clone();
    if let Some(current_tag) = model.ollama_model.split_once(':').map(|(_, tag)| tag) {
        tags.push(current_tag.to_string());
    }

    let mut names = Vec::new();
    for tag in tags {
        let tag = tag.trim();
        if tag.is_empty() || tag == "latest" {
            continue;
        }
        let name = format!("{family}:{tag}");
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

fn ollama_family(ollama_model: &str) -> Option<&str> {
    let family = ollama_model
        .split_once(':')
        .map_or(ollama_model, |(family, _)| family);
    if family.is_empty() {
        None
    } else {
        Some(family)
    }
}

// ---------------------------------------------------------------------------
// Docker Compose export
// ---------------------------------------------------------------------------

/// Generate a `docker-compose.yml` string for the current configuration.
///
/// The compose stack includes:
/// - `ollama`: the Ollama model server (port 11434)
/// - `litellm`: LiteLLM proxy pre-configured with the current API key and
///   models, reading from `./litellm_config.yaml` mounted into the container
///
/// The caller is responsible for also writing the companion
/// `litellm_config.yaml` (use [`generate_litellm_yaml`]).
pub fn generate_docker_compose(cfg: &AppConfig) -> String {
    let port = cfg.server.port;
    let key = &cfg.server.api_key;
    format!(
        r#"version: '3.8'

services:
  ollama:
    image: ollama/ollama
    restart: unless-stopped
    ports:
      - "11434:11434"
    volumes:
      - ollama_data:/root/.ollama

  litellm:
    image: ghcr.io/berriai/litellm:main-latest
    restart: unless-stopped
    ports:
      - "{port}:{port}"
    environment:
      LITELLM_MASTER_KEY: "{key}"
    volumes:
      - ./litellm_config.yaml:/app/litellm_config.yaml
    command: ["--config", "/app/litellm_config.yaml", "--port", "{port}"]
    depends_on:
      - ollama

volumes:
  ollama_data:
"#
    )
}

// ---------------------------------------------------------------------------
// Directory helpers
// ---------------------------------------------------------------------------

pub fn data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("llm-manager")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.toml")
}

pub fn venv_dir() -> PathBuf {
    data_dir().join(".venv")
}

/// The `bin/` directory inside the venv (`Scripts/` on Windows).
pub fn venv_bin_dir() -> PathBuf {
    if cfg!(windows) {
        venv_dir().join("Scripts")
    } else {
        venv_dir().join("bin")
    }
}

/// Returns `name.exe` on Windows, `name` elsewhere.
pub fn exe(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

pub fn litellm_config_path() -> PathBuf {
    data_dir().join("litellm_config.yaml")
}

pub fn pid_file_path() -> PathBuf {
    data_dir().join("litellm.pid")
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn default_config_has_required_fields() {
        let cfg = AppConfig::default_with_models();
        assert!(!cfg.models.is_empty(), "default config must have models");
        for m in &cfg.models {
            assert!(!m.name.is_empty(), "model name must not be empty");
            assert!(!m.ollama_model.is_empty(), "ollama_model must not be empty");
            assert!(!m.ollama_base.is_empty(), "ollama_base must not be empty");
        }
    }

    #[test]
    fn server_defaults_are_correct() {
        let cfg = AppConfig::default_with_models();
        assert_eq!(cfg.server.host, "localhost");
        assert_eq!(cfg.server.port, 4000);
        assert!(cfg.server.database_url.is_none());
        assert!(
            !cfg.server.api_key.is_empty(),
            "default api_key must not be empty"
        );
    }

    #[test]
    fn allocate_ports_assigns_sequentially() {
        let mut cfg = AppConfig::default_with_models();
        cfg.models = vec![
            ModelConfig {
                name: "m1".into(),
                backend: BackendType::LlamaCpp,
                ..Default::default()
            },
            ModelConfig {
                name: "m2".into(),
                backend: BackendType::LlamaCpp,
                ..Default::default()
            },
        ];
        assert!(allocate_llama_ports(&mut cfg));
        assert_eq!(cfg.models[0].llama_server_port, Some(8080));
        assert_eq!(cfg.models[1].llama_server_port, Some(8081));
    }

    #[test]
    fn allocate_ports_skips_existing() {
        let mut cfg = AppConfig::default_with_models();
        cfg.models = vec![
            ModelConfig {
                name: "m1".into(),
                backend: BackendType::LlamaCpp,
                llama_server_port: Some(8080),
                ..Default::default()
            },
            ModelConfig {
                name: "m2".into(),
                backend: BackendType::LlamaCpp,
                ..Default::default()
            },
        ];
        assert!(allocate_llama_ports(&mut cfg));
        assert_eq!(cfg.models[0].llama_server_port, Some(8080));
        assert_eq!(cfg.models[1].llama_server_port, Some(8081));
    }

    #[test]
    fn allocate_ports_ollama_models_ignored() {
        let mut cfg = AppConfig::default_with_models();
        cfg.models = vec![ModelConfig {
            name: "m".into(),
            backend: BackendType::Ollama,
            ..Default::default()
        }];
        assert!(!allocate_llama_ports(&mut cfg));
        assert!(cfg.models[0].llama_server_port.is_none());
    }

    #[test]
    fn generate_api_key_is_nonempty_and_unique() {
        let a = generate_api_key();
        let b = generate_api_key();
        assert!(!a.is_empty());
        assert_ne!(a, b, "two generated keys must differ");
        assert_eq!(a.len(), 48, "key should be 48 hex chars (24 bytes)");
    }

    #[test]
    fn config_round_trips_through_toml() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.toml");

        let original = AppConfig::default_with_models();
        original.save(&path).unwrap();

        let loaded = AppConfig::load(&path).unwrap();
        assert_eq!(loaded.models.len(), original.models.len());
        assert_eq!(loaded.server.port, original.server.port);
        assert_eq!(
            loaded.server.api_key, original.server.api_key,
            "api_key must survive TOML round-trip"
        );
        assert_eq!(loaded.models[0].name, original.models[0].name);
        assert_eq!(
            loaded.models[0].ollama_model,
            original.models[0].ollama_model
        );
    }

    #[test]
    fn load_backfills_missing_api_key() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.toml");

        // Write a config with api_key explicitly empty
        let mut cfg = AppConfig::default_with_models();
        cfg.server.api_key = String::new();
        cfg.save(&path).unwrap();

        let loaded = AppConfig::load(&path).unwrap();
        assert!(
            !loaded.server.api_key.is_empty(),
            "load() must backfill an empty api_key"
        );
    }

    #[test]
    fn save_creates_parent_directories() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("nested").join("config.toml");

        let cfg = AppConfig::default_with_models();
        cfg.save(&path).unwrap();
        assert!(path.exists());
    }

    #[test]
    fn generate_yaml_contains_all_model_names() {
        let cfg = AppConfig::default_with_models();
        let yaml = generate_litellm_yaml(&cfg).unwrap();
        for m in &cfg.models {
            assert!(
                yaml.contains(&m.name),
                "YAML missing model name: {}",
                m.name
            );
            assert!(
                yaml.contains(&m.ollama_model),
                "YAML missing ollama_model: {}",
                m.ollama_model
            );
        }
    }

    #[test]
    fn generate_yaml_contains_master_key() {
        let cfg = AppConfig::default_with_models();
        let yaml = generate_litellm_yaml(&cfg).unwrap();
        assert!(yaml.contains("master_key"));
        assert!(
            yaml.contains(&cfg.server.api_key),
            "YAML must contain the configured api_key"
        );
        assert!(
            !yaml.contains("sk-local"),
            "YAML must not contain the hardcoded fallback key"
        );
    }

    #[test]
    fn generate_yaml_no_mcp_section_when_empty() {
        let cfg = AppConfig::default_with_models();
        let yaml = generate_litellm_yaml(&cfg).unwrap();
        assert!(!yaml.contains("mcp_servers"));
    }

    #[test]
    fn generate_yaml_includes_http_mcp_server() {
        let mut cfg = AppConfig::default_with_models();
        cfg.mcp_servers.push(McpServerConfig {
            name: "my-server".to_string(),
            url: Some("http://localhost:8080/mcp".to_string()),
            command: None,
            args: vec![],
            env: Default::default(),
        });

        let yaml = generate_litellm_yaml(&cfg).unwrap();
        assert!(yaml.contains("my-server"));
        assert!(yaml.contains("http://localhost:8080/mcp"));
        assert!(yaml.contains("mcp_servers"));
    }

    #[test]
    fn generate_yaml_includes_stdio_mcp_server() {
        let mut cfg = AppConfig::default_with_models();
        cfg.mcp_servers.push(McpServerConfig {
            name: "stdio-server".to_string(),
            url: None,
            command: Some("/usr/bin/mcp-tool".to_string()),
            args: vec!["--root".to_string(), "/tmp".to_string()],
            env: Default::default(),
        });

        let yaml = generate_litellm_yaml(&cfg).unwrap();
        assert!(yaml.contains("stdio-server"));
        assert!(yaml.contains("/usr/bin/mcp-tool"));
    }

    #[test]
    fn generate_yaml_includes_database_url_when_set() {
        let mut cfg = AppConfig::default_with_models();
        cfg.server.database_url = Some("postgresql://user:pass@localhost/litellm".to_string());

        let yaml = generate_litellm_yaml(&cfg).unwrap();
        assert!(yaml.contains("database_url"));
        assert!(yaml.contains("postgresql://"));
    }

    #[test]
    fn generate_yaml_llama_cpp_uses_openai_prefix() {
        let mut cfg = AppConfig::default_with_models();
        cfg.models.clear();
        cfg.models.push(ModelConfig {
            name: "my-llama".into(),
            ollama_model: "llama3-8b-instruct".into(),
            ollama_base: "http://localhost:8080".into(),
            description: String::new(),
            size_hint: String::new(),
            backend: BackendType::LlamaCpp,
            api_key: None,
            model_path: None,
            aliases: vec![],
            variant_tags: vec![],
            llama_server_port: None,
        });

        let yaml = generate_litellm_yaml(&cfg).unwrap();
        assert!(
            yaml.contains("openai/llama3-8b-instruct"),
            "llama.cpp must use openai/ prefix"
        );
        assert!(
            !yaml.contains("ollama/"),
            "llama.cpp must not use ollama/ prefix"
        );
        assert!(yaml.contains("http://localhost:8080"));
    }

    #[test]
    fn generate_yaml_openai_compat_uses_openai_prefix() {
        let mut cfg = AppConfig::default_with_models();
        cfg.models.clear();
        cfg.models.push(ModelConfig {
            name: "lmstudio-model".into(),
            ollama_model: "qwen2.5-coder-7b".into(),
            ollama_base: "http://localhost:1234/v1".into(),
            description: String::new(),
            size_hint: String::new(),
            backend: BackendType::OpenAiCompat,
            api_key: None,
            model_path: None,
            aliases: vec![],
            variant_tags: vec![],
            llama_server_port: None,
        });

        let yaml = generate_litellm_yaml(&cfg).unwrap();
        assert!(yaml.contains("openai/qwen2.5-coder-7b"));
        assert!(!yaml.contains("ollama/"));
        assert!(yaml.contains("http://localhost:1234/v1"));
    }

    #[test]
    fn generate_yaml_api_key_included_when_set() {
        let mut cfg = AppConfig::default_with_models();
        cfg.models.clear();
        cfg.models.push(ModelConfig {
            name: "vllm-model".into(),
            ollama_model: "mistral-7b".into(),
            ollama_base: "http://localhost:8000".into(),
            description: String::new(),
            size_hint: String::new(),
            backend: BackendType::VLlm,
            api_key: Some("sk-my-vllm-key".into()),
            model_path: None,
            aliases: vec![],
            variant_tags: vec![],
            llama_server_port: None,
        });

        let yaml = generate_litellm_yaml(&cfg).unwrap();
        assert!(
            yaml.contains("sk-my-vllm-key"),
            "per-model api_key must appear in YAML"
        );
    }

    #[test]
    fn generate_yaml_aliases_produce_extra_model_list_entries() {
        let mut cfg = AppConfig::default_with_models();
        cfg.models.clear();
        cfg.models.push(ModelConfig {
            name: "qwen3".into(),
            ollama_model: "qwen3:30b".into(),
            ollama_base: "http://localhost:11434".into(),
            aliases: vec!["gpt-4".into(), "claude-3".into()],
            ..Default::default()
        });

        let yaml = generate_litellm_yaml(&cfg).unwrap();
        assert!(yaml.contains("model_name: qwen3"), "primary entry missing");
        assert!(yaml.contains("model_name: gpt-4"), "alias gpt-4 missing");
        assert!(
            yaml.contains("model_name: claude-3"),
            "alias claude-3 missing"
        );
        // Primary + aliases point to the configured alias, and the current
        // concrete Ollama tag is also exposed as its own routable model.
        assert_eq!(yaml.matches("ollama/qwen3:30b").count(), 4);
    }

    #[test]
    fn generate_yaml_exposes_ollama_variant_tags() {
        let mut cfg = AppConfig::default_with_models();
        cfg.models.clear();
        cfg.models.push(ModelConfig {
            name: "qwen3".into(),
            ollama_model: "qwen3:30b".into(),
            ollama_base: "http://localhost:11434".into(),
            variant_tags: vec!["8b".into(), "30b".into()],
            ..Default::default()
        });

        let yaml = generate_litellm_yaml(&cfg).unwrap();
        assert!(yaml.contains("model_name: qwen3"));
        assert!(yaml.contains("model_name: qwen3:8b"));
        assert!(yaml.contains("model_name: qwen3:30b"));
        assert!(yaml.contains("ollama/qwen3:8b"));
        assert!(yaml.contains("ollama/qwen3:30b"));
    }

    #[test]
    fn backend_field_omitted_from_toml_for_ollama() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("config.toml");

        let cfg = AppConfig::default_with_models(); // all Ollama
        cfg.save(&path).unwrap();

        let toml_text = std::fs::read_to_string(&path).unwrap();
        // The `backend` key must NOT appear for default Ollama models.
        assert!(
            !toml_text.contains("backend"),
            "backend field must be omitted from TOML for Ollama models"
        );

        // Round-trip: loaded config must still behave as Ollama.
        let loaded = AppConfig::load(&path).unwrap();
        for m in &loaded.models {
            assert_eq!(m.backend, BackendType::Ollama);
        }
    }
}
