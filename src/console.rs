//! Embedded console pane — a ring-buffered output display with optional stdin
//! forwarding to an active subprocess.
//!
//! [`ConsolePane`] stores output lines from every subprocess (setup, repair,
//! the LiteLLM log tail, etc.) in a single fixed-capacity ring buffer.  It
//! also holds a shared stdin slot: when a subprocess is running and its stdin
//! is piped, the slot contains a [`SyncSender`] that the GUI input bar uses to
//! write user text to that subprocess.

use std::collections::VecDeque;
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex};

/// Maximum number of lines retained.  Oldest lines are evicted once the buffer
/// reaches this capacity.
pub const CAP: usize = 2_000;

/// Self-contained console state: a fixed-capacity ring buffer of text lines and
/// an optional channel for sending input to an active subprocess.
///
/// The struct itself is not `Clone`; it lives inside [`GuiState`] which is
/// already behind an `Arc<Mutex<>>`.  Background threads that need to push
/// lines hold a clone of the `Arc<Mutex<GuiState>>` and call
/// `state.lock().unwrap().console.push_line(…)`.
#[derive(Debug)]
pub struct ConsolePane {
    lines: VecDeque<String>,
    /// Shared stdin slot.  When a subprocess is running, the subprocess
    /// launcher places the `SyncSender` end of a channel here.  The GUI input
    /// bar reads this slot to decide whether the input field is active, and
    /// writes user input through it.  The subprocess launcher clears the slot
    /// (sets it to `None`) when the process exits, which also drops the sender
    /// and causes the forwarding thread to finish.
    pub active_stdin: Arc<Mutex<Option<SyncSender<String>>>>,
}

impl ConsolePane {
    pub fn new() -> Self {
        Self {
            lines: VecDeque::with_capacity(CAP),
            active_stdin: Arc::new(Mutex::new(None)),
        }
    }

    /// Append `line`, evicting the oldest entry if the buffer is at capacity.
    pub fn push_line(&mut self, line: String) {
        if self.lines.len() >= CAP {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }

    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    pub fn lines(&self) -> impl Iterator<Item = &String> {
        self.lines.iter()
    }

    /// Return a cloned `Arc` handle to the stdin slot, suitable for passing to
    /// subprocess launchers so they can install / clear the sender without
    /// holding the `GuiState` lock.
    pub fn stdin_slot(&self) -> Arc<Mutex<Option<SyncSender<String>>>> {
        Arc::clone(&self.active_stdin)
    }

    /// `true` if a subprocess is currently holding the stdin channel open.
    pub fn stdin_active(&self) -> bool {
        self.active_stdin.lock().unwrap().is_some()
    }

    /// Send `line` to the active subprocess's stdin.  Returns `false` if no
    /// subprocess is currently running.
    pub fn send_input(&self, line: String) -> bool {
        if let Some(tx) = self.active_stdin.lock().unwrap().as_ref() {
            tx.send(line).is_ok()
        } else {
            false
        }
    }
}

impl Default for ConsolePane {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn push_under_capacity() {
        let mut c = ConsolePane::new();
        for i in 0..10 {
            c.push_line(format!("line {i}"));
        }
        assert_eq!(c.line_count(), 10);
        assert_eq!(c.lines().next().unwrap(), "line 0");
    }

    #[test]
    fn evicts_oldest_at_capacity() {
        let mut c = ConsolePane::new();
        for i in 0..(CAP + 5) {
            c.push_line(format!("line {i}"));
        }
        assert_eq!(c.line_count(), CAP);
        // The oldest surviving line should be line 5.
        assert_eq!(c.lines().next().unwrap(), "line 5");
    }

    #[test]
    fn clear_empties_buffer() {
        let mut c = ConsolePane::new();
        c.push_line("hello".to_string());
        c.clear();
        assert_eq!(c.line_count(), 0);
    }

    #[test]
    fn stdin_inactive_by_default() {
        let c = ConsolePane::new();
        assert!(!c.stdin_active());
    }

    #[test]
    fn stdin_slot_shared_across_clones() {
        let c = ConsolePane::new();
        let slot = c.stdin_slot();
        let (tx, _rx) = mpsc::sync_channel(4);
        *slot.lock().unwrap() = Some(tx);
        assert!(c.stdin_active());
    }

    #[test]
    fn send_input_returns_false_when_inactive() {
        let c = ConsolePane::new();
        assert!(!c.send_input("hello".to_string()));
    }

    #[test]
    fn send_input_forwards_to_subprocess() {
        let c = ConsolePane::new();
        let slot = c.stdin_slot();
        let (tx, rx) = mpsc::sync_channel(4);
        *slot.lock().unwrap() = Some(tx);
        assert!(c.send_input("test line".to_string()));
        assert_eq!(rx.recv().unwrap(), "test line");
    }
}
