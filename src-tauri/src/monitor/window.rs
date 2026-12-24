// Active-window providers: what currently has focus (class plus title).
//
// The guiding principle is capability detection: detect_provider() tries the
// providers in turn and returns the first that works; if none do, app tracking
// is simply off (activity_log.app = NULL), with no errors and no settings.
//
// Implemented: Hyprland (IPC socket). Future candidates: X11
// (_NET_ACTIVE_WINDOW) and Windows (GetForegroundWindow), added as new branches
// in detect_provider().

#[cfg(unix)]
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
#[cfg(unix)]
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub struct WindowInfo {
    pub app: String,   // the window class (for example "kitty", "zen")
    pub title: String, // the title: never written to the DB, but useful for future rules
}

pub trait WindowProvider: Send + Sync {
    fn name(&self) -> &'static str;
    fn current_window(&self) -> Option<WindowInfo>;
}

// The path to Hyprland's IPC socket. A pure function, testable without the environment.
#[cfg(unix)]
fn hypr_socket_path(runtime_dir: &str, signature: &str) -> PathBuf {
    PathBuf::from(runtime_dir).join("hypr").join(signature).join(".socket.sock")
}

// The `j/activewindow` reply is JSON with class/title fields (among a dozen
// others). An empty object, non-JSON, or a missing class means no active window.
#[cfg(unix)]
fn parse_active_window(raw: &str) -> Option<WindowInfo> {
    let v: serde_json::Value = serde_json::from_str(raw).ok()?;
    let app = v.get("class")?.as_str()?.trim().to_string();
    if app.is_empty() {
        return None;
    }
    let title = v.get("title").and_then(|t| t.as_str()).unwrap_or("").to_string();
    Some(WindowInfo { app, title })
}

#[cfg(unix)]
pub struct HyprlandProvider {
    socket: PathBuf,
}

#[cfg(unix)]
impl HyprlandProvider {
    pub fn detect() -> Option<Self> {
        let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
        let runtime = std::env::var("XDG_RUNTIME_DIR").ok()?;
        let socket = hypr_socket_path(&runtime, &sig);
        socket.exists().then_some(Self { socket })
    }
}

#[cfg(unix)]
impl WindowProvider for HyprlandProvider {
    fn name(&self) -> &'static str {
        "Hyprland"
    }

    // One request per connection: that is how the hyprctl protocol works. The
    // socket is local and the call happens a few times a minute, so
    // the cost is nil.
    fn current_window(&self) -> Option<WindowInfo> {
        let mut stream = UnixStream::connect(&self.socket).ok()?;
        let patience = Some(std::time::Duration::from_secs(1));
        stream.set_read_timeout(patience).ok()?;
        stream.set_write_timeout(patience).ok()?;
        stream.write_all(b"j/activewindow").ok()?;
        let mut raw = String::new();
        stream.read_to_string(&mut raw).ok()?;
        parse_active_window(&raw)
    }
}

pub fn detect_provider() -> Option<std::sync::Arc<dyn WindowProvider>> {
    #[cfg(unix)]
    if let Some(p) = HyprlandProvider::detect() {
        return Some(std::sync::Arc::new(p));
    }
    None
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn socket_path_layout() {
        assert_eq!(
            hypr_socket_path("/run/user/1000", "abc123"),
            PathBuf::from("/run/user/1000/hypr/abc123/.socket.sock")
        );
    }

    #[test]
    fn parses_class_and_title() {
        let raw = r#"{"address":"0x1","class":"kitty","title":"~/Projects","pid":42}"#;
        assert_eq!(
            parse_active_window(raw),
            Some(WindowInfo { app: "kitty".into(), title: "~/Projects".into() })
        );
    }

    #[test]
    fn no_active_window_variants() {
        assert_eq!(parse_active_window("{}"), None); // an empty desktop
        assert_eq!(parse_active_window("Invalid"), None); // a non-JSON reply
        assert_eq!(parse_active_window(r#"{"class":""}"#), None); // an empty class
        assert_eq!(parse_active_window(r#"{"class":"x"}"#).unwrap().title, ""); // no title
    }
}
