//! Cross-platform application path resolution, user data directory management,
//! single-instance port detection (race-free bound TcpListener), and browser launcher
//! for installed Windows & macOS builds.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Cross-platform `curl` executable name (`curl.exe` on Windows, `curl` on macOS/Linux).
pub fn curl_binary() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "curl.exe"
    }
    #[cfg(not(target_os = "windows"))]
    {
        "curl"
    }
}

/// Detect whether we are running directly inside a developer source checkout.
fn is_dev_checkout() -> bool {
    Path::new("Cargo.toml").is_file() && Path::new("web-inspector").join("package.json").is_file()
}

/// Resolve the writable per-user data directory for AetherCut:
/// - `AETHERCUT_DATA_DIR` environment override (highest priority)
/// - `.` when running inside the developer source repo (preserves existing dev layout)
/// - Windows installed: `%LOCALAPPDATA%\AetherCut`
/// - macOS installed: `$HOME/Library/Application Support/AetherCut`
/// - Linux installed: `$XDG_DATA_HOME/aethercut` or `$HOME/.local/share/aethercut`
pub fn resolve_data_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("AETHERCUT_DATA_DIR") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            let _ = std::fs::create_dir_all(&p);
            return p;
        }
    }
    if is_dev_checkout() {
        return PathBuf::from(".");
    }

    let dir = resolve_os_user_data_dir();
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn resolve_os_user_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA")
            && !local.trim().is_empty()
        {
            return PathBuf::from(local).join("AetherCut");
        }
        if let Ok(home) = std::env::var("USERPROFILE")
            && !home.trim().is_empty()
        {
            return PathBuf::from(home).join("AppData").join("Local").join("AetherCut");
        }
        PathBuf::from(".")
    }
    #[cfg(target_os = "macos")]
    {
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("AetherCut");
        }
        PathBuf::from(".")
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME")
            && !xdg.trim().is_empty()
        {
            return PathBuf::from(xdg).join("aethercut");
        }
        if let Ok(home) = std::env::var("HOME")
            && !home.trim().is_empty()
        {
            return PathBuf::from(home).join(".local").join("share").join("aethercut");
        }
        PathBuf::from(".")
    }
}

/// Resolve a potentially relative path against the writable AetherCut data directory.
pub fn resolve_under_data_dir(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    let p = PathBuf::from(trimmed);
    if p.is_absolute() {
        p
    } else {
        resolve_data_dir().join(p)
    }
}

/// Locate the compiled `web-inspector/dist` directory regardless of working directory:
/// 1. Explicit `--web-dir` if it contains `index.html`
/// 2. `<exe_dir>/web-inspector/dist` (Windows installed / portable)
/// 3. `<exe_dir>/../Resources/web-inspector/dist` (macOS `.app` bundle)
/// 4. `./web-inspector/dist` (dev checkout fallback)
pub fn resolve_web_dist_dir(explicit: Option<&Path>) -> PathBuf {
    if let Some(p) = explicit
        && p.join("index.html").is_file()
    {
        return p.to_path_buf();
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        let sibling = exe_dir.join("web-inspector").join("dist");
        if sibling.join("index.html").is_file() {
            return sibling;
        }
        let mac_res = exe_dir
            .join("..")
            .join("Resources")
            .join("web-inspector")
            .join("dist");
        if mac_res.join("index.html").is_file() {
            return mac_res;
        }
    }
    let cwd_dist = PathBuf::from("web-inspector").join("dist");
    if cwd_dist.join("index.html").is_file() {
        return cwd_dist;
    }
    explicit.map(Path::to_path_buf).unwrap_or(cwd_dist)
}

/// Check if an AetherCut Studio web server is already responding on `127.0.0.1:port`.
/// Reads up to 8 KiB until EOF so split header/body TCP packets never cause false negatives.
fn is_aethercut_running_on(port: u16) -> bool {
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(300)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let req = format!(
        "GET /api/bootstrap HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut buf = Vec::with_capacity(512);
    let _ = stream.take(8192).read_to_end(&mut buf);
    let body = String::from_utf8_lossy(&buf);
    body.contains("\"active_branch\"") && body.contains("\"token\"")
}

pub enum LaunchListener {
    AlreadyRunning(u16),
    Bound(TcpListener, u16),
}

/// Atomically bind a loopback `TcpListener` starting at `preferred` (avoiding TOCTOU races),
/// or detect an already-running AetherCut Studio instance when `allow_reuse_running` is true.
/// Falls back to an OS-assigned ephemeral port (`127.0.0.1:0`) if all 25 preferred ports are busy.
pub fn acquire_launch_listener(
    preferred: u16,
    allow_reuse_running: bool,
) -> std::io::Result<LaunchListener> {
    if preferred > 0 {
        if let Ok(listener) = TcpListener::bind(("127.0.0.1", preferred)) {
            let port = listener.local_addr()?.port();
            return Ok(LaunchListener::Bound(listener, port));
        }
        if allow_reuse_running && is_aethercut_running_on(preferred) {
            return Ok(LaunchListener::AlreadyRunning(preferred));
        }
        for offset in 1..=25u16 {
            let candidate = preferred.saturating_add(offset);
            if candidate > 1024
                && let Ok(listener) = TcpListener::bind(("127.0.0.1", candidate))
            {
                let port = listener.local_addr()?.port();
                return Ok(LaunchListener::Bound(listener, port));
            }
        }
    }
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    Ok(LaunchListener::Bound(listener, port))
}

/// Strict validation that URL is strictly `http://127.0.0.1:<port>(/)` or `http://localhost:<port>(/)`
/// with no whitespace, quotes, userinfo (`@`), or control chars.
pub fn is_safe_local_studio_url(url: &str) -> bool {
    let trimmed = url.trim();
    let rest = if let Some(r) = trimmed.strip_prefix("http://127.0.0.1:") {
        r
    } else if let Some(r) = trimmed.strip_prefix("http://localhost:") {
        r
    } else {
        return false;
    };
    let port_part = rest.strip_suffix('/').unwrap_or(rest);
    !port_part.is_empty() && port_part.parse::<u16>().is_ok()
}

/// Open the local AetherCut Studio URL in Mozilla Firefox (if installed) or the OS default browser.
pub fn open_studio_in_browser(url: &str) {
    let trimmed = url.trim();
    if !is_safe_local_studio_url(trimmed) {
        return;
    }

    #[cfg(target_os = "windows")]
    {
        let mut firefox_candidates = vec![
            PathBuf::from(r"C:\Program Files\Mozilla Firefox\firefox.exe"),
            PathBuf::from(r"C:\Program Files (x86)\Mozilla Firefox\firefox.exe"),
        ];
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            firefox_candidates.push(PathBuf::from(local).join("Mozilla Firefox").join("firefox.exe"));
        }
        for ff in firefox_candidates {
            if ff.is_file()
                && Command::new(&ff)
                    .arg(trimmed)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .is_ok()
            {
                return;
            }
        }
        let _ = Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", trimmed])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }

    #[cfg(target_os = "macos")]
    {
        if Path::new("/Applications/Firefox.app").exists()
            && Command::new("open")
                .args(["-a", "Firefox", trimmed])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .is_ok()
        {
            return;
        }
        let _ = Command::new("open")
            .arg(trimmed)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        if Command::new("firefox")
            .arg(trimmed)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
        {
            return;
        }
        let _ = Command::new("xdg-open")
            .arg(trimmed)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_web_dist_finds_existing_dir_or_falls_back() {
        let tmp = std::env::temp_dir().join(format!("ac_webdist_{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(tmp.join("index.html"), "<html></html>").unwrap();
        assert_eq!(resolve_web_dist_dir(Some(&tmp)), tmp);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn acquire_launch_listener_skips_busy_port_and_validates_urls() {
        let busy = TcpListener::bind("127.0.0.1:0").unwrap();
        let busy_port = busy.local_addr().unwrap().port();
        match acquire_launch_listener(busy_port, true).unwrap() {
            LaunchListener::Bound(_l, picked) => assert_ne!(picked, busy_port),
            LaunchListener::AlreadyRunning(_) => panic!("non-AetherCut socket must not match"),
        }
        drop(busy);

        assert!(is_safe_local_studio_url("http://127.0.0.1:7842/"));
        assert!(is_safe_local_studio_url("http://localhost:7842"));
        assert!(!is_safe_local_studio_url("http://127.0.0.1:7842@evil.com/"));
        assert!(!is_safe_local_studio_url("http://127.0.0.1:7842/foo bar"));
    }
}
