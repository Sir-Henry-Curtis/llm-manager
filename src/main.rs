// Suppress the Windows console host window when running in GUI mode.
// The app provides its own embedded console; no external terminal should open.
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod app_log;
mod autostart;
mod backends;
mod config;
mod console;
mod database;
mod gpu;
mod gui;
mod health;
mod mcp;
mod ollama;
mod process;
mod setup;
mod stats;
mod tray;
mod updater;

use anyhow::Result;
use clap::{Parser, Subcommand};
use colored::Colorize;

use config::{config_path, data_dir, AppConfig, McpServerConfig, ModelConfig};

// ---------------------------------------------------------------------------
// CLI definition
// ---------------------------------------------------------------------------

#[derive(Parser)]
#[command(
    name = "llm-manager",
    version,
    about = "Manages a local LiteLLM proxy with bundled Python environment.\nRun with no arguments to open the GUI.",
    long_about = None,
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Open the GUI (default when no subcommand is given)
    Gui,

    /// Download uv, create a Python venv, and install LiteLLM
    Setup {
        /// Force reinstallation even if already set up
        #[arg(long)]
        force: bool,
    },

    /// Start the LiteLLM proxy in the background
    Start {
        /// Stream logs to stdout instead of writing to the log file
        #[arg(long)]
        follow: bool,
    },

    /// Stop the running LiteLLM proxy
    Stop,

    /// Restart the LiteLLM proxy
    Restart,

    /// Show the current status of the LiteLLM proxy
    Status,

    /// Tail the LiteLLM log file
    Logs {
        /// Number of lines to show
        #[arg(short = 'n', long, default_value = "50")]
        lines: usize,
    },

    /// Manage model configuration
    #[command(subcommand)]
    Config(ConfigCommands),

    /// Export the current config as a Docker Compose stack
    ///
    /// Writes docker-compose.yml and litellm_config.yaml to the output
    /// directory (default: current working directory).  The compose stack
    /// includes Ollama and a LiteLLM container pre-configured with the
    /// current models and API key.
    ExportDockerCompose {
        /// Directory to write the output files into (default: current dir)
        #[arg(long, default_value = ".")]
        output_dir: std::path::PathBuf,
    },
}

#[derive(Subcommand)]
enum ConfigCommands {
    /// Show the current configuration
    Show {
        /// Print the full API key instead of redacting it
        #[arg(long)]
        reveal: bool,
    },

    /// Initialize default configuration (overwrites existing)
    Init,

    /// Add a model to the configuration
    AddModel {
        /// Model display name used in API calls
        #[arg(long)]
        name: String,
        /// Ollama model tag, e.g. "qwen3-coder:30b"
        #[arg(long)]
        model: String,
        /// Ollama API base URL
        #[arg(long, default_value = "http://localhost:11434")]
        ollama_base: String,
        /// Human-readable description
        #[arg(long, default_value = "")]
        description: String,
    },

    /// Remove a model from the configuration
    RemoveModel {
        /// Model name to remove
        name: String,
    },

    /// Show the generated litellm_config.yaml that will be written on start
    ShowLitellm,

    /// List configured MCP servers
    ListMcp,

    /// Add an MCP server (HTTP or stdio) to the configuration
    AddMcpServer {
        /// Unique name for this MCP server (used as the key in litellm_config.yaml)
        #[arg(long)]
        name: String,
        /// HTTP/SSE endpoint URL (e.g. http://localhost:8080/mcp). Mutually exclusive with --command.
        #[arg(long)]
        url: Option<String>,
        /// Executable path for stdio-based servers. Mutually exclusive with --url.
        #[arg(long)]
        command: Option<String>,
        /// Space-separated arguments for the stdio command (e.g. "--root /home/user")
        #[arg(long)]
        args: Option<String>,
    },

    /// Remove an MCP server from the configuration by name
    RemoveMcpServer {
        /// Name of the MCP server to remove
        name: String,
    },
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

fn main() -> Result<()> {
    let cli = Cli::parse();
    if !matches!(&cli.command, None | Some(Commands::Gui)) {
        app_log::init_cli();
    }
    match cli.command {
        None | Some(Commands::Gui) => cmd_gui(),
        Some(Commands::Setup { force }) => cmd_setup(force),
        Some(Commands::Start { follow }) => cmd_start(follow),
        Some(Commands::Stop) => cmd_stop(),
        Some(Commands::Restart) => cmd_restart(),
        Some(Commands::Status) => cmd_status(),
        Some(Commands::Logs { lines }) => cmd_logs(lines),
        Some(Commands::Config(sub)) => match sub {
            ConfigCommands::Show { reveal } => cmd_config_show(reveal),
            ConfigCommands::Init => cmd_config_init(),
            ConfigCommands::AddModel {
                name,
                model,
                ollama_base,
                description,
            } => cmd_config_add_model(name, model, ollama_base, description),
            ConfigCommands::RemoveModel { name } => cmd_config_remove_model(name),
            ConfigCommands::ShowLitellm => cmd_config_show_litellm(),
            ConfigCommands::ListMcp => cmd_config_list_mcp(),
            ConfigCommands::AddMcpServer {
                name,
                url,
                command,
                args,
            } => cmd_config_add_mcp_server(name, url, command, args),
            ConfigCommands::RemoveMcpServer { name } => cmd_config_remove_mcp_server(name),
        },
        Some(Commands::ExportDockerCompose { output_dir }) => {
            cmd_export_docker_compose(output_dir)
        }
    }
}

// ---------------------------------------------------------------------------
// Command implementations
// ---------------------------------------------------------------------------

fn init_file_logging() {
    use tracing_subscriber::EnvFilter;
    let data = config::data_dir();
    if std::fs::create_dir_all(&data).is_err() {
        return;
    }
    // Rolling daily log file: llm-manager.log (current day) + rotated on date change.
    let file_appender = tracing_appender::rolling::daily(&data, "llm-manager.log");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);
    // Leak the guard so the log writer lives for the duration of the process.
    std::mem::forget(guard);

    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("llm_manager=info,warn"));

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(non_blocking)
        .with_ansi(false)
        .init();
}

// Embed the application icon at compile time (Windows only).
// The ico file must be present in the project root; it is excluded from
// non-Windows builds via the cfg attribute so cross-compilation still works.
#[cfg(windows)]
const ICON_BYTES: &[u8] = include_bytes!("../artificial-intelligence.ico");

/// Load the embedded .ico and return egui IconData for the largest image in it.
fn load_icon() -> Option<egui::IconData> {
    #[cfg(windows)]
    {
        let dir = ico::IconDir::read(std::io::Cursor::new(ICON_BYTES)).ok()?;
        let entry = dir
            .entries()
            .iter()
            .max_by_key(|e| e.width() * e.height())?;
        let img = entry.decode().ok()?;
        return Some(egui::IconData {
            rgba: img.rgba_data().to_vec(),
            width: img.width(),
            height: img.height(),
        });
    }
    #[allow(unreachable_code)]
    None
}

fn cmd_gui() -> Result<()> {
    let log_rx = app_log::init_gui();
    init_file_logging();
    tracing::info!("llm-manager {} starting", env!("CARGO_PKG_VERSION"));

    let mut cfg = load_or_default()?;
    // One-time sync: reflect the actual OS autostart state so the Settings
    // checkbox is accurate even if the entry was set/cleared outside the app.
    cfg.launch_at_login = autostart::autostart_enabled();

    // Start hidden when start_minimized is set and the proxy is already running.
    let start_hidden = cfg.start_minimized && process::is_running();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("llm-manager")
        .with_inner_size([900.0, 650.0])
        .with_min_inner_size([600.0, 420.0]);
    if start_hidden {
        viewport = viewport.with_visible(false);
    }
    if let Some(icon) = load_icon() {
        viewport = viewport.with_icon(icon);
    }

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "llm-manager",
        options,
        Box::new(move |cc| Ok(Box::new(gui::LLMManagerApp::new(cc, cfg, log_rx)))),
    )
    .map_err(|e| anyhow::anyhow!("GUI error: {e}"))
}

fn cmd_setup(force: bool) -> Result<()> {
    setup::run_setup(force)
}

fn cmd_start(follow: bool) -> Result<()> {
    if !setup::is_ready() {
        app_log::push(format!(
            "{} LiteLLM environment not set up. Running setup first...",
            "!".yellow().bold()
        ));
        setup::run_setup(false)?;
        app_log::push("");
    }
    let cfg = load_or_default()?;
    process::start(&cfg, follow)
}

fn cmd_stop() -> Result<()> {
    process::stop()
}

fn cmd_restart() -> Result<()> {
    if !setup::is_ready() {
        anyhow::bail!("LiteLLM is not set up. Run `llm-manager setup` first.");
    }
    let cfg = load_or_default()?;
    process::restart(&cfg)
}

fn cmd_status() -> Result<()> {
    let cfg = load_or_default()?;
    process::status(&cfg)
}

fn cmd_logs(lines: usize) -> Result<()> {
    let log = data_dir().join("litellm.log");
    if !log.exists() {
        app_log::push(format!(
            "{} No log file found at {}.",
            "!".yellow(),
            log.display()
        ));
        return Ok(());
    }

    let mut cmd = std::process::Command::new("tail");
    cmd.args(["-n", &lines.to_string(), log.to_str().unwrap()]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let status = cmd.status()?;

    if !status.success() {
        anyhow::bail!("tail exited with {:?}", status.code());
    }
    Ok(())
}

fn cmd_config_show(reveal: bool) -> Result<()> {
    let cfg = load_or_default()?;
    let key_display = if reveal {
        cfg.server.api_key.clone()
    } else {
        format!(
            "{}…  (use --reveal to show full key)",
            &cfg.server.api_key[..8.min(cfg.server.api_key.len())]
        )
    };
    app_log::push(format!("{}", "=== llm-manager configuration ===".bold()));
    app_log::push(format!("Config file : {}", config_path().display()));
    app_log::push(format!(
        "Proxy       : http://{}:{}/v1",
        cfg.server.host, cfg.server.port
    ));
    app_log::push(format!("API key     : {}", key_display.yellow()));
    app_log::push(format!("{}", "Models:".bold()));
    for m in &cfg.models {
        app_log::push(format!(
            "  {:20}  ollama/{}  ({})",
            m.name.cyan(),
            m.ollama_model,
            if m.description.is_empty() {
                "-".to_string()
            } else {
                m.description.clone()
            }
        ));
    }
    Ok(())
}

fn cmd_config_init() -> Result<()> {
    let cfg = AppConfig::default_with_models();
    cfg.save(&config_path())?;
    app_log::push(format!(
        "{} Default config written to {}",
        "✓".green().bold(),
        config_path().display()
    ));
    Ok(())
}

fn cmd_config_add_model(
    name: String,
    ollama_model: String,
    ollama_base: String,
    description: String,
) -> Result<()> {
    let mut cfg = load_or_default()?;
    if cfg.models.iter().any(|m| m.name == name) {
        anyhow::bail!("Model '{}' already exists. Remove it first.", name);
    }
    cfg.models.push(ModelConfig {
        name: name.clone(),
        ollama_model,
        ollama_base,
        description,
        size_hint: String::new(),
        ..Default::default()
    });
    cfg.save(&config_path())?;
    app_log::push(format!(
        "{} Added model '{}'.",
        "✓".green().bold(),
        name.cyan()
    ));
    Ok(())
}

fn cmd_config_remove_model(name: String) -> Result<()> {
    let mut cfg = load_or_default()?;
    let before = cfg.models.len();
    cfg.models.retain(|m| m.name != name);
    if cfg.models.len() == before {
        anyhow::bail!("Model '{}' not found in config.", name);
    }
    cfg.save(&config_path())?;
    app_log::push(format!(
        "{} Removed model '{}'.",
        "✓".green().bold(),
        name.cyan()
    ));
    Ok(())
}

fn cmd_config_show_litellm() -> Result<()> {
    let cfg = load_or_default()?;
    let yaml = config::generate_litellm_yaml(&cfg)?;
    app_log::push(yaml);
    Ok(())
}

fn cmd_config_list_mcp() -> Result<()> {
    let cfg = load_or_default()?;
    if cfg.mcp_servers.is_empty() {
        app_log::push("No MCP servers configured.");
        return Ok(());
    }
    app_log::push(format!("{}", "MCP servers:".bold()));
    for s in &cfg.mcp_servers {
        if let Some(url) = &s.url {
            app_log::push(format!("  {:20}  http  {}", s.name.cyan(), url));
        } else if let Some(cmd) = &s.command {
            let args = s.args.join(" ");
            app_log::push(format!("  {:20}  stdio  {} {}", s.name.cyan(), cmd, args));
        }
    }
    Ok(())
}

fn cmd_config_add_mcp_server(
    name: String,
    url: Option<String>,
    command: Option<String>,
    args: Option<String>,
) -> Result<()> {
    if url.is_none() && command.is_none() {
        anyhow::bail!("Either --url or --command is required.");
    }
    if url.is_some() && command.is_some() {
        anyhow::bail!("--url and --command are mutually exclusive.");
    }
    let mut cfg = load_or_default()?;
    if cfg.mcp_servers.iter().any(|s| s.name == name) {
        anyhow::bail!("MCP server '{}' already exists. Remove it first.", name);
    }
    let args_vec = args
        .as_deref()
        .unwrap_or("")
        .split_whitespace()
        .map(str::to_string)
        .collect();
    cfg.mcp_servers.push(McpServerConfig {
        name: name.clone(),
        url,
        command,
        args: args_vec,
        env: Default::default(),
    });
    cfg.save(&config_path())?;
    app_log::push(format!(
        "{} Added MCP server '{}'.",
        "✓".green().bold(),
        name.cyan()
    ));
    Ok(())
}

fn cmd_config_remove_mcp_server(name: String) -> Result<()> {
    let mut cfg = load_or_default()?;
    let before = cfg.mcp_servers.len();
    cfg.mcp_servers.retain(|s| s.name != name);
    if cfg.mcp_servers.len() == before {
        anyhow::bail!("MCP server '{}' not found in config.", name);
    }
    cfg.save(&config_path())?;
    app_log::push(format!(
        "{} Removed MCP server '{}'.",
        "✓".green().bold(),
        name.cyan()
    ));
    Ok(())
}

fn cmd_export_docker_compose(output_dir: std::path::PathBuf) -> Result<()> {
    let cfg = load_or_default()?;
    std::fs::create_dir_all(&output_dir)?;

    let compose = config::generate_docker_compose(&cfg);
    let compose_path = output_dir.join("docker-compose.yml");
    std::fs::write(&compose_path, &compose)?;
    app_log::push(format!(
        "{} Wrote {}",
        "✓".green().bold(),
        compose_path.display()
    ));

    let litellm_yaml = config::generate_litellm_yaml(&cfg)?;
    let yaml_path = output_dir.join("litellm_config.yaml");
    std::fs::write(&yaml_path, &litellm_yaml)?;
    app_log::push(format!(
        "{} Wrote {}",
        "✓".green().bold(),
        yaml_path.display()
    ));

    app_log::push(format!(
        "\nRun with: {}",
        "docker compose up -d".cyan()
    ));
    Ok(())
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn load_or_default() -> Result<AppConfig> {
    let path = config_path();
    if path.exists() {
        AppConfig::load(&path)
    } else {
        Ok(AppConfig::default_with_models())
    }
}
