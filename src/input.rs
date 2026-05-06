/// Virtual mouse device using Linux uinput via the evdev crate.
///
/// Creates a relative mouse device at /dev/input/eventN that the compositor
/// (Wayland / X11) picks up via libinput as a normal mouse.
///
/// Requirements:
///   - `hardware.uinput.enable = true` in NixOS config
///   - User must be in the `uinput` group
///   - /dev/uinput must be accessible (udev rule sets MODE="0660", GROUP="uinput")
use anyhow::{Context, Result};
use evdev::{
    AttributeSet, InputEvent, Key, RelativeAxisType,
    uinput::{VirtualDevice, VirtualDeviceBuilder},
};
use tracing::{debug, info};

pub struct VirtualMouse {
    device: VirtualDevice,
}

impl VirtualMouse {
    /// Create a new virtual relative mouse device.
    pub fn new() -> Result<Self> {
        let mut keys = AttributeSet::<Key>::new();
        keys.insert(Key::BTN_LEFT);
        keys.insert(Key::BTN_RIGHT);
        keys.insert(Key::BTN_MIDDLE);

        let mut rel_axes = AttributeSet::<RelativeAxisType>::new();
        rel_axes.insert(RelativeAxisType::REL_X);
        rel_axes.insert(RelativeAxisType::REL_Y);
        rel_axes.insert(RelativeAxisType::REL_WHEEL);
        rel_axes.insert(RelativeAxisType::REL_WHEEL_HI_RES);

        let device = VirtualDeviceBuilder::new()
            .context("Failed to create VirtualDeviceBuilder — is /dev/uinput accessible? (check uinput group membership)")?
            .name("myo-mouse")
            .with_keys(&keys)
            .context("Failed to set button capabilities")?
            .with_relative_axes(&rel_axes)
            .context("Failed to set relative axis capabilities")?
            .build()
            .context("Failed to build virtual device")?;

        info!("Virtual mouse created successfully");

        Ok(Self { device })
    }

    /// Move the cursor by (dx, dy) pixels. Zero values are not emitted.
    pub fn move_cursor(&mut self, dx: i32, dy: i32) -> Result<()> {
        if dx == 0 && dy == 0 {
            return Ok(());
        }
        debug!("cursor move: dx={dx} dy={dy}");

        let mut events = Vec::with_capacity(3);
        if dx != 0 {
            events.push(InputEvent::new(
                evdev::EventType::RELATIVE,
                RelativeAxisType::REL_X.0,
                dx,
            ));
        }
        if dy != 0 {
            events.push(InputEvent::new(
                evdev::EventType::RELATIVE,
                RelativeAxisType::REL_Y.0,
                dy,
            ));
        }

        self.device
            .emit(&events)
            .context("Failed to emit cursor move events")
    }

    /// Press or release the left mouse button.
    pub fn left_button(&mut self, pressed: bool) -> Result<()> {
        debug!("LMB: {}", if pressed { "press" } else { "release" });
        self.emit_key(Key::BTN_LEFT, pressed)
    }

    /// Press or release the right mouse button.
    pub fn right_button(&mut self, pressed: bool) -> Result<()> {
        debug!("RMB: {}", if pressed { "press" } else { "release" });
        self.emit_key(Key::BTN_RIGHT, pressed)
    }

    /// Press or release the middle mouse button.
    pub fn middle_button(&mut self, pressed: bool) -> Result<()> {
        debug!("MMB: {}", if pressed { "press" } else { "release" });
        self.emit_key(Key::BTN_MIDDLE, pressed)
    }

    /// Emit a scroll wheel event. Positive = up, negative = down.
    /// Uses both REL_WHEEL and REL_WHEEL_HI_RES for smooth scrolling in Wayland.
    pub fn scroll(&mut self, delta: i32) -> Result<()> {
        debug!("scroll: {delta}");
        let hi_res = delta * 120; // Hi-res wheel unit = 1/120 of a notch
        self.device
            .emit(&[
                InputEvent::new(
                    evdev::EventType::RELATIVE,
                    RelativeAxisType::REL_WHEEL.0,
                    delta,
                ),
                InputEvent::new(
                    evdev::EventType::RELATIVE,
                    RelativeAxisType::REL_WHEEL_HI_RES.0,
                    hi_res,
                ),
            ])
            .context("Failed to emit scroll events")
    }

    fn emit_key(&mut self, key: Key, pressed: bool) -> Result<()> {
        self.device
            .emit(&[InputEvent::new(
                evdev::EventType::KEY,
                key.code(),
                if pressed { 1 } else { 0 },
            )])
            .context("Failed to emit key event")
    }
}
