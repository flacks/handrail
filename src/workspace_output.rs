//! COSMIC workspace commands emitted by a dedicated virtual keyboard.

use anyhow::{Context, Result};
use evdev::{
    AttributeSet, EventType, InputEvent, Key,
    uinput::{VirtualDevice, VirtualDeviceBuilder},
};
use std::io;

use crate::gestures::WorkspaceAction;

pub struct WorkspaceOutput {
    keyboard: Option<VirtualDevice>,
    keys: ShortcutKeys,
}

impl WorkspaceOutput {
    pub fn new(live: bool) -> Result<Self> {
        let keyboard = if live {
            Some(
                VirtualDeviceBuilder::new()
                    .context("opening /dev/uinput for workspace shortcuts")?
                    .name("handrail workspace keyboard")
                    .with_keys(&keyboard_keys())
                    .context("setting workspace keyboard capabilities")?
                    .build()
                    .context("creating workspace keyboard")?,
            )
        } else {
            None
        };
        Ok(Self {
            keyboard,
            keys: ShortcutKeys::default(),
        })
    }

    /// Preview is silent. Live success confirms kernel delivery only.
    pub fn send(&mut self, action: WorkspaceAction) -> Result<()> {
        if let Some(device) = &mut self.keyboard {
            self.keys.send(action, |events| device.emit(events))?;
        }
        Ok(())
    }

    pub fn release_all(&mut self) -> Result<()> {
        if let Some(device) = &mut self.keyboard {
            self.keys.release_all(|events| device.emit(events))?;
        }
        Ok(())
    }
}

impl Drop for WorkspaceOutput {
    fn drop(&mut self) {
        let _ = self.release_all();
    }
}

#[derive(Default)]
struct ShortcutKeys {
    releases: Vec<InputEvent>,
}

impl ShortcutKeys {
    fn send(
        &mut self,
        action: WorkspaceAction,
        mut emit: impl FnMut(&[InputEvent]) -> io::Result<()>,
    ) -> Result<()> {
        use WorkspaceAction::*;
        self.release_all(&mut emit)?;
        let (arrow, carry) = match action {
            Previous => (Key::KEY_LEFT, false),
            Next => (Key::KEY_RIGHT, false),
            MovePrevious => (Key::KEY_LEFT, true),
            MoveNext => (Key::KEY_RIGHT, true),
        };
        // Keep Ctrl outside Super to avoid COSMIC's standalone Super shortcut.
        let down = |key: Key| InputEvent::new(EventType::KEY, key.code(), 1);
        let mut presses = vec![down(Key::KEY_LEFTCTRL), down(Key::KEY_LEFTMETA)];
        if carry {
            presses.push(down(Key::KEY_LEFTSHIFT));
        }
        presses.push(down(arrow));
        self.releases.extend(
            presses
                .iter()
                .rev()
                .map(|ev| InputEvent::new(EventType::KEY, ev.code(), 0)),
        );
        // VirtualDevice::emit terminates each batch with SYN_REPORT. An error
        // can mean the key downs succeeded but the final sync failed.
        let pressed = emit(&presses).context("pressing workspace shortcut");
        self.release_all(emit)?;
        pressed
    }

    fn release_all(&mut self, mut emit: impl FnMut(&[InputEvent]) -> io::Result<()>) -> Result<()> {
        if !self.releases.is_empty() {
            let released = emit(&self.releases);
            if released.is_err() {
                // Never replay the press. Retry the idempotent key ups immediately.
                emit(&self.releases).context("workspace shortcut release failed twice")?;
            }
            self.releases.clear();
            released.context("workspace shortcut release required a retry")?;
        }
        Ok(())
    }
}

fn keyboard_keys() -> AttributeSet<Key> {
    let mut keys = AttributeSet::new();
    // systemd-udev's input_id requires bits 1..=31 (including Ctrl) for ID_INPUT_KEYBOARD.
    for code in 1..=31 {
        keys.insert(Key::new(code));
    }
    for key in [
        Key::KEY_LEFTMETA,
        Key::KEY_LEFTSHIFT,
        Key::KEY_LEFT,
        Key::KEY_RIGHT,
    ] {
        keys.insert(key);
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_never_creates_a_keyboard() {
        let mut output = WorkspaceOutput::new(false).unwrap();
        assert!(output.keyboard.is_none());
        output.send(WorkspaceAction::MoveNext).unwrap();
        output.release_all().unwrap();
        assert!(output.keyboard.is_none());
    }

    #[test]
    fn advertises_udev_keyboard_mask_and_workspace_keys() {
        let keys = keyboard_keys();
        for code in 1..=31 {
            assert!(keys.contains(Key::new(code)), "missing keyboard bit {code}");
        }
        for key in [
            Key::KEY_LEFTCTRL,
            Key::KEY_LEFTMETA,
            Key::KEY_LEFTSHIFT,
            Key::KEY_LEFT,
            Key::KEY_RIGHT,
        ] {
            assert!(keys.contains(key));
        }
        assert_eq!(keys.iter().count(), 35);
    }

    #[test]
    fn each_command_emits_one_chord_then_reverse_releases() {
        use WorkspaceAction::*;
        let ctrl = Key::KEY_LEFTCTRL;
        let meta = Key::KEY_LEFTMETA;
        let shift = Key::KEY_LEFTSHIFT;
        let left = Key::KEY_LEFT;
        let right = Key::KEY_RIGHT;
        let mut keys = ShortcutKeys::default();
        for (action, chord) in [
            (Previous, vec![ctrl, meta, left]),
            (Next, vec![ctrl, meta, right]),
            (MovePrevious, vec![ctrl, meta, shift, left]),
            (MoveNext, vec![ctrl, meta, shift, right]),
        ] {
            let mut frames = Vec::new();
            keys.send(action, |events| {
                frames.push(
                    events
                        .iter()
                        .map(|ev| {
                            assert_eq!(ev.event_type(), EventType::KEY);
                            (Key::new(ev.code()), ev.value())
                        })
                        .collect::<Vec<_>>(),
                );
                Ok(())
            })
            .unwrap();
            let down = chord.iter().map(|&k| (k, 1)).collect::<Vec<_>>();
            let up = chord.iter().rev().map(|&k| (k, 0)).collect::<Vec<_>>();
            assert_eq!(frames, [down, up], "{action:?}");
            keys.release_all(|_| panic!("duplicate release")).unwrap();
        }
    }

    #[test]
    fn failed_press_still_releases_the_entire_chord() {
        let mut keys = ShortcutKeys::default();
        let mut ups = Vec::new();
        let result = keys.send(WorkspaceAction::MoveNext, |events| {
            if events[0].value() == 1 {
                return Err(io::Error::other("partial write"));
            }
            ups.extend(events.iter().map(|event| Key::new(event.code())));
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(
            ups,
            [
                Key::KEY_RIGHT,
                Key::KEY_LEFTSHIFT,
                Key::KEY_LEFTMETA,
                Key::KEY_LEFTCTRL
            ]
        );
        keys.release_all(|_| panic!("duplicate release")).unwrap();
    }

    #[test]
    fn failed_release_retries_only_key_ups_before_returning_error() {
        let mut keys = ShortcutKeys::default();
        let mut frames = Vec::new();
        let result = keys.send(WorkspaceAction::Previous, |events| {
            frames.push(
                events
                    .iter()
                    .map(|ev| (ev.code(), ev.value()))
                    .collect::<Vec<_>>(),
            );
            if frames.len() == 2 {
                return Err(io::Error::other("lost sync"));
            }
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(frames.len(), 3);
        assert_eq!(frames[1], frames[2]);
        assert!(frames[2].iter().all(|(_, value)| *value == 0));
        keys.release_all(|_| panic!("duplicate release")).unwrap();
    }

    #[test]
    fn unresolved_release_blocks_further_presses() {
        let mut keys = ShortcutKeys::default();
        let result = keys.send(WorkspaceAction::Next, |_| Err(io::Error::other("offline")));
        assert!(result.is_err());
        let result = keys.send(WorkspaceAction::Previous, |events| {
            assert!(events.iter().all(|ev| ev.value() == 0));
            Err(io::Error::other("offline"))
        });
        assert!(result.is_err());
        let mut count = 0;
        keys.release_all(|events| {
            count += events.len();
            Ok(())
        })
        .unwrap();
        assert_eq!(count, 3);
    }
}
