//! MCP server health checking and local auto-discovery.

use std::path::{Path, PathBuf};
use std::time::Duration;

// ---------------------------------------------------------------------------
// Health status
// ---------------------------------------------------------------------------

/// Observed health of one configured MCP server.
#[derive(Debug, Clone, PartialEq)]
pub enum McpHealthStatus {
    /// HTTP endpoint returned 2xx/3xx, or stdio binary was found in PATH.
    Healthy,
    /// HTTP request failed, timed out, or returned a non-success status.
    Unreachable(String),
    /// Stdio server command does not exist at the specified path or in PATH.
    MissingBinary,
    /// Not yet polled.
    Unknown,
}

/// Check the health of one MCP server configuration.
/// Exactly one of `url` or `command` should be `Some`.
pub fn check_mcp_health(url: Option<&str>, command: Option<&str>) -> McpHealthStatus {
    if let Some(url) = url {
        check_http_health(url)
    } else if let Some(cmd) = command {
        check_stdio_health(cmd)
    } else {
        McpHealthStatus::Unknown
    }
}

fn check_http_health(url: &str) -> McpHealthStatus {
    match reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(2))
        .redirect(reqwest::redirect::Policy::none())
        .build()
    {
        Err(e) => McpHealthStatus::Unreachable(e.to_string()),
        Ok(c) => match c.get(url).send() {
            Ok(r) if r.status().is_success() || r.status().is_redirection() => {
                McpHealthStatus::Healthy
            }
            Ok(r) => McpHealthStatus::Unreachable(format!("HTTP {}", r.status())),
            Err(e) => McpHealthStatus::Unreachable(e.to_string()),
        },
    }
}

fn check_stdio_health(cmd: &str) -> McpHealthStatus {
    if command_exists(cmd) {
        McpHealthStatus::Healthy
    } else {
        McpHealthStatus::MissingBinary
    }
}

fn command_exists(cmd: &str) -> bool {
    let path = Path::new(cmd);
    if path.is_absolute() {
        return path.exists();
    }
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| {
                dir.join(cmd).exists() || (cfg!(windows) && dir.join(format!("{cmd}.exe")).exists())
            })
        })
        .unwrap_or(false)
}

// ---------------------------------------------------------------------------
// Auto-discovery
// ---------------------------------------------------------------------------

/// An MCP server found on disk but not yet registered in the config.
#[derive(Debug, Clone)]
pub struct McpDiscovery {
    pub name: String,
    pub description: String,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub url: Option<String>,
}

/// Scan platform-standard directories for MCP manifest files and return
/// any servers not already registered.
pub fn discover_mcp_servers(already_configured: &[String]) -> Vec<McpDiscovery> {
    let mut result = Vec::new();
    for dir in search_dirs() {
        scan_dir(&dir, already_configured, &mut result);
    }
    result
}

fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    // Primary: per-user config dir (e.g. ~/.config/mcp on Linux)
    if let Some(d) = dirs::config_dir() {
        dirs.push(d.join("mcp").join("servers"));
        dirs.push(d.join("mcp"));
    }
    // Secondary: per-user data dir (e.g. ~/.local/share/mcp on Linux)
    if let Some(d) = dirs::data_local_dir() {
        dirs.push(d.join("mcp").join("servers"));
        dirs.push(d.join("mcp"));
    }
    dirs
}

fn scan_dir(dir: &Path, already_configured: &[String], out: &mut Vec<McpDiscovery>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let manifest = entry.path().join("manifest.json");
        if !manifest.exists() {
            continue;
        }
        if let Some(d) = parse_manifest(&manifest) {
            if !already_configured.contains(&d.name) {
                out.push(d);
            }
        }
    }
}

pub(crate) fn parse_manifest(path: &Path) -> Option<McpDiscovery> {
    let text = std::fs::read_to_string(path).ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;

    let name = v.get("name")?.as_str()?.to_string();
    let description = v
        .get("description")
        .and_then(|d| d.as_str())
        .unwrap_or("")
        .to_string();

    // Simple format: top-level "command" / "url" / "args"
    let mut command = v
        .get("command")
        .and_then(|c| c.as_str())
        .map(str::to_string);
    let mut args: Vec<String> = v
        .get("args")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let mut url = v.get("url").and_then(|u| u.as_str()).map(str::to_string);

    // Full format: {"commands": {"start": {"command": ..., "args": [...]}}}
    if command.is_none() && url.is_none() {
        if let Some(start) = v.get("commands").and_then(|c| c.get("start")) {
            command = start
                .get("command")
                .and_then(|c| c.as_str())
                .map(str::to_string);
            args = start
                .get("args")
                .and_then(|a| a.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            url = start
                .get("url")
                .and_then(|u| u.as_str())
                .map(str::to_string);
        }
    }

    if command.is_none() && url.is_none() {
        return None; // neither transport present — not a valid MCP manifest
    }

    Some(McpDiscovery {
        name,
        description,
        command,
        args,
        url,
    })
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn http_health_healthy_on_200() {
        let mut server = mockito::Server::new();
        let _m = server.mock("GET", "/").with_status(200).create();
        assert_eq!(check_http_health(&server.url()), McpHealthStatus::Healthy);
    }

    #[test]
    fn http_health_healthy_on_redirect() {
        let mut server = mockito::Server::new();
        let _m = server.mock("GET", "/").with_status(302).create();
        assert_eq!(check_http_health(&server.url()), McpHealthStatus::Healthy);
    }

    #[test]
    fn http_health_unreachable_on_500() {
        let mut server = mockito::Server::new();
        let _m = server.mock("GET", "/").with_status(500).create();
        assert!(matches!(
            check_http_health(&server.url()),
            McpHealthStatus::Unreachable(_)
        ));
    }

    #[test]
    fn stdio_health_missing_for_nonexistent_binary() {
        assert_eq!(
            check_stdio_health("this-binary-absolutely-does-not-exist-xyzzy-42"),
            McpHealthStatus::MissingBinary
        );
    }

    #[test]
    fn manifest_parses_simple_format() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("manifest.json");
        let mut f = std::fs::File::create(&path).unwrap();
        write!(
            f,
            r#"{{"name":"my-server","description":"A test MCP server","command":"mcp-my","args":["--root","/tmp"]}}"#
        )
        .unwrap();

        let d = parse_manifest(&path).unwrap();
        assert_eq!(d.name, "my-server");
        assert_eq!(d.description, "A test MCP server");
        assert_eq!(d.command.as_deref(), Some("mcp-my"));
        assert_eq!(d.args, vec!["--root", "/tmp"]);
        assert!(d.url.is_none());
    }

    #[test]
    fn manifest_parses_full_format() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("manifest.json");
        let mut f = std::fs::File::create(&path).unwrap();
        write!(
            f,
            r#"{{"name":"fs","commands":{{"start":{{"command":"mcp-server-filesystem","args":["/home/user"]}}}}}}"#
        )
        .unwrap();

        let d = parse_manifest(&path).unwrap();
        assert_eq!(d.name, "fs");
        assert_eq!(d.command.as_deref(), Some("mcp-server-filesystem"));
        assert_eq!(d.args, vec!["/home/user"]);
    }

    #[test]
    fn manifest_returns_none_without_transport() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("manifest.json");
        let mut f = std::fs::File::create(&path).unwrap();
        write!(f, r#"{{"name":"broken","description":"no transport"}}"#).unwrap();
        assert!(parse_manifest(&path).is_none());
    }

    #[test]
    fn discover_skips_already_configured() {
        let dir = tempfile::TempDir::new().unwrap();
        let server_dir = dir.path().join("my-server");
        std::fs::create_dir(&server_dir).unwrap();
        let mut f = std::fs::File::create(server_dir.join("manifest.json")).unwrap();
        write!(f, r#"{{"name":"my-server","command":"mcp-my","args":[]}}"#).unwrap();

        // When the name is already in the configured list it should be skipped.
        let mut result = Vec::new();
        scan_dir(dir.path(), &["my-server".to_string()], &mut result);
        assert!(result.is_empty());

        // When not configured it should appear.
        let mut result2 = Vec::new();
        scan_dir(dir.path(), &[], &mut result2);
        assert_eq!(result2.len(), 1);
        assert_eq!(result2[0].name, "my-server");
    }
}
