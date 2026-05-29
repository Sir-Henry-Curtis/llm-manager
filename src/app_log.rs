//! Application-level log channel.
//!
//! All non-GUI code (process, setup, CLI commands) routes status messages here
//! instead of printing directly to stdout.  The active sink is chosen once at
//! startup:
//!
//! - **GUI mode** (`init_gui`): buffered channel whose receiver is drained by a
//!   background thread that pushes lines into the ConsolePane.
//! - **CLI mode** (`init_cli`): messages are printed directly to stdout so the
//!   terminal user sees them immediately.
//! - **Uninitialized** (tests): messages are silently dropped.

use std::sync::{mpsc, OnceLock};

enum Sink {
    Gui(mpsc::SyncSender<String>),
    Cli,
}

static SINK: OnceLock<Sink> = OnceLock::new();

/// Initialize for GUI mode.  Returns the `Receiver` end for the background
/// draining thread; must be called before any `push` that should be observed.
pub fn init_gui() -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::sync_channel(4096);
    let _ = SINK.set(Sink::Gui(tx));
    rx
}

/// Initialize for CLI mode.  Future `push` calls print directly to stdout.
pub fn init_cli() {
    let _ = SINK.set(Sink::Cli);
}

/// Send a log message to the active sink.
pub fn push(msg: impl Into<String>) {
    match SINK.get() {
        Some(Sink::Gui(tx)) => {
            let _ = tx.send(msg.into());
        }
        Some(Sink::Cli) => println!("{}", msg.into()),
        None => {}
    }
}
