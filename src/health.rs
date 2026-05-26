use anyhow::Result;

/// Check whether the LiteLLM proxy is responding.
///
/// Strategy:
/// 1. GET / — no auth required, returns 200 "LiteLLM: RUNNING" when healthy.
/// 2. GET /health with master key — fallback for proxies that block the root.
pub fn check_once(base_url: &str) -> Result<bool> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()?;

    // Root endpoint — no auth, always 200 when the server is up.
    if client
        .get(format!("{}/", base_url))
        .send()
        .map(|r| r.status().is_success())
        .unwrap_or(false)
    {
        return Ok(true);
    }

    // Fallback: /health with master key.
    Ok(client
        .get(format!("{}/health", base_url))
        .header("Authorization", "Bearer sk-local")
        .send()
        .map(|r| r.status().is_success())
        .unwrap_or(false))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn healthy_root_200_returns_true() {
        let mut server = mockito::Server::new();
        let _m = server.mock("GET", "/").with_status(200).create();

        assert_eq!(check_once(&server.url()).unwrap(), true);
    }

    #[test]
    fn unhealthy_server_both_endpoints_fail_returns_false() {
        let mut server = mockito::Server::new();
        let _root = server.mock("GET", "/").with_status(503).create();
        let _health = server
            .mock("GET", "/health")
            .with_status(503)
            .create();

        assert_eq!(check_once(&server.url()).unwrap(), false);
    }

    #[test]
    fn fallback_health_endpoint_used_when_root_fails() {
        let mut server = mockito::Server::new();
        let _root = server.mock("GET", "/").with_status(404).create();
        let _health = server
            .mock("GET", "/health")
            .with_status(200)
            .create();

        assert_eq!(check_once(&server.url()).unwrap(), true);
    }
}

#[allow(dead_code)]
/// Poll `{base_url}/health` up to `max_attempts` times with `interval` between tries.
/// Returns `Ok(true)` once the server is healthy.
pub fn wait_until_ready(
    base_url: &str,
    max_attempts: u32,
    interval: std::time::Duration,
) -> Result<bool> {
    for _ in 0..max_attempts {
        if check_once(base_url)? {
            return Ok(true);
        }
        std::thread::sleep(interval);
    }
    Ok(false)
}
