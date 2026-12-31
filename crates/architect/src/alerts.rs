//! Notices when an agent finishes or needs the user, and tells Windows.

use std::collections::HashMap;
use std::sync::Mutex;

use windows::core::HSTRING;
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows_sys::Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use crate::registry::{Key, Sessions};
use crate::session::lock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    /// A question or permission prompt opened.
    NeedsYou,
    Finished,
    Started,
}
impl Change {
    /// Its type as an event in the API.
    pub fn name(self) -> &'static str {
        match self {
            Self::NeedsYou => "needs_you",
            Self::Finished => "finished",
            Self::Started => "started",
        }
    }
}

#[derive(PartialEq)]
struct Seen {
    started: u64,
    status: String,
    /// When the last prompt that is dealt with was sent.
    done: u64,
}

/// Compares the sessions with how they were the last time.
pub struct Watcher {
    /// Ones that are gone are kept, as a list can fail to load for a moment.
    last: HashMap<Key, Seen>,
    /// Sessions from before this were there already.
    since: u64,
}
impl Watcher {
    pub fn new(since: u64) -> Self {
        Self {
            last: HashMap::new(),
            since,
        }
    }

    pub fn update(&mut self, sessions: &Sessions) -> Vec<(Key, Change)> {
        let mut changes = Vec::new();
        for (key, info) in sessions {
            let before = self.last.get(key);
            let before = before.filter(|b| b.started == info.started_at);
            let status = info.status.clone().unwrap_or_default();
            let is_done = status == "idle" && info.status_updated_at >= info.prompted_at;
            let now = Seen {
                started: info.started_at,
                status,
                done: match before {
                    Some(b) if !is_done => b.done,
                    _ => info.prompted_at,
                },
            };
            if before == Some(&now) {
                continue;
            }
            let was = before.map(|b| b.status.as_str());
            if was.is_none() && now.started >= self.since {
                changes.push((*key, Change::Started));
            }
            let is_new = was.is_none() && now.started < self.since;
            // Too short to be seen at work.
            let quick = was == Some("idle") && before.is_some_and(|b| b.done < now.done);
            match now.status.as_str() {
                "waiting" if !is_new => changes.push((*key, Change::NeedsYou)),
                "idle" | "error" if matches!(was, Some("busy" | "waiting")) => {
                    changes.push((*key, Change::Finished))
                }
                "idle" if quick => changes.push((*key, Change::Finished)),
                _ => {}
            }
            self.last.insert(*key, now);
        }
        changes
    }
}

/// Whether the user is in one of this program's windows.
pub fn in_front() -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
    pid == std::process::id()
}

const APP: &str = "TheArchitect";

/// Shows a Windows notification. `clicked` runs if the user clicks it. Takes a
/// moment the first time, so call it off the UI thread.
pub fn notify(
    title: &str,
    text: &str,
    clicked: impl Fn() + Send + 'static,
) -> windows::core::Result<()> {
    /// Clicks only arrive while the notification is kept.
    static SHOWN: Mutex<Vec<ToastNotification>> = Mutex::new(Vec::new());
    register();
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
        escape(title),
        escape(text)
    )))?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    toast.Activated(&TypedEventHandler::new(move |_, _| {
        clicked();
        Ok(())
    }))?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP))?.Show(&toast)?;
    let mut shown = lock(&SHOWN);
    shown.push(toast);
    if shown.len() > 20 {
        shown.remove(0);
    }
    Ok(())
}

/// Windows only shows notifications of programs it knows by name.
fn register() {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide(&format!(r"Software\Classes\AppUserModelId\{APP}"));
    let (field, name) = (wide("DisplayName"), wide("The Architect"));
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            field.as_ptr(),
            REG_SZ,
            name.as_ptr().cast(),
            (name.len() * 2) as u32,
        );
    }
}

fn escape(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(200)
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            c => c.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Info;

    #[test]
    fn notices_what_matters() {
        let mut watcher = Watcher::new(100);
        let mut see = |started_at, status: &str| {
            let info = Info {
                started_at,
                status: Some(status.into()),
                ..Default::default()
            };
            let changes = watcher.update(&[(Key::Claude(1), info)].into());
            changes.into_iter().map(|(_, c)| c).collect::<Vec<_>>()
        };
        // It was there before, so none of this is news.
        assert_eq!(see(50, "waiting"), []);
        assert_eq!(see(50, "busy"), []);
        assert_eq!(see(50, "idle"), [Change::Finished]);
        assert_eq!(see(50, "idle"), []);
        // The same process id, but another process.
        assert_eq!(see(150, "idle"), [Change::Started]);
        assert_eq!(see(150, "busy"), []);
        assert_eq!(see(150, "waiting"), [Change::NeedsYou]);
        assert_eq!(see(150, "waiting"), []);
        assert_eq!(see(150, "busy"), []);
        assert_eq!(see(150, "error"), [Change::Finished]);
    }

    #[test]
    fn notices_short_answers() {
        let mut watcher = Watcher::new(100);
        let mut see = |status: &str, prompted_at, status_updated_at| {
            let info = Info {
                status: Some(status.into()),
                prompted_at,
                status_updated_at,
                ..Default::default()
            };
            watcher.update(&[(Key::Claude(1), info)].into()).len()
        };
        assert_eq!(see("idle", 0, 10), 0);
        assert_eq!(see("idle", 20, 21), 1);
        assert_eq!(see("idle", 20, 21), 0);
        // Sent, but not started on yet. It counts once.
        assert_eq!(see("idle", 30, 21), 0);
        assert_eq!(see("busy", 30, 31), 0);
        assert_eq!(see("idle", 30, 32), 1);
        assert_eq!(see("idle", 30, 32), 0);
    }

    #[test]
    fn text_cannot_break_the_notification() {
        assert_eq!(escape("a <b> & \nc"), "a &lt;b&gt; &amp; c");
    }

    /// Shows one, so only by hand.
    #[test]
    #[ignore]
    fn shows_a_notification() {
        notify("Claude needs you", "This is a test", || {}).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}
