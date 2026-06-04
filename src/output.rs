use anyhow::Result;

use crate::input::VirtualMouse;

pub trait PointerOutput {
    fn move_cursor(&mut self, dx: i32, dy: i32) -> Result<()>;
    fn left_button(&mut self, pressed: bool) -> Result<()>;
    fn right_button(&mut self, pressed: bool) -> Result<()>;
    fn middle_button(&mut self, pressed: bool) -> Result<()>;
    fn scroll(&mut self, delta: i32) -> Result<()>;
}

pub struct UinputPointerOutput {
    mouse: VirtualMouse,
}

pub struct NoopPointerOutput;

pub enum PointerOutputDevice {
    Uinput(UinputPointerOutput),
    Noop(NoopPointerOutput),
}

impl UinputPointerOutput {
    pub fn new() -> Result<Self> {
        Ok(Self {
            mouse: VirtualMouse::new()?,
        })
    }
}

impl PointerOutputDevice {
    pub fn new(enabled: bool) -> Result<Self> {
        if enabled {
            Ok(Self::Uinput(UinputPointerOutput::new()?))
        } else {
            Ok(Self::Noop(NoopPointerOutput))
        }
    }
}

impl PointerOutput for UinputPointerOutput {
    fn move_cursor(&mut self, dx: i32, dy: i32) -> Result<()> {
        self.mouse.move_cursor(dx, dy)
    }

    fn left_button(&mut self, pressed: bool) -> Result<()> {
        self.mouse.left_button(pressed)
    }

    fn right_button(&mut self, pressed: bool) -> Result<()> {
        self.mouse.right_button(pressed)
    }

    fn middle_button(&mut self, pressed: bool) -> Result<()> {
        self.mouse.middle_button(pressed)
    }

    fn scroll(&mut self, delta: i32) -> Result<()> {
        self.mouse.scroll(delta)
    }
}

impl PointerOutput for NoopPointerOutput {
    fn move_cursor(&mut self, _dx: i32, _dy: i32) -> Result<()> {
        Ok(())
    }

    fn left_button(&mut self, _pressed: bool) -> Result<()> {
        Ok(())
    }

    fn right_button(&mut self, _pressed: bool) -> Result<()> {
        Ok(())
    }

    fn middle_button(&mut self, _pressed: bool) -> Result<()> {
        Ok(())
    }

    fn scroll(&mut self, _delta: i32) -> Result<()> {
        Ok(())
    }
}

impl PointerOutput for PointerOutputDevice {
    fn move_cursor(&mut self, dx: i32, dy: i32) -> Result<()> {
        match self {
            PointerOutputDevice::Uinput(output) => output.move_cursor(dx, dy),
            PointerOutputDevice::Noop(output) => output.move_cursor(dx, dy),
        }
    }

    fn left_button(&mut self, pressed: bool) -> Result<()> {
        match self {
            PointerOutputDevice::Uinput(output) => output.left_button(pressed),
            PointerOutputDevice::Noop(output) => output.left_button(pressed),
        }
    }

    fn right_button(&mut self, pressed: bool) -> Result<()> {
        match self {
            PointerOutputDevice::Uinput(output) => output.right_button(pressed),
            PointerOutputDevice::Noop(output) => output.right_button(pressed),
        }
    }

    fn middle_button(&mut self, pressed: bool) -> Result<()> {
        match self {
            PointerOutputDevice::Uinput(output) => output.middle_button(pressed),
            PointerOutputDevice::Noop(output) => output.middle_button(pressed),
        }
    }

    fn scroll(&mut self, delta: i32) -> Result<()> {
        match self {
            PointerOutputDevice::Uinput(output) => output.scroll(delta),
            PointerOutputDevice::Noop(output) => output.scroll(delta),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct RecordingOutput {
        events: Vec<String>,
    }

    impl PointerOutput for RecordingOutput {
        fn move_cursor(&mut self, dx: i32, dy: i32) -> Result<()> {
            self.events.push(format!("move:{dx}:{dy}"));
            Ok(())
        }

        fn left_button(&mut self, pressed: bool) -> Result<()> {
            self.events.push(format!("left:{pressed}"));
            Ok(())
        }

        fn right_button(&mut self, pressed: bool) -> Result<()> {
            self.events.push(format!("right:{pressed}"));
            Ok(())
        }

        fn middle_button(&mut self, pressed: bool) -> Result<()> {
            self.events.push(format!("middle:{pressed}"));
            Ok(())
        }

        fn scroll(&mut self, delta: i32) -> Result<()> {
            self.events.push(format!("scroll:{delta}"));
            Ok(())
        }
    }

    #[test]
    fn trait_supports_pointer_actions_without_uinput() {
        let mut out = RecordingOutput { events: Vec::new() };
        out.move_cursor(1, -2).unwrap();
        out.left_button(true).unwrap();
        out.scroll(3).unwrap();

        assert_eq!(out.events, vec!["move:1:-2", "left:true", "scroll:3"]);
    }

    #[test]
    fn disabled_pointer_output_is_noop() {
        let mut out = PointerOutputDevice::new(false).unwrap();
        out.move_cursor(1, -2).unwrap();
        out.left_button(true).unwrap();
        out.right_button(false).unwrap();
        out.middle_button(false).unwrap();
        out.scroll(3).unwrap();
    }
}
