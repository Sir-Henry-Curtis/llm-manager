use std::process::Command;

#[derive(Debug, Clone)]
pub struct GpuInfo {
    pub name: String,
    pub free_mb: u64,
    pub total_mb: u64,
}

#[allow(dead_code)]
impl GpuInfo {
    pub fn total_gb(&self) -> f32 {
        self.total_mb as f32 / 1024.0
    }
    pub fn free_gb(&self) -> f32 {
        self.free_mb as f32 / 1024.0
    }
    /// True if `required_gb` exceeds what this GPU can hold in total.
    pub fn too_large(&self, required_gb: f32) -> bool {
        (required_gb * 1024.0) as u64 > self.total_mb
    }
}

/// Detect the primary GPU and its VRAM. Tries NVIDIA then AMD.
pub fn detect() -> Option<GpuInfo> {
    nvidia().or_else(amd)
}

fn nvidia() -> Option<GpuInfo> {
    let out = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,memory.free,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;

    if !out.status.success() {
        return None;
    }

    let text = String::from_utf8(out.stdout).ok()?;
    let line = text.lines().next()?.trim();
    let mut parts = line.splitn(3, ',');
    let name = parts.next()?.trim().to_string();
    let free_mb: u64 = parts.next()?.trim().parse().ok()?;
    let total_mb: u64 = parts.next()?.trim().parse().ok()?;

    Some(GpuInfo {
        name,
        free_mb,
        total_mb,
    })
}

fn amd() -> Option<GpuInfo> {
    let out = Command::new("rocm-smi")
        .args(["--showmeminfo", "vram", "--json"])
        .output()
        .ok()?;

    if !out.status.success() {
        return None;
    }

    let text = String::from_utf8(out.stdout).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    let card = json.as_object()?.values().next()?;

    let total_bytes: u64 = card["VRAM Total Memory (B)"]
        .as_str()
        .and_then(|s| s.parse().ok())?;
    let used_bytes: u64 = card["VRAM Total Used Memory (B)"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    Some(GpuInfo {
        name: "AMD GPU".to_string(),
        free_mb: total_bytes.saturating_sub(used_bytes) / (1024 * 1024),
        total_mb: total_bytes / (1024 * 1024),
    })
}
