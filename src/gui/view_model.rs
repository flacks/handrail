use crate::config::OperatingMode;
use crate::gui::state::GuiState;
use crate::spatial::{DeviceKind, DeviceState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverviewViewModel {
    pub headline: String,
    pub guidance: String,
    pub mode: String,
    pub devices: Vec<DeviceViewModel>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceViewModel {
    pub name: String,
    pub status: String,
    pub detail: String,
}

impl From<&GuiState> for OverviewViewModel {
    fn from(state: &GuiState) -> Self {
        let devices: Vec<_> = state
            .devices
            .iter()
            .map(|device| DeviceViewModel {
                name: match device.kind {
                    DeviceKind::Myo => "Myo",
                    DeviceKind::Leap => "Leap",
                }
                .into(),
                status: device_state_label(device.state).into(),
                detail: device.message.clone(),
            })
            .collect();

        let (headline, guidance) = if state.mode == OperatingMode::Disabled {
            (
                "Pointer output is disabled",
                "Choose Mouse mode when you are ready to move the pointer.",
            )
        } else if devices_streaming(state, DeviceKind::Myo)
            && devices_streaming(state, DeviceKind::Leap)
        {
            (
                "Ready for spatial input",
                "Myo and Leap are streaming in Mouse mode.",
            )
        } else {
            (
                "Waiting for input devices",
                "Keep this window open while Handrail connects to Myo and Leap.",
            )
        };

        Self {
            headline: headline.into(),
            guidance: guidance.into(),
            mode: match state.mode {
                OperatingMode::Disabled => "Disabled",
                OperatingMode::Mouse => "Mouse",
            }
            .into(),
            devices,
        }
    }
}

fn devices_streaming(state: &GuiState, kind: DeviceKind) -> bool {
    state
        .devices
        .iter()
        .any(|device| device.kind == kind && device.state == DeviceState::Streaming)
}

fn device_state_label(state: DeviceState) -> &'static str {
    match state {
        DeviceState::Disabled => "Disabled",
        DeviceState::Disconnected => "Disconnected",
        DeviceState::Connecting => "Connecting",
        DeviceState::Hunting => "Searching",
        DeviceState::Connected => "Connected",
        DeviceState::Streaming => "Streaming",
        DeviceState::Paused => "Paused",
        DeviceState::Error => "Error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::OperatingMode;
    use crate::gui::state::GuiState;
    use crate::spatial::{DeviceKind, DeviceState, DeviceStatus};

    fn device(kind: DeviceKind, state: DeviceState, message: &str) -> DeviceStatus {
        DeviceStatus {
            kind,
            state,
            label: match kind {
                DeviceKind::Myo => "Myo armband",
                DeviceKind::Leap => "Leap Motion Controller",
            }
            .into(),
            message: message.into(),
            battery: None,
            quality: None,
        }
    }

    #[test]
    fn overview_prioritizes_readiness_over_raw_telemetry() {
        let mut state = GuiState::new();
        state.mode = OperatingMode::Mouse;
        state.status = "connected (streaming)".into();
        state.devices = vec![
            device(
                DeviceKind::Myo,
                DeviceState::Streaming,
                "pose stream active",
            ),
            device(DeviceKind::Leap, DeviceState::Streaming, "hand present"),
        ];

        let overview = OverviewViewModel::from(&state);

        assert_eq!(overview.headline, "Ready for spatial input");
        assert_eq!(
            overview.guidance,
            "Myo and Leap are streaming in Mouse mode."
        );
        assert_eq!(overview.mode, "Mouse");
        assert_eq!(overview.devices.len(), 2);
        assert_eq!(overview.devices[0].name, "Myo");
        assert_eq!(overview.devices[0].status, "Streaming");
        assert_eq!(overview.devices[1].detail, "hand present");
    }

    #[test]
    fn overview_explains_the_next_action_when_mouse_mode_is_disabled() {
        let mut state = GuiState::new();
        state.devices = vec![device(
            DeviceKind::Leap,
            DeviceState::Streaming,
            "hand present",
        )];

        let overview = OverviewViewModel::from(&state);

        assert_eq!(overview.headline, "Pointer output is disabled");
        assert_eq!(
            overview.guidance,
            "Choose Mouse mode when you are ready to move the pointer."
        );
    }
}
