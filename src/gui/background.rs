//! Background thread launchers — status polling, log tail, pull queue, and
//! component health checks.  All functions in this file run on dedicated
//! threads and communicate with the GUI via `Arc<Mutex<GuiState>>`.

use crate::config::{config_path, data_dir, AppConfig};
use crate::{backends, gpu, health, ollama, process, setup, stats};
use process::process_alive;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use super::{
    BackendHealth, GuiState, HfResultEntry, ModelStatus, PgSetupState, PullRequest,
    SearchResultEntry, SplitPullRequest, OLLAMA_DEFAULT_BASE,
};

// ---------------------------------------------------------------------------
// Ollama registry tag fetch helpers
// ---------------------------------------------------------------------------

pub(crate) enum FetchTarget {
    Search,
    Popular,
}

pub(crate) fn fetch_tags_parallel(
    state: &Arc<Mutex<GuiState>>,
    ctx: &egui::Context,
    count: usize,
    target: FetchTarget,
) {
    let popular = matches!(target, FetchTarget::Popular);
    for idx in 0..count {
        let state2 = Arc::clone(state);
        let ctx2 = ctx.clone();
        let model_name = {
            let s = state.lock().unwrap();
            let list = if popular {
                &s.popular_results
            } else {
                &s.search_results
            };
            list.get(idx)
                .map(|e| e.model.name.clone())
                .unwrap_or_default()
        };
        thread::spawn(move || {
            let tags = ollama::list_registry_tags(&model_name).unwrap_or_default();
            let description = ollama::fetch_model_description(&model_name).unwrap_or_default();
            // If tags page returned nothing, verify the manifest exists in the registry.
            // Tags-page scraping fails for JS-rendered pages; the manifest check is authoritative.
            let available = if tags.is_empty() {
                ollama::check_registry_available(&model_name)
            } else {
                Some(true)
            };
            let mut s = state2.lock().unwrap();
            let list = if popular {
                &mut s.popular_results
            } else {
                &mut s.search_results
            };
            if let Some(entry) = list.get_mut(idx) {
                if entry.model.name == model_name {
                    entry.tags = Some(tags);
                    entry.tags_loading = false;
                    entry.registry_available = available;
                    if !description.is_empty() {
                        entry.model.description = description;
                    }
                }
            }
            drop(s);
            ctx2.request_repaint();
        });
    }
}

pub(super) fn start_popular_fetch(state: Arc<Mutex<GuiState>>, ctx: egui::Context) {
    let gpu_total_mb = state
        .lock()
        .unwrap()
        .gpu_info
        .as_ref()
        .map(|g| g.total_mb)
        .unwrap_or(0);
    thread::spawn(move || {
        let models = ollama::list_popular_families(gpu_total_mb).unwrap_or_default();
        let entries: Vec<SearchResultEntry> = models
            .into_iter()
            .map(|m| SearchResultEntry {
                model: m,
                tags: None,
                tags_loading: true,
                registry_available: None,
            })
            .collect();
        let count = entries.len();
        {
            let mut s = state.lock().unwrap();
            s.popular_results = entries;
            // Mark loaded immediately so cards render (with tag-spinners) right away
            s.popular_loaded = true;
        }
        ctx.request_repaint();
        // Fetch tags in parallel fire-and-forget threads; each repaints when done
        fetch_tags_parallel(&state, &ctx, count, FetchTarget::Popular);
    });
}

/// Fetch available registry tags for each configured model in the background.
pub(super) fn start_model_tags_fetch(state: Arc<Mutex<GuiState>>, ctx: egui::Context) {
    let model_info: Vec<(usize, String)> = {
        let s = state.lock().unwrap();
        s.models
            .iter()
            .enumerate()
            .map(|(i, m)| {
                let family = m
                    .ollama_model
                    .split(':')
                    .next()
                    .unwrap_or(&m.name)
                    .to_string();
                (i, family)
            })
            .collect()
    };

    for (idx, family) in model_info {
        let state2 = Arc::clone(&state);
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let tags = ollama::list_registry_tags(&family).unwrap_or_default();
            let description = ollama::fetch_model_description(&family).unwrap_or_default();
            persist_variant_tags(&family, &tags);
            let mut s = state2.lock().unwrap();
            if let Some(m) = s.models.get_mut(idx) {
                m.available_tags = Some(tags);
                m.tags_loading = false;
                if m.description.is_empty() && !description.is_empty() {
                    m.description = description;
                }
            }
            drop(s);
            ctx2.request_repaint();
        });
    }
}

fn persist_variant_tags(model_name: &str, tags: &[String]) {
    if tags.is_empty() {
        return;
    }

    let path = config_path();
    let Ok(mut cfg) = AppConfig::load(&path) else {
        return;
    };

    let mut changed = false;
    for model in cfg.models.iter_mut().filter(|model| {
        model.name == model_name || model.ollama_model.split(':').next() == Some(model_name)
    }) {
        for tag in tags {
            if tag != "latest" && !model.variant_tags.iter().any(|known| known == tag) {
                model.variant_tags.push(tag.clone());
                changed = true;
            }
        }
    }

    if changed {
        let _ = cfg.save(&path);
    }
}

// ---------------------------------------------------------------------------
// HuggingFace file parallel fetch
// ---------------------------------------------------------------------------

pub(crate) enum HfFetchTarget {
    Search,
    Popular,
}

pub(crate) fn fetch_hf_files_parallel(
    state: &Arc<Mutex<GuiState>>,
    ctx: &egui::Context,
    count: usize,
    target: HfFetchTarget,
) {
    let popular = matches!(target, HfFetchTarget::Popular);
    for idx in 0..count {
        let state2 = Arc::clone(state);
        let ctx2 = ctx.clone();
        let model_id = {
            let s = state.lock().unwrap();
            let list = if popular {
                &s.hf_popular
            } else {
                &s.hf_search_results
            };
            list.get(idx)
                .map(|e| e.model.model_id.clone())
                .unwrap_or_default()
        };
        thread::spawn(move || {
            let info = ollama::list_hf_repo_files(&model_id).unwrap_or_default();
            let mut s = state2.lock().unwrap();
            let list = if popular {
                &mut s.hf_popular
            } else {
                &mut s.hf_search_results
            };
            if let Some(entry) = list.get_mut(idx) {
                if entry.model.model_id == model_id {
                    entry.files = Some(info.files);
                    entry.split_groups = Some(info.split_groups);
                    entry.files_loading = false;
                    if entry.model.description.is_none() {
                        entry.model.description = info.description;
                    }
                }
            }
            drop(s);
            ctx2.request_repaint();
        });
    }
}

pub(super) fn start_hf_popular_fetch(state: Arc<Mutex<GuiState>>, ctx: egui::Context) {
    thread::spawn(move || {
        let models = ollama::list_hf_popular_gguf().unwrap_or_default();
        let entries: Vec<HfResultEntry> = models
            .into_iter()
            .map(|m| HfResultEntry {
                model: m,
                files: None,
                split_groups: None,
                files_loading: true,
            })
            .collect();
        let count = entries.len();
        {
            let mut s = state.lock().unwrap();
            s.hf_popular = entries;
            s.hf_popular_loaded = true;
        }
        ctx.request_repaint();
        fetch_hf_files_parallel(&state, &ctx, count, HfFetchTarget::Popular);
    });
}

// ---------------------------------------------------------------------------
// Download queue
// ---------------------------------------------------------------------------

/// Start a pull thread for `req`.  When it finishes, automatically dequeues
/// and starts the next `PullRequest` in `GuiState::pull_queue`, if any.
pub(crate) fn start_pull_thread(state: Arc<Mutex<GuiState>>, ctx: egui::Context, req: PullRequest) {
    let cancel = Arc::new(AtomicBool::new(false));

    {
        let mut s = state.lock().unwrap();
        s.active_pull_name = Some(req.model_name.clone());
        s.active_cancel = Some(Arc::clone(&cancel));
        if let Some(m) = s.models.iter_mut().find(|m| m.name == req.model_name) {
            m.status = ModelStatus::Pulling {
                fraction: 0.0,
                text: "Preparing…".to_string(),
            };
        }
    }
    ctx.request_repaint();

    let cancel_thread = Arc::clone(&cancel);
    thread::spawn(move || {
        // ── VRAM eviction ────────────────────────────────────────────────────
        // If the model we are about to pull won't fit alongside what is
        // already loaded, send keep_alive=0 to the LRU loaded model so
        // Ollama unloads it before we start downloading.
        {
            let (gpu_info, loaded) = {
                let s = state.lock().unwrap();
                (s.gpu_info.clone(), s.ollama_loaded.clone())
            };
            if let (Some(gpu), Some(required_gb)) = (
                &gpu_info,
                ollama::estimate_vram_gb(req.ollama_tag.split(':').nth(1).unwrap_or("latest")),
            ) {
                let required_mb = (required_gb * 1024.0) as u64;
                if required_mb > gpu.free_mb && !loaded.is_empty() {
                    // Evict the smallest loaded model to free the most proportional VRAM.
                    if let Some(lru) = loaded.iter().min_by_key(|m| m.size_vram_mb) {
                        let _ = ollama::unload_model(&req.ollama_base, &lru.name);
                    }
                }
            }
        }

        let name_cb = req.model_name.clone();
        let state_cb = Arc::clone(&state);
        let ctx_cb = ctx.clone();
        let cancel_progress = Arc::clone(&cancel_thread);

        let result = ollama::pull_model(
            &req.ollama_base,
            &req.ollama_tag,
            &cancel_thread,
            move |frac, text| {
                let mut s = state_cb.lock().unwrap();
                if let Some(m) = s.models.iter_mut().find(|m| m.name == name_cb) {
                    m.status = ModelStatus::Pulling {
                        fraction: frac,
                        text: text.to_string(),
                    };
                }
                drop(s);
                ctx_cb.request_repaint();
            },
        );

        let cancelled = cancel_progress.load(Ordering::Relaxed);
        let new_status = match result {
            Ok(()) => ModelStatus::Available,
            Err(_) if cancelled => ModelStatus::NotFound,
            Err(ref e) => ModelStatus::PullError(e.to_string()),
        };
        let error_msg = if let ModelStatus::PullError(ref msg) = new_status {
            Some(format!("ERROR pulling '{}': {}", req.model_name, msg))
        } else {
            None
        };
        let mut s = state.lock().unwrap();
        s.active_pull_name = None;
        s.active_cancel = None;
        if let Some(m) = s.models.iter_mut().find(|m| m.name == req.model_name) {
            m.status = new_status;
        }
        if let Some(msg) = error_msg {
            s.console.push_line(msg);
        }
        let next = s.pull_queue.pop_front();
        drop(s);

        if let Some(next_req) = next {
            start_pull_thread(state, ctx, next_req);
        } else {
            ctx.request_repaint();
        }
    });
}

// ---------------------------------------------------------------------------
// Split GGUF download thread
// ---------------------------------------------------------------------------

/// Download all shards of a split GGUF in order, updating the model card's
/// Pulling state after each chunk, writing a manifest for resume support, and
/// setting the model Available (with size_bytes populated) on completion.
pub(crate) fn start_split_pull_thread(
    state: Arc<Mutex<GuiState>>,
    ctx: egui::Context,
    model_name: String,
    req: SplitPullRequest,
    target_dir: PathBuf,
) {
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut s = state.lock().unwrap();
        s.active_pull_name = Some(model_name.clone());
        s.active_cancel = Some(Arc::clone(&cancel));
        if let Some(m) = s.models.iter_mut().find(|m| m.name == model_name) {
            m.status = ModelStatus::Pulling {
                fraction: 0.0,
                text: format!("Preparing shard 1/{}", req.group.shard_count),
            };
        }
    }
    ctx.request_repaint();

    let cancel_thread = Arc::clone(&cancel);
    thread::spawn(move || {
        let manifest_path = target_dir.join(".manifest.json");
        let total_bytes = req.group.total_bytes;

        // Load existing manifest for resume, or build a fresh one.
        let mut manifest = std::fs::read_to_string(&manifest_path)
            .ok()
            .and_then(|s| serde_json::from_str::<ollama::SplitManifest>(&s).ok())
            .unwrap_or_else(|| ollama::SplitManifest {
                model_id: req.model_id.clone(),
                quant: req.group.quant.clone(),
                total_bytes,
                parts: req
                    .group
                    .parts
                    .iter()
                    .map(|f| ollama::ManifestPart {
                        rfilename: f.rfilename.clone(),
                        size_bytes: f.size_bytes,
                        done: false,
                    })
                    .collect(),
            });

        let mut base_received: u64 = manifest
            .parts
            .iter()
            .filter(|p| p.done)
            .map(|p| p.size_bytes)
            .sum();

        let result: Result<(), anyhow::Error> = (|| {
            for i in 0..manifest.parts.len() {
                if manifest.parts[i].done {
                    continue;
                }
                let shard_path = target_dir.join(&manifest.parts[i].rfilename);
                let shard_num = i + 1;
                let shard_count = req.group.shard_count as usize;
                let part_size = manifest.parts[i].size_bytes;
                let base = base_received;

                let state2 = Arc::clone(&state);
                let ctx2 = ctx.clone();
                let name2 = model_name.clone();
                let model_id = req.model_id.clone();
                let rfilename = manifest.parts[i].rfilename.clone();

                ollama::download_hf_shard(
                    &model_id,
                    &rfilename,
                    &shard_path,
                    &cancel_thread,
                    move |bytes| {
                        let frac = (base + bytes) as f32 / total_bytes as f32;
                        let mut s = state2.lock().unwrap();
                        if let Some(m) = s.models.iter_mut().find(|m| m.name == name2) {
                            m.status = ModelStatus::Pulling {
                                fraction: frac.min(1.0),
                                text: format!("Shard {}/{}", shard_num, shard_count),
                            };
                        }
                        drop(s);
                        ctx2.request_repaint();
                    },
                )?;

                base_received += part_size;
                manifest.parts[i].done = true;
                if let Ok(json) = serde_json::to_string_pretty(&manifest) {
                    let _ = std::fs::write(&manifest_path, json);
                }
            }
            Ok(())
        })();

        let cancelled = cancel_thread.load(Ordering::Relaxed);
        let new_status = match result {
            Ok(()) => ModelStatus::Available,
            Err(_) if cancelled => ModelStatus::NotFound,
            Err(ref e) => ModelStatus::PullError(e.to_string()),
        };
        let error_msg = if let ModelStatus::PullError(ref msg) = new_status {
            Some(format!("ERROR downloading '{}': {}", model_name, msg))
        } else {
            None
        };

        let mut s = state.lock().unwrap();
        s.active_pull_name = None;
        s.active_cancel = None;
        if let Some(m) = s.models.iter_mut().find(|m| m.name == model_name) {
            if matches!(new_status, ModelStatus::Available) {
                m.size_bytes = total_bytes;
            }
            m.status = new_status;
        }
        if let Some(msg) = error_msg {
            s.console.push_line(msg);
        }
        drop(s);
        ctx.request_repaint();
    });
}

// ---------------------------------------------------------------------------
// Background component health check
// ---------------------------------------------------------------------------

pub(crate) fn start_component_check(state: Arc<Mutex<GuiState>>, ctx: egui::Context) {
    thread::spawn(move || {
        {
            let mut s = state.lock().unwrap();
            s.console.push_line("── Checking components ──".to_string());
            s.install_health = None; // clear while re-checking
        }
        ctx.request_repaint();

        let health = setup::component_status();

        let mut s = state.lock().unwrap();
        let rows: &[(&str, &setup::ComponentInfo)] = &[
            ("uv", &health.uv),
            ("Python venv", &health.venv_python),
            ("LiteLLM", &health.litellm),
            ("Ollama", &health.ollama),
            ("llama-server", &health.llama_server),
        ];
        for (name, info) in rows {
            let mark = if info.is_ok { "✓" } else { "✗" };
            let ver = if info.version.is_empty() {
                "not found".to_string()
            } else {
                info.version.clone()
            };
            s.console.push_line(format!("  {mark} {name}: {ver}"));
        }
        s.install_health = Some(health);
        drop(s);
        ctx.request_repaint();
    });
}

/// Run component check then database auto-setup sequentially.
/// Called once at startup; for the Settings "Check All" button use
/// `start_component_check` instead.
pub(crate) fn start_startup_checks(
    state: Arc<Mutex<GuiState>>,
    ctx: egui::Context,
    cfg: AppConfig,
) {
    thread::spawn(move || {
        // ── Phase 1: component check ─────────────────────────────────────────
        {
            let mut s = state.lock().unwrap();
            s.console.push_line("── Checking components ──".to_string());
            s.install_health = None;
        }
        ctx.request_repaint();

        let health = setup::component_status();

        let litellm_ok = health.litellm.is_ok;
        {
            let mut s = state.lock().unwrap();
            let rows: &[(&str, &setup::ComponentInfo)] = &[
                ("uv", &health.uv),
                ("Python venv", &health.venv_python),
                ("LiteLLM", &health.litellm),
                ("Ollama", &health.ollama),
                ("llama-server", &health.llama_server),
            ];
            for (name, info) in rows {
                let mark = if info.is_ok { "✓" } else { "✗" };
                let ver = if info.version.is_empty() {
                    "not found".to_string()
                } else {
                    info.version.clone()
                };
                s.console.push_line(format!("  {mark} {name}: {ver}"));
            }
            s.install_health = Some(health);
        }
        ctx.request_repaint();

        // ── Phase 2: database auto-setup ─────────────────────────────────────
        if !litellm_ok {
            // Prisma lives inside the LiteLLM install; skip DB setup until
            // the user runs Repair.
            state.lock().unwrap().console.push_line(
                "  ! Skipping database setup — install LiteLLM first (use Repair).".to_string(),
            );
            ctx.request_repaint();
            return;
        }

        {
            let mut s = state.lock().unwrap();
            s.console
                .push_line("── Setting up PostgreSQL ──".to_string());
            s.pg_setup = PgSetupState::Working("Checking PostgreSQL…".into());
        }
        ctx.request_repaint();

        let mut cfg = cfg;
        match process::ensure_database_ready(&mut cfg) {
            Ok(_) => {
                let mut s = state.lock().unwrap();
                // ensure_database_ready doesn't update pg_setup itself, so set it here.
                s.pg_setup = PgSetupState::Ready("PostgreSQL is ready.".into());
            }
            Err(e) => {
                state.lock().unwrap().pg_setup = PgSetupState::Failed(e.to_string());
            }
        }
        ctx.request_repaint();

        // ── Phase 3: resume interrupted split downloads ───────────────────────
        resume_incomplete_split_downloads(Arc::clone(&state), ctx.clone(), &cfg);
    });
}

// ---------------------------------------------------------------------------
// Split GGUF resume on startup
// ---------------------------------------------------------------------------

/// Scan {data_dir}/models/ for incomplete manifests and restart the download
/// thread for any that have a matching ModelConfig entry.
fn resume_incomplete_split_downloads(
    state: Arc<Mutex<GuiState>>,
    ctx: egui::Context,
    cfg: &AppConfig,
) {
    let models_root = crate::config::data_dir().join("models");
    let Ok(outer) = std::fs::read_dir(&models_root) else {
        return;
    };
    for entry in outer.flatten() {
        let Ok(inner) = std::fs::read_dir(entry.path()) else {
            continue;
        };
        for quant_entry in inner.flatten() {
            let manifest_path = quant_entry.path().join(".manifest.json");
            if !manifest_path.exists() {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&manifest_path) else {
                continue;
            };
            let Ok(manifest) = serde_json::from_str::<ollama::SplitManifest>(&text) else {
                continue;
            };
            // Skip if all shards are already done.
            if manifest.parts.iter().all(|p| p.done) {
                continue;
            }
            // Find the matching config entry (LlamaCpp backend with model_path
            // inside this quant directory).
            let target_dir = quant_entry.path();
            let model_name = {
                let s = state.lock().unwrap();
                s.models
                    .iter()
                    .find(|m| {
                        m.backend == crate::config::BackendType::LlamaCpp
                            && cfg.models.iter().any(|c| {
                                c.name == m.name
                                    && c.model_path
                                        .as_ref()
                                        .map(|p| {
                                            p.parent().map(|pp| pp == target_dir).unwrap_or(false)
                                        })
                                        .unwrap_or(false)
                            })
                    })
                    .map(|m| m.name.clone())
            };
            let Some(model_name) = model_name else {
                continue;
            };
            // Reconstruct the pull request from the manifest.
            let group = ollama::HfFileSplit {
                quant: manifest.quant.clone(),
                parts: manifest
                    .parts
                    .iter()
                    .map(|p| ollama::HfFile {
                        rfilename: p.rfilename.clone(),
                        size_bytes: p.size_bytes,
                    })
                    .collect(),
                total_bytes: manifest.total_bytes,
                shard_count: manifest.parts.len() as u32,
            };
            let req = SplitPullRequest {
                model_id: manifest.model_id.clone(),
                group,
            };
            state.lock().unwrap().console.push_line(format!(
                "  ↻ Resuming split download: {} ({})",
                model_name, manifest.quant
            ));
            start_split_pull_thread(Arc::clone(&state), ctx.clone(), model_name, req, target_dir);
        }
    }
}

// ---------------------------------------------------------------------------
// App-log forwarder: drains app_log channel into ConsolePane
// ---------------------------------------------------------------------------

pub(super) fn start_app_log_forwarder(
    rx: std::sync::mpsc::Receiver<String>,
    state: Arc<Mutex<GuiState>>,
    ctx: egui::Context,
) {
    thread::spawn(move || {
        for msg in rx {
            state.lock().unwrap().console.push_line(msg);
            ctx.request_repaint();
        }
    });
}

// ---------------------------------------------------------------------------
// LiteLLM log tail + stats
// ---------------------------------------------------------------------------

pub(super) fn start_log_tail(state: Arc<Mutex<GuiState>>, ctx: egui::Context) {
    thread::spawn(move || {
        use std::fs::{File, OpenOptions};
        use std::io::{BufRead, BufReader, Seek, SeekFrom};

        let log_path = data_dir().join("litellm.log");
        let db_path = data_dir().join("llm_stats.db");

        // Open stats DB; if it fails, continue without stats.
        let db = stats::StatsDb::open(&db_path).ok();

        // Truncate the log file so each app run starts with a clean console.
        if let Some(p) = log_path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let _ = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&log_path);

        let mut last_offset: u64 = 0;

        // Poll loop: read new lines appended to the log file.
        loop {
            thread::sleep(Duration::from_secs(2));

            let Ok(mut file) = File::open(&log_path) else {
                continue;
            };
            let Ok(meta) = file.metadata() else { continue };
            let file_len = meta.len();

            if file_len < last_offset {
                // File was rotated / truncated.
                last_offset = 0;
            }
            if file_len == last_offset {
                continue;
            }

            let _ = file.seek(SeekFrom::Start(last_offset));
            let reader = BufReader::new(&file);
            let mut new_lines: Vec<String> = Vec::new();
            for line in reader.lines().map_while(Result::ok) {
                new_lines.push(line);
            }
            last_offset = file.stream_position().unwrap_or(file_len);

            if new_lines.is_empty() {
                continue;
            }

            let mut s = state.lock().unwrap();
            for line in &new_lines {
                // Error banner detection
                if let Some(msg) = stats::detect_ollama_error(line) {
                    s.ollama_error_banner = Some(msg);
                }
                s.console.push_line(line.clone());
            }

            // Parse request records and write to SQLite.
            if let Some(ref db) = db {
                for line in &new_lines {
                    if let Some(rec) = stats::parse_log_line(line) {
                        let model_name = rec.model.clone();
                        if db.record(&rec).is_ok() {
                            if let Ok(st) = db.get_stats(&model_name) {
                                s.model_stats.insert(model_name, st);
                            }
                        }
                    }
                }
            }

            drop(s);
            ctx.request_repaint();
        }
    });
}

// ---------------------------------------------------------------------------
// MCP auto-discovery
// ---------------------------------------------------------------------------

/// Scan platform-standard MCP directories once at startup and populate
/// `GuiState.discovered_mcp` with any servers not yet in the config.
pub(crate) fn start_mcp_discovery(state: Arc<Mutex<GuiState>>, ctx: egui::Context) {
    thread::spawn(move || {
        let configured_names: Vec<String> = state
            .lock()
            .unwrap()
            .mcp_configs
            .iter()
            .map(|m| m.name.clone())
            .collect();
        let found = crate::mcp::discover_mcp_servers(&configured_names);
        if !found.is_empty() {
            state.lock().unwrap().discovered_mcp = found;
            ctx.request_repaint();
        }
    });
}

// ---------------------------------------------------------------------------
// Background status polling
// ---------------------------------------------------------------------------

pub(super) fn start_status_polling(state: Arc<Mutex<GuiState>>, ctx: egui::Context) {
    thread::spawn(move || {
        use sysinfo::{CpuRefreshKind, RefreshKind, System};
        let mut sys =
            System::new_with_specifics(RefreshKind::new().with_cpu(CpuRefreshKind::everything()));
        loop {
            poll_once(&state, &ctx, &mut sys);
            thread::sleep(Duration::from_secs(4));
        }
    });
}

fn poll_once(state: &Arc<Mutex<GuiState>>, ctx: &egui::Context, sys: &mut sysinfo::System) {
    let (proxy_url, ollama_base) = {
        let s = state.lock().unwrap();
        (
            format!("http://{}:{}", s.proxy_host, s.proxy_port),
            s.models
                .first()
                .map(|m| m.ollama_base.clone())
                .unwrap_or_else(|| OLLAMA_DEFAULT_BASE.to_string()),
        )
    };

    let pid_alive = {
        use crate::config::pid_file_path;
        std::fs::read_to_string(pid_file_path())
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .map(process_alive)
            .unwrap_or(false)
    };
    let api_ok = health::check_once(&proxy_url).unwrap_or(false);
    let admin_ui_ok = if api_ok {
        health::check_admin_ui(&proxy_url)
    } else {
        false
    };

    let ollama_ok = ollama::is_online(&ollama_base);
    let local_models: Vec<ollama::LocalModel> = if ollama_ok {
        ollama::list_local_models(&ollama_base).unwrap_or_default()
    } else {
        vec![]
    };
    let loaded_models = if ollama_ok {
        ollama::list_loaded_models(&ollama_base).unwrap_or_default()
    } else {
        vec![]
    };

    let gpu_info = gpu::detect();

    // CPU usage via sysinfo (cross-platform: Linux, macOS, Windows).
    // refresh_cpu_usage() computes the delta since the last call; the first
    // call returns ~0 which is fine — subsequent polls (every 4 s) are accurate.
    sys.refresh_cpu_usage();
    let cpu_frac = sys.global_cpu_usage() / 100.0;

    let mut s = state.lock().unwrap();
    s.litellm_pid_alive = pid_alive;
    s.litellm_api_ok = api_ok;
    s.admin_ui_healthy = admin_ui_ok;
    s.ollama_online = ollama_ok;
    s.ollama_loaded = loaded_models;
    if gpu_info.is_some() {
        s.gpu_info = gpu_info.clone();
    }
    s.cpu_usage = cpu_frac;

    // Rolling history for sparklines (cap at 60 samples ≈ 4 min at 4 s/poll).
    const HISTORY_CAP: usize = 60;
    if let Some(ref gpu) = gpu_info {
        let frac = if gpu.total_mb > 0 {
            (gpu.total_mb - gpu.free_mb) as f32 / gpu.total_mb as f32
        } else {
            0.0
        };
        s.vram_history.push_back(frac.clamp(0.0, 1.0));
        if s.vram_history.len() > HISTORY_CAP {
            s.vram_history.pop_front();
        }
    }
    s.cpu_history.push_back(cpu_frac.clamp(0.0, 1.0));
    if s.cpu_history.len() > HISTORY_CAP {
        s.cpu_history.pop_front();
    }

    // Models that have a digest but haven't had an update check started yet.
    let mut update_check_needed: Vec<(String, String, String)> = Vec::new();

    // Collect unique non-Ollama backend URLs to health-check after releasing the lock.
    let mut non_ollama_bases: std::collections::HashSet<String> = std::collections::HashSet::new();

    for m in s.models.iter_mut() {
        // Non-Ollama models: status is managed by the backend health check; skip Ollama polling.
        if !m.backend.is_ollama() {
            non_ollama_bases.insert(m.ollama_base.clone());
            continue;
        }

        if matches!(
            m.status,
            ModelStatus::Pulling { .. } | ModelStatus::Deleting | ModelStatus::PullError(_)
        ) {
            continue;
        }
        if ollama_ok {
            if let Some(local) = local_models
                .iter()
                .find(|n| ollama::tag_matches(&n.name, &m.ollama_model))
            {
                m.status = ModelStatus::Available;
                m.size_bytes = local.size_bytes;
                if m.digest != local.digest {
                    m.digest = local.digest.clone();
                    // Digest changed (fresh install or update) — re-check for updates.
                    m.update_check_started = false;
                    m.update_available = None;
                }
            } else {
                m.status = ModelStatus::NotFound;
                m.size_bytes = 0;
            }
        } else {
            m.status = ModelStatus::Unknown;
        }

        // Queue an update check for downloaded Ollama models that haven't been checked yet.
        if !m.update_check_started && !m.digest.is_empty() && !m.ollama_model.starts_with("hf.co/")
        {
            m.update_check_started = true;
            update_check_needed.push((m.name.clone(), m.ollama_model.clone(), m.digest.clone()));
        }
    }
    drop(s);

    // ── MCP server health checks ──────────────────────────────────────────
    // Read configs under the lock, then check each server outside the lock.
    let mcp_servers: Vec<(String, Option<String>, Option<String>)> = {
        let s = state.lock().unwrap();
        s.mcp_configs
            .iter()
            .map(|m| (m.name.clone(), m.url.clone(), m.command.clone()))
            .collect()
    };
    for (name, url, command) in mcp_servers {
        let status = crate::mcp::check_mcp_health(url.as_deref(), command.as_deref());
        state.lock().unwrap().mcp_health.insert(name, status);
    }

    // ── Non-Ollama backend health checks ──────────────────────────────────
    // Each unique non-Ollama base URL is pinged synchronously (3 s timeout).
    // Results are written into GuiState.backend_health.
    for base_url in non_ollama_bases {
        let online = backends::check_backend_health(&base_url);
        let health = BackendHealth {
            online,
            latency_ms: None,
        };
        state
            .lock()
            .unwrap()
            .backend_health
            .insert(base_url, health);
    }

    // Spawn one lightweight thread per model that needs an update check.
    for (name, ollama_model, local_digest) in update_check_needed {
        let state2 = Arc::clone(state);
        let ctx2 = ctx.clone();
        thread::spawn(move || {
            let (family, tag) = match ollama_model.find(':') {
                Some(pos) => (
                    ollama_model[..pos].to_string(),
                    ollama_model[pos + 1..].to_string(),
                ),
                None => (ollama_model.clone(), "latest".to_string()),
            };
            let remote_digest = ollama::fetch_manifest_digest(&family, &tag);
            let update_available = remote_digest.map(|rd| rd != local_digest);
            let mut s2 = state2.lock().unwrap();
            if let Some(m) = s2.models.iter_mut().find(|m| m.name == name) {
                m.update_available = update_available;
            }
            drop(s2);
            ctx2.request_repaint();
        });
    }

    ctx.request_repaint();
}

// ---------------------------------------------------------------------------
// LM Studio model scan
// ---------------------------------------------------------------------------

/// Scan for LM Studio GGUF models on disk in a background thread.
/// Results are written into `GuiState.lmstudio_models` once complete.
pub(super) fn start_lmstudio_scan(state: Arc<Mutex<GuiState>>, ctx: egui::Context) {
    thread::spawn(move || {
        let models = backends::discover_lmstudio_models();
        let mut s = state.lock().unwrap();
        s.lmstudio_models = models;
        s.lmstudio_scan_done = true;
        drop(s);
        ctx.request_repaint();
    });
}

/// Check GitHub releases once at startup and store the result in `GuiState`.
pub(super) fn start_update_check(state: Arc<Mutex<GuiState>>, ctx: egui::Context) {
    thread::spawn(move || {
        if let Some(info) = crate::updater::check_for_update() {
            tracing::info!("Update available: v{}", info.version);
            state.lock().unwrap().update_info = Some(info);
            ctx.request_repaint();
        }
    });
}
