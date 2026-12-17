//! Layer-3 privacy-isolated opt-in Local Notifications capability (`fyre.notifications`, `SPEC.md` §8.2)
//! backed natively by [`rune_notify`].
//!
//! This crate MUST NEVER be listed as a dependency of `fyre-rune`, `fyre-showcase-kit`,
//! `fyre-showcase-app`, or `fyre_starter` so apps that do not opt into notifications link ZERO
//! `UserNotifications` / `UNUserNotificationCenter` symbols.
//!
//! Conforms to `fyre-tck/fixtures/capabilities/schemas.json`:
//! - `requestPermission` returns `{"status":"granted"|"denied"|"undetermined"}` (defaults to
//!   honest platform status / `"undetermined"`, never silently auto-granting).
//! - `post` requires non-empty string `"title"`, accepts optional string `"id"` & `"body"`, and
//!   returns `{"delivered":bool,"id":string}` (or `{"delivered":false,"error":"permission_denied"}`).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use fyre_bridge::{FyreCapabilityProvider, JsonValue, capability_ids, write_json_string};

/// Canonical capability ID for local notifications (`SPEC.md` §8.2).
pub const CAPABILITY_ID: &str = capability_ids::NOTIFICATIONS;

/// Canonical notification permission status (`fyre-tck/fixtures/capabilities/schemas.json`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationPermissionStatus {
    Granted,
    Denied,
    Undetermined,
}

impl NotificationPermissionStatus {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Granted => "granted",
            Self::Denied => "denied",
            Self::Undetermined => "undetermined",
        }
    }

    #[must_use]
    pub fn from_rune_permission(perm: rune_notify::Permission) -> Self {
        match perm {
            rune_notify::Permission::Allowed | rune_notify::Permission::Provisional => {
                Self::Granted
            }
            rune_notify::Permission::Denied => Self::Denied,
            rune_notify::Permission::NotDetermined | rune_notify::Permission::Unavailable => {
                Self::Undetermined
            }
            _ => Self::Undetermined,
        }
    }
}

/// A notification dispatched through [`FyreNotificationsCapability`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FyreNotificationRecord {
    pub id: String,
    pub title: String,
    pub body: String,
}

/// Pluggable backend handling notification permission requests and delivery.
pub trait FyreNotificationBackend: Send + Sync {
    fn request_permission(&self) -> Result<NotificationPermissionStatus, String>;
    fn post(&self, id: Option<&str>, title: &str, body: &str) -> Result<Option<String>, String>;
}

/// Real native OS notification backend powered by [`rune_notify`]
/// (`UNUserNotificationCenter` on macOS/iOS, WinRT toasts on Windows, XDG/D-Bus on Linux).
#[derive(Debug, Default)]
pub struct RuneNotificationBackend {
    next_id: AtomicU64,
}

impl RuneNotificationBackend {
    #[must_use]
    pub fn new() -> Self {
        Self { next_id: AtomicU64::new(1) }
    }
}

impl FyreNotificationBackend for RuneNotificationBackend {
    fn request_permission(&self) -> Result<NotificationPermissionStatus, String> {
        if rune_notify::is_headless() || !rune_notify::available() {
            return Ok(NotificationPermissionStatus::Undetermined);
        }
        let (tx, rx) = mpsc::channel();
        rune_notify::request_permission(move |perm| {
            let _ = tx.send(NotificationPermissionStatus::from_rune_permission(perm));
        });
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(status) => Ok(status),
            Err(_) => Ok(NotificationPermissionStatus::Undetermined),
        }
    }

    fn post(&self, id: Option<&str>, title: &str, body: &str) -> Result<Option<String>, String> {
        if rune_notify::is_headless() || !rune_notify::available() {
            return Ok(None);
        }
        let assigned_id = id
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                format!("fyre-notif-{}", self.next_id.fetch_add(1, Ordering::Relaxed))
            });
        let notif = rune_notify::Notification::new(&assigned_id, title).body(body);
        if rune_notify::post(&notif) {
            Ok(Some(assigned_id))
        } else {
            Ok(None)
        }
    }
}

/// Deterministic recording in-memory notification backend for tests and headless runners.
/// Defaults to [`NotificationPermissionStatus::Undetermined`] (never silently auto-granted).
#[derive(Debug)]
pub struct RecordingNotificationBackend {
    status: Mutex<NotificationPermissionStatus>,
    delivered: Mutex<Vec<FyreNotificationRecord>>,
    next_id: AtomicU64,
}

impl Default for RecordingNotificationBackend {
    fn default() -> Self {
        Self::with_status(NotificationPermissionStatus::Undetermined)
    }
}

impl RecordingNotificationBackend {
    #[must_use]
    pub fn new(granted: bool) -> Self {
        Self::with_status(if granted {
            NotificationPermissionStatus::Granted
        } else {
            NotificationPermissionStatus::Denied
        })
    }

    #[must_use]
    pub fn with_status(status: NotificationPermissionStatus) -> Self {
        Self {
            status: Mutex::new(status),
            delivered: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
        }
    }

    pub fn set_status(&self, status: NotificationPermissionStatus) {
        if let Ok(mut g) = self.status.lock() {
            *g = status;
        }
    }

    #[must_use]
    pub fn delivered(&self) -> Vec<FyreNotificationRecord> {
        self.delivered.lock().map(|g| g.clone()).unwrap_or_default()
    }
}

impl FyreNotificationBackend for RecordingNotificationBackend {
    fn request_permission(&self) -> Result<NotificationPermissionStatus, String> {
        self.status
            .lock()
            .map(|g| *g)
            .map_err(|_| "notification backend mutex poisoned".to_owned())
    }

    fn post(&self, id: Option<&str>, title: &str, body: &str) -> Result<Option<String>, String> {
        let status = self.request_permission()?;
        if status != NotificationPermissionStatus::Granted {
            return Ok(None);
        }
        let assigned_id = id
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("notif-{}", self.next_id.fetch_add(1, Ordering::Relaxed)));
        if let Ok(mut list) = self.delivered.lock() {
            list.push(FyreNotificationRecord {
                id: assigned_id.clone(),
                title: title.to_owned(),
                body: body.to_owned(),
            });
        }
        Ok(Some(assigned_id))
    }
}

/// Opt-in `fyre.notifications` capability provider.
pub struct FyreNotificationsCapability {
    backend: Arc<dyn FyreNotificationBackend>,
}

impl Default for FyreNotificationsCapability {
    fn default() -> Self {
        Self::new(Arc::new(RuneNotificationBackend::new()))
    }
}

impl FyreNotificationsCapability {
    #[must_use]
    pub fn new(backend: Arc<dyn FyreNotificationBackend>) -> Self {
        Self { backend }
    }
}

impl FyreCapabilityProvider for FyreNotificationsCapability {
    fn capability_id(&self) -> &str {
        CAPABILITY_ID
    }

    fn supported_methods(&self) -> &[&str] {
        &["requestPermission", "post"]
    }

    fn invoke(&self, method: &str, payload_json: &str) -> Result<String, String> {
        match method {
            "requestPermission" => {
                let status = self.backend.request_permission()?;
                Ok(format!("{{\"status\":\"{}\"}}", status.as_str()))
            }
            "post" => {
                let parsed = JsonValue::parse(payload_json).unwrap_or(JsonValue::Null);
                let title = parsed
                    .get("title")
                    .and_then(JsonValue::as_str)
                    .filter(|t| !t.is_empty())
                    .ok_or_else(|| {
                        "notifications.post requires non-empty string 'title'".to_owned()
                    })?;
                let body = parsed.get("body").and_then(JsonValue::as_str).unwrap_or("");
                let req_id = parsed.get("id").and_then(JsonValue::as_str);
                match self.backend.post(req_id, title, body)? {
                    Some(id) => {
                        let mut out = String::from("{\"delivered\":true,\"id\":");
                        write_json_string(&mut out, &id);
                        out.push('}');
                        Ok(out)
                    }
                    None => Ok("{\"delivered\":false,\"error\":\"permission_denied\"}".to_owned()),
                }
            }
            other => Err(format!("Unsupported method '{other}' for {CAPABILITY_ID}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rune_backend_maps_permissions_and_respects_headless() {
        rune_notify::set_headless(true);
        assert_eq!(
            NotificationPermissionStatus::from_rune_permission(rune_notify::Permission::Allowed),
            NotificationPermissionStatus::Granted
        );
        assert_eq!(
            NotificationPermissionStatus::from_rune_permission(rune_notify::Permission::Denied),
            NotificationPermissionStatus::Denied
        );
        assert_eq!(
            NotificationPermissionStatus::from_rune_permission(
                rune_notify::Permission::NotDetermined
            ),
            NotificationPermissionStatus::Undetermined
        );
        let cap = FyreNotificationsCapability::default();
        assert_eq!(cap.capability_id(), "fyre.notifications");
        let perm = cap.invoke("requestPermission", "{}").expect("perm");
        let parsed = JsonValue::parse(&perm).expect("valid json");
        assert_eq!(parsed.get("status").and_then(JsonValue::as_str), Some("undetermined"));

        let post = cap.invoke("post", r#"{"title":"Fyre"}"#).expect("json");
        let post_val = JsonValue::parse(&post).expect("valid json");
        assert_eq!(post_val.get("delivered").and_then(JsonValue::as_bool), Some(false));
    }

    #[test]
    fn recording_backend_requests_permission_and_posts_string_id() {
        let backend = Arc::new(RecordingNotificationBackend::new(true));
        let cap = FyreNotificationsCapability::new(
            Arc::clone(&backend) as Arc<dyn FyreNotificationBackend>,
        );
        let perm = cap.invoke("requestPermission", "{}").expect("perm");
        let perm_val = JsonValue::parse(&perm).expect("valid json");
        assert_eq!(perm_val.get("status").and_then(JsonValue::as_str), Some("granted"));

        let res = cap
            .invoke("post", r#"{"title":"Fyre","body":"Build ready"}"#)
            .expect("post");
        let res_val = JsonValue::parse(&res).expect("valid json");
        assert_eq!(res_val.get("delivered").and_then(JsonValue::as_bool), Some(true));
        assert_eq!(res_val.get("id").and_then(JsonValue::as_str), Some("notif-1"));
        assert_eq!(backend.delivered().len(), 1);
    }

    #[test]
    fn notifications_post_requires_title() {
        let cap =
            FyreNotificationsCapability::new(Arc::new(RecordingNotificationBackend::new(true)));
        assert!(cap.invoke("post", r#"{"body":"No title"}"#).is_err());
    }

    #[test]
    fn tck_schemas_notifications_conformance() {
        rune_notify::set_headless(true);
        let Some(schemas_path) = std::env::var_os("FYRE_TCK_DIR")
            .map(|d| std::path::PathBuf::from(d).join("fixtures/capabilities/schemas.json"))
            .filter(|p| p.is_file())
            .or_else(|| {
                let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../fyre-tck/fixtures/capabilities/schemas.json");
                p.is_file().then_some(p)
            })
        else {
            return;
        };
        let raw = std::fs::read_to_string(&schemas_path).expect("read schemas.json");
        let json = JsonValue::parse(&raw).expect("parse schemas.json");
        let notif = json
            .get("capabilities")
            .and_then(|c| c.get(CAPABILITY_ID))
            .expect("fyre.notifications");
        let methods = notif.get("methods").unwrap();
        let allowed_statuses: Vec<&str> = methods
            .get("requestPermission")
            .and_then(|m| m.get("allowed_statuses"))
            .and_then(JsonValue::as_array)
            .unwrap()
            .iter()
            .filter_map(JsonValue::as_str)
            .collect();

        for cap in [
            FyreNotificationsCapability::default(),
            FyreNotificationsCapability::new(Arc::new(RecordingNotificationBackend::new(true))),
            FyreNotificationsCapability::new(Arc::new(RecordingNotificationBackend::new(false))),
        ] {
            let perm = JsonValue::parse(&cap.invoke("requestPermission", "{}").unwrap()).unwrap();
            let status = perm.get("status").and_then(JsonValue::as_str).expect("status");
            assert!(allowed_statuses.contains(&status), "unexpected status {status:?}");
        }

        let granted =
            FyreNotificationsCapability::new(Arc::new(RecordingNotificationBackend::new(true)));
        let post_json =
            JsonValue::parse(&granted.invoke("post", r#"{"title":"TCK","body":"ok"}"#).unwrap())
                .unwrap();
        assert_eq!(post_json.get("delivered").and_then(JsonValue::as_bool), Some(true));
        assert!(post_json.get("id").and_then(JsonValue::as_str).is_some());
    }
}
