//! The key held to talk, which the user can change.

use eframe::egui::{Event, InputState, Key, KeyboardShortcut, ModifierNames, Modifiers};

pub const DEFAULT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::NONE, Key::F9);

pub enum Capture {
    Set(KeyboardShortcut),
    Refused(&'static str),
    Cancelled,
}

pub fn label(k: KeyboardShortcut) -> String {
    match k.logical_key {
        Key::ControlRight => "Right Ctrl".into(),
        _ => k.format(&ModifierNames::NAMES, false),
    }
}

fn same(a: Modifiers, b: Modifiers) -> bool {
    (a.ctrl, a.alt, a.shift) == (b.ctrl, b.alt, b.shift)
}

/// True while the key is down. Once `held`, the modifiers may be let go first.
pub fn is_down(k: KeyboardShortcut, i: &InputState, held: bool) -> bool {
    let alone = k.logical_key == Key::ControlRight; // it is its own modifier
    i.focused && i.key_down(k.logical_key) && (held || alone || same(i.modifiers, k.modifiers))
}

/// Takes the talk key out of what the terminal is about to receive.
pub fn without(k: KeyboardShortcut, held: bool, mut events: Vec<Event>) -> Vec<Event> {
    let ours = |e: &Event| {
        matches!(e, Event::Key { key, modifiers, .. }
            if *key == k.logical_key && (held || same(*modifiers, k.modifiers)))
    };
    // Alt with a letter also arrives as text.
    let pressed = events
        .iter()
        .any(|e| ours(e) && matches!(e, Event::Key { pressed: true, .. }));
    events.retain(|e| !ours(e) && !(pressed && matches!(e, Event::Text(_))));
    events
}

/// Reads a new talk key from this frame's input, and keeps that input from
/// doing anything else.
pub fn capture(events: &mut Vec<Event>) -> Option<Capture> {
    let found = events.iter().find_map(|e| match e {
        Event::Key {
            key,
            pressed: true,
            repeat: false,
            modifiers,
            ..
        } => choose(*key, *modifiers),
        Event::Copy | Event::Cut | Event::Paste(_) | Event::PasteImage(_) => {
            Some(Capture::Refused("That is a copy or paste key"))
        }
        _ => None,
    });
    events.retain(|e| {
        !matches!(
            e,
            Event::Key { pressed: true, .. }
                | Event::Text(_)
                | Event::Copy
                | Event::Cut
                | Event::Paste(_)
                | Event::PasteImage(_)
        )
    });
    found
}

fn choose(key: Key, m: Modifiers) -> Option<Capture> {
    use Key::*;
    let modifiers = Modifiers {
        ctrl: m.ctrl,
        command: m.ctrl,
        alt: m.alt,
        shift: m.shift,
        mac_cmd: false,
    };
    let set = |m| Some(Capture::Set(KeyboardShortcut::new(m, key)));
    match key {
        Escape => Some(Capture::Cancelled),
        ControlRight => set(Modifiers::NONE),
        // Half of a combination: wait for the rest.
        ShiftLeft | ShiftRight | ControlLeft | AltLeft | AltRight | SuperLeft | SuperRight => None,
        F4 | Space if m.alt => Some(Capture::Refused("Windows uses that key")),
        _ if m.ctrl || m.alt || types_nothing(key) => set(modifiers),
        _ => Some(Capture::Refused(
            "You need that key to type. Add Ctrl or Alt.",
        )),
    }
}

fn types_nothing(key: Key) -> bool {
    use Key::*;
    let name = key.name().as_bytes();
    let function = matches!(name, [b'F', rest @ ..] if !rest.is_empty() && rest.iter().all(u8::is_ascii_digit));
    function
        || matches!(
            key,
            Insert | Delete | Home | End | PageUp | PageDown | Pause | ScrollLock | Menu
        )
        || matches!(
            key,
            MediaPlayPause | MediaTrackNext | MediaTrackPrevious | MediaStop
        )
        || matches!(
            key,
            BrowserBack | BrowserForward | LaunchMail | LaunchApp1 | LaunchApp2
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }
    fn pick(key: Key, m: Modifiers) -> String {
        match capture(&mut vec![press(key, m)]) {
            Some(Capture::Set(k)) => label(k),
            Some(Capture::Refused(_)) => "refused".into(),
            Some(Capture::Cancelled) => "cancelled".into(),
            None => "waiting".into(),
        }
    }

    #[test]
    fn choosing() {
        let ctrl_shift = Modifiers::CTRL | Modifiers::SHIFT;
        assert_eq!(pick(Key::F8, Modifiers::NONE), "F8");
        assert_eq!(pick(Key::F, Modifiers::NONE), "refused");
        assert_eq!(pick(Key::Space, Modifiers::NONE), "refused");
        assert_eq!(pick(Key::Enter, Modifiers::SHIFT), "refused");
        assert_eq!(pick(Key::F4, Modifiers::ALT), "refused");
        assert_eq!(pick(Key::Space, ctrl_shift), "Ctrl+Shift+Space");
        assert_eq!(pick(Key::ControlLeft, Modifiers::CTRL), "waiting");
        assert_eq!(pick(Key::ControlRight, Modifiers::CTRL), "Right Ctrl");
        assert_eq!(pick(Key::Escape, Modifiers::NONE), "cancelled");
    }
    #[test]
    fn terminal_never_sees_the_talk_key() {
        let k = KeyboardShortcut::new(Modifiers::ALT, Key::T);
        let events = vec![press(Key::T, Modifiers::ALT), Event::Text("t".into())];
        assert!(without(k, false, events).is_empty());
        let typed = vec![press(Key::T, Modifiers::NONE), Event::Text("t".into())];
        assert_eq!(without(k, false, typed.clone()), typed);
    }
}
