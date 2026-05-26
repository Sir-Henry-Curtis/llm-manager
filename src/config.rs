use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

// ---------------------------------------------------------------------------
// App config (stored as TOML in the data directory)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub server: ServerConfig,
    #[serde(default)]
    pub models: Vec<ModelConfig>,
    #[serde(default)]
    pub mcp_servers: Vec<McpServerConfig>,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    /// Database URL for LiteLLM's admin UI. Defaults to a local SQLite file.
    /// Override with a PostgreSQL URL if SQLite is insufficient:
    ///   database_url = "postgresql://user:pass@localhost/litellm"
    #[serde(default)]
    pub database_url: Option<String>,
}

fn default_host() -> String {
    "localhost".into()
}
fn default_port() -> u16 {
    4000
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: default_host(),
            port: default_port(),
            database_url: None,
        }
    }
}

/// Returns the configured database URL, if any.
/// When None, LiteLLM runs without a database — the API works but the admin UI is disabled.
/// Set `database_url = "postgresql://user:pass@localhost/litellm"` in [server] to enable the UI.
pub fn effective_db_url(cfg: &ServerConfig) -> Option<String> {
    cfg.database_url.clone()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelConfig {
    /// Display name used as the model identifier in API calls
    pub name: String,
    /// Ollama model tag, e.g. "qwen3-coder:30b"
    pub ollama_model: String,
    /// Ollama API base, defaults to http://localhost:11434
    #[serde(default = "default_ollama_base")]
    pub ollama_base: String,
    /// Optional human-readable description
    #[serde(default)]
    pub description: String,
    /// Approximate download size shown next to the Download button, e.g. "19 GB"
    #[serde(default)]
    pub size_hint: String,
}

fn default_ollama_base() -> String {
    "http://localhost:11434".into()
}

impl AppConfig {
    pub fn default_with_models() -> Self {
        Self {
            server: ServerConfig::default(),
            mcp_servers: vec![],
            models: vec![
                ModelConfig {
                    name: "qwen3-coder".into(),
                    ollama_model: "qwen3-coder:30b".into(),
                    ollama_base: default_ollama_base(),
                    description: "Primary Rust coding assistant".into(),
                    size_hint: "19 GB".into(),
                },
                ModelConfig {
                    name: "devstral".into(),
                    ollama_model: "devstral:24b".into(),
                    ollama_base: default_ollama_base(),
                    description: "Autonomous repo engineering agent".into(),
                    size_hint: "14 GB".into(),
                },
                ModelConfig {
                    name: "deepseek-r1".into(),
                    ollama_model: "deepseek-r1:32b".into(),
                    ollama_base: default_ollama_base(),
                    description: "Heavy debugging and reasoning specialist".into(),
                    size_hint: "20 GB".into(),
                },
                ModelConfig {
                    name: "phi4-mini".into(),
                    ollama_model: "phi4-mini".into(),
                    ollama_base: default_ollama_base(),
                    description: "Lightweight fallback for low-resource tasks".into(),
                    size_hint: "2.5 GB".into(),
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
        Ok(cfg)
    }

    /// Fill in `size_hint` from built-in defaults for any model that has none.
    fn backfill_size_hints(&mut self) {
        let defaults = Self::default_with_models();
        for model in &mut self.models {
            if model.size_hint.is_empty() {
                if let Some(def) = defaults.models.iter().find(|d| d.ollama_model == model.ollama_model) {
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
        .map(|m| {
            serde_yaml::to_value(serde_json::json!({
                "model_name": m.name,
                "litellm_params": {
                    "model": format!("ollama/{}", m.ollama_model),
                    "api_base": m.ollama_base,
                }
            }))
            .unwrap()
        })
        .collect();

    let mut general_settings = serde_json::json!({
        "master_key": "sk-local",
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
                entry.insert("command".to_string(), serde_json::Value::String(cmd.clone()));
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
        assert_eq!(loaded.models[0].name, original.models[0].name);
        assert_eq!(loaded.models[0].ollama_model, original.models[0].ollama_model);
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
            assert!(yaml.contains(&m.name), "YAML missing model name: {}", m.name);
            assert!(yaml.contains(&m.ollama_model), "YAML missing ollama_model: {}", m.ollama_model);
        }
    }

    #[test]
    fn generate_yaml_contains_master_key() {
        let cfg = AppConfig::default_with_models();
        let yaml = generate_litellm_yaml(&cfg).unwrap();
        assert!(yaml.contains("master_key"));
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
}
