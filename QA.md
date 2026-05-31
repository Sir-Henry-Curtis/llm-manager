# QA Checklist — llm-manager v1.0.0

This checklist must pass on all six platform/variant combinations before the `v1.0.0` tag is applied.

Mark each item ✅ when verified, ❌ if a P1 regression is found (block the release), or ⚠ for a known non-blocking issue.

---

## Platform matrix

| Platform | Variant | Tester | Date | Result |
|----------|---------|--------|------|--------|
| Linux | X11 (Ubuntu 24.04) | | | |
| Linux | Wayland (GNOME) | | | |
| macOS | Apple Silicon (M-series) | | | |
| macOS | Intel x86_64 | | | |
| Windows | Windows 11 Home | | | |
| Windows | Windows 11 Pro | | | |

---

## 1. Installation and first run

- [ ] Binary downloads and runs without a Rust toolchain
- [ ] First launch: API key is generated automatically (not `sk-local`)
- [ ] `config.toml` is created in the platform data directory
- [ ] GUI opens at ~900 × 650 with no visual artifacts
- [ ] The setup flow runs automatically when uv/LiteLLM is not found

---

## 2. LiteLLM proxy lifecycle

- [ ] **Start**: proxy starts; LiteLLM LED turns green within 15 s
- [ ] **Stop**: proxy stops; LED returns to red within 5 s
- [ ] **Restart**: proxy restarts cleanly; models remain configured
- [ ] **Status**: `llm-manager status` reports the correct state
- [ ] API is reachable at `http://localhost:4000/v1` with the correct key
- [ ] Wrong API key returns 401 (proxy enforces auth)

---

## 3. Model management

- [ ] **Ollama search**: search results populate within 5 s
- [ ] **Popular models**: popular panel loads on startup (GPU-filtered correctly)
- [ ] **Download**: downloading a model shows progress; completes correctly
- [ ] **Cancel**: cancelling mid-download stops the transfer without corrupting state
- [ ] **Queue**: queuing multiple models downloads them sequentially
- [ ] **Delete**: deleting a model removes it from Ollama and the config
- [ ] **Update badge**: stale model shows "↑ Update"; clicking updates it
- [ ] **Size switch**: size-variant pills switch the model without proxy restart
- [ ] **VRAM filter**: models exceeding GPU VRAM are hidden (not greyed — hidden)

---

## 4. HuggingFace GGUF browser

- [ ] HF search returns GGUF models sorted by download count
- [ ] Single-file GGUF pills: clicking starts an Ollama pull
- [ ] Split-group pills (`Q5_K_S ×3`): clicking starts a multi-shard download
- [ ] Shard download shows per-shard and total progress
- [ ] Incomplete download resumes from the last complete shard on next launch
- [ ] Completed download auto-adds a LlamaCpp backend entry

---

## 5. Multi-backend

- [ ] llama.cpp model card shows "llama-server not installed" warning when binary absent
- [ ] llama-server installs correctly from Settings → Components → Install
- [ ] Configured LlamaCpp model's llama-server auto-starts when proxy starts
- [ ] Stopping the proxy terminates the llama-server instance
- [ ] LM Studio models discovered from `~/.lmstudio/models`
- [ ] Non-Ollama backend health LEDs reflect actual server availability

---

## 6. MCP server management

- [ ] Adding an HTTP MCP server registers it and shows a health LED
- [ ] Adding a stdio MCP server checks binary path; missing binary shows red
- [ ] Auto-discovery finds `manifest.json` in `~/.config/mcp/` (or platform equivalent)
- [ ] "Register" button adds a discovered server to the config
- [ ] Removing a server updates both the GUI and `config.toml`

---

## 7. System tray (Windows + macOS only)

- [ ] Tray icon appears after launch
- [ ] Icon is green when proxy is running, grey when stopped
- [ ] Tooltip shows model count and status
- [ ] "Show Window" restores a hidden window
- [ ] "Start Proxy" / "Stop Proxy" works from the tray menu
- [ ] "Quit" fully exits the app (not just hide)
- [ ] Close button hides the window to tray (does not quit)

---

## 8. Autostart

- [ ] "Launch at login" toggle writes the platform entry (desktop/plist/registry)
- [ ] After logout → login, llm-manager starts automatically
- [ ] Unchecking "Launch at login" removes the entry
- [ ] "Start minimized" hides the window at launch when proxy is running
- [ ] "Start minimized" has no effect when proxy is stopped (window shows normally)

---

## 9. Auto-update

- [ ] Update banner appears when a newer GitHub release exists
- [ ] "Download" fetches the binary and verifies SHA-256
- [ ] Checksum mismatch is reported as an error (not silently applied)
- [ ] "Restart to Apply" replaces the binary and relaunches
- [ ] Disabling `auto_check_updates` in `config.toml` suppresses the check

---

## 10. Settings

- [ ] API key is masked by default; "Reveal" shows it
- [ ] "Copy" writes the key to the clipboard
- [ ] "Regenerate Key" generates a new key and restarts LiteLLM if running
- [ ] DATABASE_URL field saves to config and is reflected in LiteLLM YAML
- [ ] "Use local SQLite" quick-fills the data dir path
- [ ] Components tab lists all 5 components with correct status

---

## 11. Docker Compose export

- [ ] `llm-manager export-docker-compose` writes `docker-compose.yml` + `litellm_config.yaml`
- [ ] Settings → Advanced → "Export Docker Compose" writes to the data folder and opens it
- [ ] `docker compose up -d` with the output files starts Ollama and LiteLLM correctly
- [ ] The API key in `docker-compose.yml` matches the current config

---

## 12. Wayland (Linux)

- [ ] App launches on Wayland without requiring XWayland
- [ ] Window decorations render correctly (CSD)
- [ ] Tray icon: system tray not available on many Wayland compositors — app runs without it gracefully

---

## 13. Performance

- [ ] App starts and shows the GUI within 3 s on a cold launch
- [ ] Memory usage stays below 150 MB after 30 minutes of idle use
- [ ] Poll cycle (4 s) does not cause visible UI jank
- [ ] Console ring-buffer does not grow unbounded during a long log-tail session

---

## 14. Security

- [ ] API key is not visible in `llm-manager.log`
- [ ] API key is not visible in the LiteLLM proxy log
- [ ] `config.toml` file has restrictive permissions on Unix (600 or equivalent)
- [ ] Embedded PostgreSQL (if used) binds to 127.0.0.1 only
- [ ] No hardcoded credentials in the shipped binary (`strings` check)

---

## Known limitations (non-blocking for v1.0)

| Item | Notes |
|------|-------|
| Linux tray icon | Requires `libappindicator3-dev`; not installed by default on all distros |
| macOS Intel binary | CI builds only Apple Silicon; Intel users must build from source |
| NVML power draw | VRAM usage history tracked; per-model watt-draw deferred (needs NVML) |
| Plugin API | Custom model source plugins deferred to post-v1.0 |
| Per-model cost estimation | Deferred pending NVML or user-configured watt ratings |
| Embedded PostgreSQL superuser password | `"postgres"` account uses a random generated password for `initdb`; intended for development only — use an external PostgreSQL instance for production |

---

## Release sign-off

All items in sections 1–14 must be ✅ (or explicitly waived as a known limitation) before applying the `v1.0.0` tag.

| Reviewer | Platform | Date | Signature |
|----------|----------|------|-----------|
| | Linux X11 | | |
| | macOS Apple Silicon | | |
| | Windows 11 | | |
