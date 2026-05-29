# Cross-Platform Issues Reference

Catalogue of platform-specific problems encountered while building llm-manager,
with root causes, workarounds applied, and notes on cleaner long-term solutions.

---

## 1. `os.kill(pid, 0)` means different things on Windows vs Unix

**Severity:** Critical (caused LiteLLM to shut down every time it started with DATABASE_URL)

**Platform:** Windows only

### What happened
Python's Prisma DB health watchdog (`_poll_engine_proc`) calls
`os.kill(engine_pid, 0)` every second to check whether the query engine process
is alive.

On **Unix**, `kill(pid, 0)` is a POSIX liveness probe — it sends no signal and
simply returns whether the process exists.

On **Windows**, Python maps `os.kill(pid, 0)` to
`GenerateConsoleCtrlEvent(CTRL_C_EVENT, pid)`, which actually **sends Ctrl+C**
to the target process group.  The Prisma query engine received Ctrl+C, exited,
and LiteLLM's reconnect cascade brought down the entire proxy.

### Workaround applied
Set `PRISMA_HEALTH_WATCHDOG_ENABLED=false` in the LiteLLM environment on
Windows.  This stops the watchdog from starting its polling loop.  The database
connection itself is unaffected.

```rust
#[cfg(windows)]
cmd.env("PRISMA_HEALTH_WATCHDOG_ENABLED", "false");
```

### Cleaner long-term fix
File an upstream issue / PR against `litellm` (or `prisma-client-python`) to
replace the `os.kill(pid, 0)` liveness probe with a platform-safe alternative:

```python
import sys, os, psutil
def engine_is_alive(pid: int) -> bool:
    if sys.platform == "win32":
        # os.kill(pid, 0) sends CTRL_C_EVENT on Windows — never use it.
        try:
            return psutil.pid_exists(pid)
        except Exception:
            return True
    else:
        try:
            os.kill(pid, 0)
            return True
        except ProcessLookupError:
            return False
        except PermissionError:
            return True
```

Alternatively, open a Prisma Python client issue: the `_try_waitpid_watch`
method already special-cases `win32` correctly (returns False, falls through to
polling), but the polling implementation didn't account for the CTRL_C_EVENT
semantic.

---

## 2. Ctrl+C / CTRL_CLOSE_EVENT propagation through console groups

**Severity:** High (caused STATUS_CONTROL_C_EXIT crashes in the GUI on Windows)

**Platform:** Windows only

### What happened
On Windows, child processes that share the parent's console group receive
`CTRL_CLOSE_EVENT` and Ctrl+C events when the console is closed or Ctrl+C is
pressed.  Node.js (Prisma CLI) and Python (LiteLLM) processes were crashing with
`STATUS_CONTROL_C_EXIT` when the GUI window was closed.

### Workaround applied
All subprocesses are spawned with `CREATE_NO_WINDOW` (0x08000000).  This
detaches them from the parent's console group so signals do not propagate.

```rust
#[cfg(windows)]
fn no_window(cmd: &mut Command) {
    use std::os::windows::process::CommandExt;
    cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
}
```

Applied to: LiteLLM spawn, tasklist, taskkill, pg_ctl, initdb, psql, prisma.

### Interaction with issue #1
`CREATE_NO_WINDOW` means the process has no console.  When it spawns children
(e.g. the Prisma query engine), those children also inherit the no-console state
and may get new hidden consoles from Windows, making `GenerateConsoleCtrlEvent`
behave differently.  This is what made issue #1 a cascade rather than a silent
failure.

### Cleaner long-term fix
Use `CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP` together to give each
long-lived subprocess its own process group.  This is more explicit than relying
on console inheritance behaviour.

---

## 3. `os.waitpid` and `pidfd_open` are Unix-only

**Severity:** Medium (graceful degradation already in place upstream)

**Platform:** Windows / older Linux kernels

### What happened
LiteLLM's Prisma engine watcher tries three methods in priority order:
1. `os.waitpid()` in a thread — returns `False` immediately on Windows
2. `pidfd_open()` fd registered with asyncio — unavailable pre-Linux-5.3 and
   all of Windows
3. `os.kill(pid, 0)` polling — the fallback, and the broken path on Windows
   (see issue #1)

The code correctly guards methods 1 and 2 but method 3 uses a fundamentally
wrong primitive on Windows.

### Workaround applied
Disabling the watchdog entirely on Windows (issue #1 fix) sidesteps this.

### Cleaner long-term fix
Fix the fallback to use `psutil.pid_exists()` or
`ctypes.windll.kernel32.OpenProcess` on Windows instead of `os.kill`.

---

## 4. Python venv layout differs by platform

**Severity:** Low (handled from day one)

**Platform:** Windows vs Unix

### What happened
The Python virtual environment places executables in different directories:

| Platform | Executables | Python binary |
|----------|-------------|---------------|
| Windows  | `.venv\Scripts\` | `python.exe` |
| Unix     | `.venv/bin/` | `python3` |

Binary extensions also differ: `.exe` on Windows, no extension on Unix.

### Workaround applied
```rust
pub fn venv_bin_dir() -> PathBuf {
    if cfg!(windows) {
        venv_dir().join("Scripts")
    } else {
        venv_dir().join("bin")
    }
}

pub fn exe(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}
```

---

## 5. Process termination: `taskkill` vs `SIGTERM`

**Severity:** Low (handled from day one)

**Platform:** Windows vs Unix

### What happened
Stopping LiteLLM requires sending a termination signal.  Unix uses POSIX
`SIGTERM`; Windows has no equivalent and requires the Win32 `TerminateProcess`
API (surfaced as `taskkill /F`).

The `nix` crate (which provides `Signal::SIGTERM`) is Unix-only and cannot be
compiled on Windows.

### Workaround applied
Conditional compilation:

```rust
#[cfg(unix)]
fn kill_process(pid: u32) -> Result<()> {
    use nix::sys::signal::{kill, Signal};
    kill(Pid::from_raw(pid as i32), Signal::SIGTERM)...
}

#[cfg(windows)]
fn kill_process(pid: u32) -> Result<()> {
    Command::new("taskkill").args(["/PID", &pid.to_string(), "/F"])...
}
```

### Cleaner long-term fix
The `sysinfo` crate (already a dependency) can terminate processes
cross-platform via `Process::kill()`.  Alternatively, use the `windows` crate to
call `TerminateProcess` directly rather than shelling out to `taskkill`.

---

## 6. PID liveness check on Windows requires `tasklist`

**Severity:** Low (works, but slow — tasklist spawns a new process)

**Platform:** Windows only

### What happened
`process_alive(pid)` on Unix uses `kill(pid, 0)` (a fast kernel call with no
signal sent — the correct use of signal 0).  On Windows, this is not safe (see
issue #1), so we use `tasklist /FI "PID eq N"` instead.

### Workaround applied
```rust
#[cfg(windows)]
fn pid_alive(pid: u32) -> bool {
    let mut cmd = Command::new("tasklist");
    cmd.args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])...
}
```

### Cleaner long-term fix
Use `sysinfo::System::process(pid)` — already a dependency, fast, and
cross-platform.  Example:

```rust
fn pid_alive(pid: u32) -> bool {
    let mut sys = sysinfo::System::new();
    sys.refresh_process(sysinfo::Pid::from_u32(pid));
    sys.process(sysinfo::Pid::from_u32(pid)).is_some()
}
```

---

## 7. UTF-8 I/O encoding must be forced on Windows

**Severity:** Medium (causes garbled output / parse failures without it)

**Platform:** Windows only

### What happened
Python on Windows defaults to the system code page (often CP1252 or similar)
for stdout/stderr when not attached to a UTF-8 terminal.  LiteLLM's log output
and Prisma's output contained non-ASCII characters that were mangled.

### Workaround applied
Force UTF-8 for all Python subprocesses:

```rust
cmd.env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8");
```

Applied to: LiteLLM spawn, prisma db push, prisma generate.

---

## 8. Startup latency differs by platform and configuration

**Severity:** Low (UX issue — health check fires too early)

**Platform:** Windows (slower Prisma startup)

### What happened
`process::start()` waits 2 seconds then performs a health check on LiteLLM.
When `DATABASE_URL` is configured, LiteLLM's startup includes Prisma connecting
to PostgreSQL, which takes longer.  The health check was reporting "not yet
ready" even though LiteLLM eventually came up fine.

### Workaround applied
Extend the startup wait to 5 seconds when DATABASE_URL is configured:

```rust
let startup_wait = if effective_db_url(&cfg.server).is_some() { 5 } else { 2 };
std::thread::sleep(std::time::Duration::from_secs(startup_wait));
```

### Cleaner long-term fix
Poll with a short interval instead of a single fixed sleep.
`health::wait_until_ready` already exists for this — use it in `start()`:

```rust
health::wait_until_ready(&base_url, 20, Duration::from_millis(500))
```

This polls for up to 10 seconds (20 × 500 ms) and returns as soon as the server
is ready, rather than always waiting the maximum.

---

## 9. TCP RST from HTTP clients triggers `WinError 10054` in server logs

**Severity:** Low (noise — no functional impact)

**Platform:** Windows + Python 3.10

### What happened
The admin UI health check (`check_admin_ui`) followed the 307 redirect from
`/ui` to `/ui/`.  After receiving the response, reqwest closed the TCP
connection.  On Windows, some connection closures emit a TCP RST instead of a
graceful FIN.  Python 3.10's `ProactorEventLoop` does not suppress the resulting
`ConnectionResetError` in `_call_connection_lost`, so a full traceback appeared
in the LiteLLM log every 4 seconds:

```
ConnectionResetError: [WinError 10054] An existing connection was forcibly
closed by the remote host
```

Python 3.11+ suppresses this specific error path.

### Workaround applied
Stop following the redirect.  A 307 from `/ui` already proves the endpoint
exists — treat `2xx | 3xx` as healthy:

```rust
reqwest::blocking::Client::builder()
    .redirect(reqwest::redirect::Policy::none())
    ...
    .map(|r| r.status().is_success() || r.status().is_redirection())
```

### Cleaner long-term fix
Upgrade the LiteLLM venv to Python 3.11+.  The fix is already in CPython;
no code change needed on our side.

---

## 10. Application icon format is platform-specific

**Severity:** Low (cosmetic)

**Platform:** Windows / macOS / Linux

### What happened
Each platform uses a different icon format:
- Windows: `.ico` (multi-resolution bitmap container)
- macOS: `.icns`
- Linux: `.png` (usually 256×256 or 512×512)

The `eframe` viewport builder takes `egui::IconData` (raw RGBA pixels), so the
icon file must be decoded at compile time or runtime.

### Workaround applied
Embed the `.ico` file on Windows only using the `ico` crate:

```rust
#[cfg(windows)]
const ICON_BYTES: &[u8] = include_bytes!("../artificial-intelligence.ico");

#[cfg(windows)]
fn load_icon() -> Option<egui::IconData> {
    let dir = ico::IconDir::read(Cursor::new(ICON_BYTES)).ok()?;
    let entry = dir.entries().iter().max_by_key(|e| e.width() * e.height())?;
    let img = entry.decode().ok()?;
    Some(egui::IconData { rgba: img.rgba_data().to_vec(), width: img.width(), height: img.height() })
}
```

macOS and Linux return `None` and use the eframe default.

### Cleaner long-term fix
Add platform-specific assets to the `assets/` directory and wire them into the
build system (`build.rs` for Windows resource embedding, `cargo-bundle` metadata
for macOS `.app`).

---

## 10. `eframe` / `egui` backend features differ by platform

**Severity:** Low (build concern)

**Platform:** Linux (requires X11/Wayland feature flags)

### What happened
`eframe` on Linux must be built with explicit windowing system features.
The default feature set does not compile on Linux without `x11` and/or
`wayland`.

### Workaround applied
Platform-conditional dependency in `Cargo.toml`:

```toml
[target.'cfg(target_os = "linux")'.dependencies]
eframe = { version = "0.33.3", default-features = false,
           features = ["default_fonts", "glow", "x11", "wayland"] }

[target.'cfg(target_os = "macos")'.dependencies]
eframe = { version = "0.33.3", default-features = false,
           features = ["default_fonts", "glow"] }

[target.'cfg(target_os = "windows")'.dependencies]
eframe = { version = "0.33.3", default-features = false,
           features = ["default_fonts", "glow"] }
```

---

## 11. `asyncio` event loop policy differs by platform

**Severity:** Medium (affects all Python async behaviour in subprocesses)

**Platform:** Windows only

### What happened
Python on Windows uses `ProactorEventLoop` by default for `asyncio.run()`.
On Linux/macOS it uses `SelectorEventLoop`.  `ProactorEventLoop` has different
behaviour for:
- Subprocess pipe management (can block the event loop differently)
- Signal handling (`loop.add_signal_handler()` raises `NotImplementedError`)
- `os.waitpid` integration (not available, hence the watchdog fallback chain)

LiteLLM correctly detects this (`_get_loop_type()` returns `None` on Windows,
letting uvicorn choose `ProactorEventLoop`) but the downstream effects of
subprocess management with ProactorEventLoop contributed to the watchdog issue.

### Cleaner long-term fix
No fix needed on our side — this is upstream Python/uvicorn/litellm territory.
Awareness is the key takeaway: any Python subprocess started inside a
`ProactorEventLoop` on Windows will have different pipe/handle semantics than on
Unix.

---

## 12. PostgreSQL binary paths and service management

**Severity:** Medium (required platform-specific setup code)

**Platform:** Windows vs Unix

### What happened
On Linux/macOS, PostgreSQL is typically installed as a system service managed
by `systemctl` or `launchd`.  On Windows, there is no standard system package
and the embedded distribution (downloaded via our installer) is the practical
path.  The `pg_ctl`, `initdb`, and `psql` binaries live in different locations
on each platform.

### Workaround applied
The `database.rs` module resolves binary paths relative to our embedded
`pgsql/bin/` directory and uses `CREATE_NO_WINDOW` on all pg tool invocations.

### Cleaner long-term fix
Abstract the "is PostgreSQL reachable" check behind a trait so unit tests
can mock it, and add macOS Homebrew / Linux apt path detection for users who
have system PostgreSQL installed.

---

## Summary Table

| # | Issue | Platform | Fixed? | Clean fix available? |
|---|-------|----------|--------|----------------------|
| 1 | `os.kill(pid,0)` = CTRL_C_EVENT on Windows | Windows | ✓ (watchdog disabled) | Upstream PR to prisma/litellm |
| 2 | Console Ctrl+C propagation to children | Windows | ✓ (CREATE_NO_WINDOW) | Use CREATE_NEW_PROCESS_GROUP |
| 3 | `waitpid`/`pidfd` unavailable on Windows | Windows | ✓ (via fix #1) | Fix watchdog fallback in upstream |
| 4 | Venv layout `Scripts` vs `bin` | Windows | ✓ | Already clean |
| 5 | `SIGTERM` vs `taskkill` | Windows | ✓ | Use sysinfo for cleaner API |
| 6 | PID liveness via `tasklist` | Windows | ✓ (works) | Use sysinfo instead |
| 7 | UTF-8 encoding for Python processes | Windows | ✓ | Already clean |
| 8 | Startup latency with DATABASE_URL | Windows | ✓ (5s wait) | Poll with wait_until_ready |
| 9 | Icon format per platform | All | ✓ (ico on Win) | Add icns/png assets |
| 10 | eframe feature flags | Linux | ✓ | Already clean |
| 11 | ProactorEventLoop vs SelectorEventLoop | Windows | N/A (upstream) | Awareness only |
| 12 | PostgreSQL paths and service management | All | ✓ (embedded) | Add system-pg detection |
