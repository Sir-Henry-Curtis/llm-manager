//! Minimal ANSI SGR escape-sequence parser for console log colorization.
//!
//! Handles the most common codes found in Python/LiteLLM/Ollama output:
//! standard 8/16 colors, 256-color, 24-bit truecolor, bold, and reset.
//! All non-SGR sequences (cursor movement, erase, etc.) are stripped silently.

use egui::Color32;

pub const DEFAULT_FG: Color32 = Color32::from_rgb(160, 160, 165);

/// A run of plain text sharing a single foreground color.
pub struct Segment {
    pub text: String,
    #[allow(dead_code)]
    pub color: Color32,
}

/// Parse one log line into colored segments by interpreting ANSI SGR codes.
pub fn parse_line(line: &str) -> Vec<Segment> {
    let mut out: Vec<Segment> = Vec::new();
    let mut buf = String::new();
    let mut fg = DEFAULT_FG;
    let mut bold = false;
    let mut s = line;

    loop {
        let Some(esc_pos) = s.find('\x1b') else {
            buf.push_str(s);
            break;
        };
        buf.push_str(&s[..esc_pos]);
        s = &s[esc_pos + 1..]; // skip ESC

        // Only handle CSI sequences: ESC [
        if !s.starts_with('[') {
            continue; // drop lone ESC, keep scanning
        }
        s = &s[1..]; // skip '['

        // Parameter bytes: 0x30–0x3F  Final byte: 0x40–0x7E
        let end = s
            .bytes()
            .position(|b| (0x40..=0x7E).contains(&b))
            .unwrap_or(s.len());
        let cmd = s.as_bytes().get(end).copied().unwrap_or(0);

        if cmd == b'm' {
            // SGR: apply color/style change
            if !buf.is_empty() {
                out.push(Segment {
                    text: std::mem::take(&mut buf),
                    color: fg,
                });
            }
            (fg, bold) = apply_sgr(&s[..end], fg, bold);
        }
        // All other CSI commands are stripped
        s = if end < s.len() { &s[end + 1..] } else { "" };
    }

    if !buf.is_empty() {
        out.push(Segment {
            text: buf,
            color: fg,
        });
    }
    if out.is_empty() {
        out.push(Segment {
            text: String::new(),
            color: fg,
        });
    }
    out
}

/// Returns `true` if the line contains at least one ANSI escape sequence.
pub fn has_escapes(line: &str) -> bool {
    line.contains('\x1b')
}

// ---------------------------------------------------------------------------
// Internals
// ---------------------------------------------------------------------------

fn apply_sgr(params: &str, mut fg: Color32, mut bold: bool) -> (Color32, bool) {
    if params.is_empty() || params == "0" {
        return (DEFAULT_FG, false);
    }

    let mut iter = params.split(';').filter_map(|p| p.parse::<u8>().ok());
    while let Some(code) = iter.next() {
        match code {
            0 => {
                fg = DEFAULT_FG;
                bold = false;
            }
            1 => bold = true,
            2 | 3 | 4 | 5 | 7 | 8 | 9 => {} // dim/italic/underline/etc. — ignored
            22 => bold = false,
            30..=37 => fg = sgr_color(code - 30, bold),
            38 => match iter.next() {
                Some(5) => {
                    // 256-color: 38;5;n
                    if let Some(n) = iter.next() {
                        fg = color_256(n);
                    }
                }
                Some(2) => {
                    // Truecolor: 38;2;r;g;b
                    if let (Some(r), Some(g), Some(b)) = (iter.next(), iter.next(), iter.next()) {
                        fg = Color32::from_rgb(r, g, b);
                    }
                }
                _ => {}
            },
            39 => fg = DEFAULT_FG,
            40..=49 | 100..=107 => {} // background colors — ignored
            90..=97 => fg = sgr_color(code - 90 + 8, false),
            _ => {}
        }
    }
    (fg, bold)
}

fn sgr_color(idx: u8, bold: bool) -> Color32 {
    // xterm-compatible 16-color palette
    match (idx, bold) {
        (0, false) => Color32::from_rgb(0, 0, 0),
        (0, true) => Color32::from_rgb(85, 85, 85),
        (1, false) => Color32::from_rgb(170, 0, 0),
        (1, true) => Color32::from_rgb(255, 85, 85),
        (2, false) => Color32::from_rgb(0, 170, 0),
        (2, true) => Color32::from_rgb(85, 255, 85),
        (3, false) => Color32::from_rgb(170, 85, 0),
        (3, true) => Color32::from_rgb(255, 255, 85),
        (4, false) => Color32::from_rgb(0, 0, 170),
        (4, true) => Color32::from_rgb(85, 85, 255),
        (5, false) => Color32::from_rgb(170, 0, 170),
        (5, true) => Color32::from_rgb(255, 85, 255),
        (6, false) => Color32::from_rgb(0, 170, 170),
        (6, true) => Color32::from_rgb(85, 255, 255),
        (7, false) => Color32::from_rgb(170, 170, 170),
        (7, true) => Color32::from_rgb(255, 255, 255),
        (8, _) => Color32::from_rgb(85, 85, 85),
        (9, _) => Color32::from_rgb(255, 85, 85),
        (10, _) => Color32::from_rgb(85, 255, 85),
        (11, _) => Color32::from_rgb(255, 255, 85),
        (12, _) => Color32::from_rgb(85, 85, 255),
        (13, _) => Color32::from_rgb(255, 85, 255),
        (14, _) => Color32::from_rgb(85, 255, 255),
        (15, _) => Color32::from_rgb(255, 255, 255),
        _ => DEFAULT_FG,
    }
}

fn color_256(idx: u8) -> Color32 {
    if idx < 16 {
        return sgr_color(idx, false);
    }
    if idx < 232 {
        let i = idx - 16;
        let b = i % 6;
        let g = (i / 6) % 6;
        let r = i / 36;
        let scale = |v: u8| if v == 0 { 0u8 } else { v * 40 + 55 };
        return Color32::from_rgb(scale(r), scale(g), scale(b));
    }
    let v = (idx - 232) * 10 + 8;
    Color32::from_rgb(v, v, v)
}
