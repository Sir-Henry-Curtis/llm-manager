use anyhow::Result;

/// Check whether the LiteLLM proxy is responding.
///
/// Strategy:
/// 1. GET / — no auth required, returns 200 "LiteLLM: RUNNING" when healthy.
/// 2. GET /health without credentials — fallback for proxies that block the root.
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

    // Fallback: do not guess a master key here. The app generates its own key,
    // and health checks must not depend on a stale hardcoded credential.
    Ok(client
        .get(format!("{}/health", base_url))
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
        let _health = server.mock("GET", "/health").with_status(503).create();

        assert_eq!(check_once(&server.url()).unwrap(), false);
    }

    #[test]
    fn fallback_health_endpoint_used_when_root_fails() {
        let mut server = mockito::Server::new();
        let _root = server.mock("GET", "/").with_status(404).create();
        let _health = server.mock("GET", "/health").with_status(200).create();

        assert_eq!(check_once(&server.url()).unwrap(), true);
    }

    #[test]
    fn check_admin_ui_returns_true_on_200() {
        let mut server = mockito::Server::new();
        let _m = server.mock("GET", "/ui").with_status(200).create();
        assert!(check_admin_ui_at(&server.url(), "/ui"));
    }

    #[test]
    fn check_admin_ui_returns_true_on_307() {
        let mut server = mockito::Server::new();
        let _m = server.mock("GET", "/ui").with_status(307).create();
        assert!(check_admin_ui_at(&server.url(), "/ui"));
    }

    #[test]
    fn check_admin_ui_returns_false_on_non_200() {
        let mut server = mockito::Server::new();
        let _m = server.mock("GET", "/ui").with_status(404).create();
        assert!(!check_admin_ui_at(&server.url(), "/ui"));
    }
}

/// Return true if the LiteLLM admin UI at `{base_url}/ui` responds with HTTP 200.
/// A false result means either the proxy is down or the admin UI is not configured
/// (no database_url set in the LiteLLM config).
pub fn check_admin_ui(base_url: &str) -> bool {
    check_admin_ui_at(base_url, "/ui")
}

fn check_admin_ui_at(base_url: &str, path: &str) -> bool {
    // Do not follow redirects: /ui returns 307 → /ui/ and following it causes
    // a TCP RST on Windows that generates noisy WinError 10054 tracebacks in
    // the server log (Python 3.10 ProactorEventLoop doesn't suppress them).
    // A 3xx response proves the admin UI endpoint exists and is healthy.
    reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .ok()
        .and_then(|c| c.get(format!("{base_url}{path}")).send().ok())
        .map(|r| r.status().is_success() || r.status().is_redirection())
        .unwrap_or(false)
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
