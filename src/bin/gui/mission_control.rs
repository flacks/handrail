use super::{App, LeapPreviewImages, Message};
use handrail::config::{OperatingMode, PointingMode, PoseAction};
use handrail::spatial::{DeviceKind, DeviceState, LeapPrimitiveTelemetry};
use iced::widget::image::FilterMethod;
use iced::widget::{
    button, checkbox, column, container, image, pick_list, responsive, row, scrollable, slider,
    text, text_input,
};
use iced::{Color, ContentFit, Element, Length, Size};

const PANEL_GAP: u32 = 12;
const SHELL_PAD: u16 = 12;
const PANEL_PAD: u16 = 14;
const CONTENT_MAX_WIDTH: f32 = 1180.0;
const CARD_MIN_HEIGHT: f32 = 188.0;
const PREVIEW_HEIGHT: f32 = 132.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeckLayout {
    Portrait,
    Landscape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ControlBandLayout {
    Wide,
    Compact,
    Narrow,
}

pub fn view(app: &App) -> Element<'_, Message> {
    responsive(move |size| instrument_deck(app, size)).into()
}

fn instrument_deck(app: &App, size: Size) -> Element<'_, Message> {
    let layout = deck_layout_for(size);
    let control_layout = control_band_layout_for(size);
    let deck: Element<'_, Message> = match layout {
        DeckLayout::Portrait => column![
            raw_stereo_card(app),
            detector_card(app),
            myo_output_card(app),
            explanation_panel(app),
        ]
        .spacing(PANEL_GAP)
        .width(Length::Fill)
        .into(),
        DeckLayout::Landscape => row![
            column![raw_stereo_card(app), detector_card(app)]
                .spacing(PANEL_GAP)
                .width(Length::FillPortion(2)),
            myo_output_card(app),
            explanation_panel(app),
        ]
        .spacing(PANEL_GAP)
        .width(Length::Fill)
        .into(),
    };

    let scroll_content = column![
        control_band(app, control_layout),
        deck,
        pointer_feel_card(app),
        gesture_settings_card(app),
        scenario_strip(app),
    ]
    .spacing(PANEL_GAP)
    .width(Length::Fill);

    let content_width = content_max_width_for(size)
        .map(Length::Fixed)
        .unwrap_or(Length::Fill);

    container(scrollable(container(scroll_content).width(content_width)).height(Length::Fill))
        .padding(SHELL_PAD)
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .into()
}

fn content_max_width_for(size: Size) -> Option<f32> {
    if size.width >= CONTENT_MAX_WIDTH + (SHELL_PAD as f32 * 2.0) {
        Some(CONTENT_MAX_WIDTH)
    } else {
        None
    }
}

fn deck_layout_for(size: Size) -> DeckLayout {
    if size.width < 860.0 || size.height > size.width * 1.15 {
        DeckLayout::Portrait
    } else {
        DeckLayout::Landscape
    }
}

fn control_band_layout_for(size: Size) -> ControlBandLayout {
    if size.width < 560.0 {
        ControlBandLayout::Narrow
    } else if size.width < 1120.0 {
        ControlBandLayout::Compact
    } else {
        ControlBandLayout::Wide
    }
}

fn fixed_percent(value: Option<f32>) -> String {
    value
        .map(|v| format!("{:>4.0}%", v.clamp(0.0, 1.0) * 100.0))
        .unwrap_or_else(|| " ---%".into())
}

fn source_enabled(app: &App, kind: DeviceKind) -> bool {
    app.devices
        .iter()
        .find(|device| device.kind == kind)
        .map(|device| device.state != DeviceState::Disabled)
        .unwrap_or(true)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StatusSummary {
    title: &'static str,
    primary: String,
    secondary: String,
}

fn ipc_summary(status: &str, battery: Option<u8>) -> StatusSummary {
    StatusSummary {
        title: "IPC",
        primary: status.to_string(),
        secondary: battery
            .map(|level| format!("battery {level}%"))
            .unwrap_or_else(|| "battery unknown".into()),
    }
}

fn device_summary(devices: &[handrail::spatial::DeviceStatus], kind: DeviceKind) -> StatusSummary {
    let title = match kind {
        DeviceKind::Myo => "Myo",
        DeviceKind::Leap => "Leap",
    };
    match devices.iter().find(|device| device.kind == kind) {
        Some(device) => StatusSummary {
            title,
            primary: device.state.as_str().to_string(),
            secondary: device.message.clone(),
        },
        None => StatusSummary {
            title,
            primary: "waiting".into(),
            secondary: "snapshot pending".into(),
        },
    }
}

fn status_card(summary: StatusSummary) -> Element<'static, Message> {
    container(
        column![
            section_label(summary.title),
            text(summary.primary)
                .size(13)
                .width(Length::Fill)
                .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
            text(summary.secondary)
                .size(12)
                .width(Length::Fill)
                .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                .color(Color::from_rgb(0.70, 0.78, 0.80)),
        ]
        .spacing(4),
    )
    .padding(10)
    .width(Length::Fill)
    .into()
}

fn mode_buttons(layout: ControlBandLayout) -> Element<'static, Message> {
    let disabled = button(text("Disabled")).on_press(Message::SetMode(OperatingMode::Disabled));
    let mouse = button(text("Mouse")).on_press(Message::SetMode(OperatingMode::Mouse));

    match layout {
        ControlBandLayout::Narrow => {
            column![disabled.width(Length::Fill), mouse.width(Length::Fill),]
                .spacing(8)
                .into()
        }
        ControlBandLayout::Compact | ControlBandLayout::Wide => row![
            disabled.width(Length::Fixed(96.0)),
            mouse.width(Length::Fixed(76.0)),
        ]
        .spacing(8)
        .into(),
    }
}

fn source_buttons(app: &App, layout: ControlBandLayout) -> Element<'_, Message> {
    let myo_enabled = source_enabled(app, DeviceKind::Myo);
    let leap_enabled = source_enabled(app, DeviceKind::Leap);
    let myo = button(text(if myo_enabled { "Myo Off" } else { "Myo On" }))
        .on_press(Message::ToggleSource(DeviceKind::Myo, !myo_enabled));
    let leap = button(text(if leap_enabled { "Leap Off" } else { "Leap On" }))
        .on_press(Message::ToggleSource(DeviceKind::Leap, !leap_enabled));

    match layout {
        ControlBandLayout::Narrow => column![myo.width(Length::Fill), leap.width(Length::Fill),]
            .spacing(8)
            .into(),
        ControlBandLayout::Compact | ControlBandLayout::Wide => row![
            myo.width(Length::Fixed(96.0)),
            leap.width(Length::Fixed(104.0)),
        ]
        .spacing(8)
        .into(),
    }
}

fn action_buttons(layout: ControlBandLayout) -> Element<'static, Message> {
    let recenter = button(text("Recenter")).on_press(Message::Recenter);
    let calibrate = button(text("Calibrate")).on_press(Message::StartCalibration);

    match layout {
        ControlBandLayout::Narrow => {
            column![recenter.width(Length::Fill), calibrate.width(Length::Fill),]
                .spacing(8)
                .into()
        }
        ControlBandLayout::Compact | ControlBandLayout::Wide => row![
            recenter.width(Length::Fixed(104.0)),
            calibrate.width(Length::Fixed(112.0)),
        ]
        .spacing(8)
        .into(),
    }
}

fn control_band(app: &App, layout: ControlBandLayout) -> Element<'_, Message> {
    let mode_color = mode_color(app.mode);

    let identity = column![
        text("HANDRAIL")
            .size(13)
            .color(Color::from_rgb(0.52, 0.72, 0.78)),
        text("Mission Control")
            .size(28)
            .color(Color::from_rgb(0.88, 0.96, 0.94)),
        text(format!("MODE {:>8}", app.mode.as_str().to_uppercase()))
            .size(16)
            .color(mode_color),
    ]
    .spacing(4)
    .width(match layout {
        ControlBandLayout::Narrow => Length::Fill,
        ControlBandLayout::Compact => Length::Fixed(188.0),
        ControlBandLayout::Wide => Length::Fixed(220.0),
    });

    let ipc = status_card(ipc_summary(&app.status, app.battery));
    let myo = status_card(device_summary(&app.devices, DeviceKind::Myo));
    let leap = status_card(device_summary(&app.devices, DeviceKind::Leap));

    let status_group: Element<'_, Message> = match layout {
        ControlBandLayout::Wide => row![ipc, myo, leap].spacing(8).width(Length::Fill).into(),
        ControlBandLayout::Compact | ControlBandLayout::Narrow => column![ipc, myo, leap]
            .spacing(8)
            .width(Length::Fill)
            .into(),
    };

    let controls = column![
        text("Controls")
            .size(13)
            .color(Color::from_rgb(0.66, 0.82, 0.84)),
        mode_buttons(layout),
        source_buttons(app, layout),
        action_buttons(layout),
    ]
    .spacing(8)
    .width(Length::Fill);

    let content: Element<'_, Message> = match layout {
        ControlBandLayout::Wide => row![identity, status_group, controls]
            .spacing(PANEL_GAP)
            .width(Length::Fill)
            .into(),
        ControlBandLayout::Compact => {
            column![row![identity, controls].spacing(PANEL_GAP), status_group]
                .spacing(8)
                .width(Length::Fill)
                .into()
        }
        ControlBandLayout::Narrow => column![identity, status_group, controls]
            .spacing(8)
            .width(Length::Fill)
            .into(),
    };

    container(content)
        .padding(PANEL_PAD)
        .width(Length::Fill)
        .into()
}

fn stable_text(value: &str, width: usize) -> String {
    let mut clipped: String = value.chars().take(width).collect();
    if clipped.len() < width {
        clipped.push_str(&" ".repeat(width - clipped.len()));
    }
    clipped
}

fn raw_stereo_card(app: &App) -> Element<'_, Message> {
    let mut content = column![
        section_label("Raw Stereo"),
        text("Leap infrared preview")
            .size(22)
            .color(Color::from_rgb(0.88, 0.96, 0.94)),
    ]
    .spacing(9);

    if let Some(preview) = app.last_leap_preview_images.as_ref() {
        content = content
            .push(row![preview_image(preview, true), preview_image(preview, false)].spacing(8))
            .push(
                text(format!(
                    "FRAME {:>6}  SRC {:>4}x{:<4}  PREVIEW {:>3}x{:<3}  THRESH {:>3}",
                    preview.frame,
                    preview.source_width,
                    preview.source_height,
                    preview.preview_width,
                    preview.preview_height,
                    preview.threshold,
                ))
                .size(12),
            );
    } else {
        content = content
            .push(
                container(text("waiting for raw Leap preview").size(13))
                    .height(Length::Fixed(PREVIEW_HEIGHT))
                    .width(Length::Fill),
            )
            .push(text("FRAME ------  SRC ----x----  PREVIEW ---x---  THRESH ---").size(12));
    }

    container(content)
        .padding(PANEL_PAD)
        .height(Length::Fixed(CARD_MIN_HEIGHT + 56.0))
        .width(Length::Fill)
        .into()
}

fn preview_image(preview: &LeapPreviewImages, left: bool) -> Element<'_, Message> {
    let handle = if left {
        preview.left.clone()
    } else {
        preview.right.clone()
    };

    container(
        image(handle)
            .width(Length::Fill)
            .height(Length::Fixed(PREVIEW_HEIGHT))
            .content_fit(ContentFit::Contain)
            .filter_method(FilterMethod::Nearest),
    )
    .width(Length::Fill)
    .height(Length::Fixed(PREVIEW_HEIGHT))
    .into()
}

fn detector_card(app: &App) -> Element<'_, Message> {
    let primitive = app.last_leap_primitives.as_ref();
    let presence = primitive
        .map(|primitive| if primitive.presence { "YES" } else { "NO " })
        .unwrap_or("---");
    let confidence = primitive.map(|primitive| primitive.confidence);
    let coverage = primitive.map(|primitive| primitive.coverage);
    let signal = primitive
        .map(|primitive| format!("{:>6}", primitive.signal_pixels))
        .unwrap_or_else(|| "------".into());
    let detector_summary = primitive
        .map(detector_summary)
        .unwrap_or_else(|| stable_text("no Leap primitive detector frame yet", 58));

    container(
        column![
            section_label("Detector Overlay"),
            text("Primitive detector state")
                .size(20)
                .color(Color::from_rgb(0.88, 0.96, 0.94)),
            row![
                metric("Presence", presence.into()),
                metric("Confidence", fixed_percent(confidence)),
                metric("Signal", signal),
            ]
            .spacing(8),
            row![
                metric("Coverage", fixed_percent(coverage)),
                metric("Threshold", detector_threshold(primitive)),
                metric("Centroid", detector_centroid(primitive)),
            ]
            .spacing(8),
            text(detector_summary).size(12),
        ]
        .spacing(9),
    )
    .padding(PANEL_PAD)
    .height(Length::Fixed(CARD_MIN_HEIGHT))
    .width(Length::Fill)
    .into()
}

fn detector_threshold(primitive: Option<&LeapPrimitiveTelemetry>) -> String {
    primitive
        .map(|primitive| format!("{:>3}", primitive.threshold))
        .unwrap_or_else(|| "---".into())
}

fn detector_centroid(primitive: Option<&LeapPrimitiveTelemetry>) -> String {
    primitive
        .filter(|primitive| primitive.presence)
        .map(|primitive| format!("{:.2},{:.2}", primitive.centroid_x, primitive.centroid_y))
        .unwrap_or_else(|| "--,--".into())
}

fn detector_summary(primitive: &LeapPrimitiveTelemetry) -> String {
    if primitive.presence {
        let bounds = primitive
            .bounding_box
            .map(|bounds| {
                format!(
                    "bbox {}:{}-{}:{}",
                    bounds.min_x, bounds.min_y, bounds.max_x, bounds.max_y
                )
            })
            .unwrap_or_else(|| "bbox --:---:--".into());

        format!(
            "frame {:>6}, present, signal {:>6}, {}, mean {:>5.1}, max {:>3}",
            primitive.frame,
            primitive.signal_pixels,
            bounds,
            primitive.mean_luma,
            primitive.max_luma
        )
    } else {
        let reason = primitive
            .absent_reason
            .map(|reason| reason.as_str())
            .unwrap_or("unknown");
        format!(
            "frame {:>6}, absent: {}, signal {:>6}, mean {:>5.1}, max {:>3}",
            primitive.frame,
            reason,
            primitive.signal_pixels,
            primitive.mean_luma,
            primitive.max_luma
        )
    }
}

fn myo_output_card(app: &App) -> Element<'_, Message> {
    let telemetry = app
        .last_imu
        .as_ref()
        .map(|i| {
            format!(
                "GYRO [{:>6.1}, {:>6.1}, {:>6.1}]  DELTA [{:>4}, {:>4}]  {}  {}",
                i.gyroscope[0],
                i.gyroscope[1],
                i.gyroscope[2],
                i.dx,
                i.dy,
                if i.mouse_active { "ACTIVE" } else { "IDLE  " },
                if i.engaged { "ENGAGED" } else { "OPEN   " },
            )
        })
        .unwrap_or_else(|| "GYRO [  --.-,   --.-,   --.-]  DELTA [  --,   --]  WAITING".into());

    let aim_trace = app
        .last_imu
        .as_ref()
        .map(|i| aim_trace(i.dx, i.dy))
        .unwrap_or_else(|| "[----------|----------]".into());
    let gravity = app
        .last_imu
        .as_ref()
        .map(|i| {
            format!(
                "[{:.2}, {:.2}, {:.2}]",
                i.gravity[0], i.gravity[1], i.gravity[2]
            )
        })
        .unwrap_or_else(|| "[--, --, --]".into());
    let roll = app
        .last_imu
        .as_ref()
        .map(|i| format!("{:.1} deg", i.roll_rad.to_degrees()))
        .unwrap_or_else(|| "--.- deg".into());
    let roll_confidence = app
        .last_imu
        .as_ref()
        .map(|i| fixed_percent(Some(i.roll_confidence)))
        .unwrap_or_else(|| " ---%".into());
    let pre_filter = app
        .last_imu
        .as_ref()
        .map(|i| format!("{:.1}, {:.1}", i.pre_filter_x, i.pre_filter_y))
        .unwrap_or_else(|| "--.-, --.-".into());
    let roll_captured = app
        .last_imu
        .as_ref()
        .map(|i| if i.roll_calibrated { "yes" } else { "no" })
        .unwrap_or("--");

    container(
        column![
            section_label("Myo Output"),
            text("Aim trace + pointer output")
                .size(24)
                .color(Color::from_rgb(0.88, 0.96, 0.94)),
            text(aim_trace)
                .size(20)
                .color(Color::from_rgb(0.49, 0.84, 0.90)),
            text(telemetry).size(13),
            row![
                metric("Sensitivity", format!("{:>5.3}", app.imu.sensitivity)),
                metric("Deadzone", format!("{:>5.1} deg/s", app.imu.deadzone_deg_s)),
                metric("Max delta", format!("{:>3} px", app.imu.max_delta)),
            ]
            .spacing(8),
            row![
                metric("Gravity", gravity),
                metric("Roll", roll),
                metric("Roll Confidence", roll_confidence),
            ]
            .spacing(8),
            row![
                metric("Pre-Filter", pre_filter),
                metric("Roll Captured", roll_captured.into()),
            ]
            .spacing(8),
            text(format!("Last interaction: {}", app.last_interaction)).size(13),
            text(format!("Raw channel: {}", app.last_raw_telemetry)).size(12),
        ]
        .spacing(9),
    )
    .padding(18)
    .height(Length::Fixed(CARD_MIN_HEIGHT + 112.0))
    .width(Length::Fill)
    .into()
}

fn pose_action_options() -> Vec<PoseAction> {
    vec![
        PoseAction::None,
        PoseAction::LeftClick,
        PoseAction::RightClick,
        PoseAction::MiddleClick,
        PoseAction::LeftButtonHold,
        PoseAction::ScrollUp,
        PoseAction::ScrollDown,
        PoseAction::Recenter,
        PoseAction::EngagePointer,
    ]
}

fn built_in_binding_row(
    label: &'static str,
    selected: PoseAction,
    on_pick: fn(PoseAction) -> Message,
) -> Element<'static, Message> {
    row![
        text(label).width(Length::Fixed(172.0)),
        pick_list(pose_action_options(), Some(selected), on_pick).width(Length::Fill),
    ]
    .spacing(8)
    .align_y(iced::Alignment::Center)
    .width(Length::Fill)
    .into()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PointingModeOption(PointingMode);

impl std::fmt::Display for PointingModeOption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(pointing_mode_label(self.0))
    }
}

fn pointing_mode_options() -> Vec<PointingModeOption> {
    vec![
        PointingModeOption(PointingMode::CanvasGyro),
        PointingModeOption(PointingMode::CanvasGyroAutoLevel),
        PointingModeOption(PointingMode::AirPointer),
        PointingModeOption(PointingMode::ManualGyro),
    ]
}

fn tuning_slider<'a>(
    label: &'static str,
    value: f32,
    range: std::ops::RangeInclusive<f32>,
    on_change: fn(f32) -> Message,
    display: String,
) -> Element<'a, Message> {
    column![
        row![
            text(label).width(Length::Fill),
            text(display).width(Length::Fixed(96.0))
        ]
        .spacing(8),
        slider(range, value, on_change),
    ]
    .spacing(4)
    .width(Length::Fill)
    .into()
}

fn pointer_feel_card(app: &App) -> Element<'_, Message> {
    let mode_pick = pick_list(
        pointing_mode_options(),
        Some(PointingModeOption(app.imu.pointing_mode)),
        |option| Message::PointingMode(option.0),
    )
    .placeholder("Pointing Mode")
    .width(Length::Fill);

    let advanced = if app.show_advanced {
        column![
            tuning_slider(
                "Deadzone",
                app.imu.deadzone_deg_s,
                0.0..=80.0,
                Message::Deadzone,
                format!("{:.1} deg/s", app.imu.deadzone_deg_s),
            ),
            tuning_slider(
                "Fast-Move Responsiveness",
                app.imu.one_euro_beta,
                0.0..=0.40,
                Message::OneEuroBeta,
                format!("{:.2}", app.imu.one_euro_beta),
            ),
            tuning_slider(
                "Max Step",
                app.imu.max_delta as f32,
                10.0..=180.0,
                Message::MaxDelta,
                format!("{} px", app.imu.max_delta),
            ),
        ]
        .spacing(10)
    } else {
        column![text(
            "Advanced pointer controls hidden. Press Ctrl+A to show diagnostics and fine tuning."
        )
        .size(12)]
        .spacing(10)
    };

    container(
        column![
            section_label("Pointer Feel"),
            text("Myo Cursor Controls")
                .size(22)
                .color(Color::from_rgb(0.88, 0.96, 0.94)),
            row![text("Pointing Mode").width(Length::Fixed(156.0)), mode_pick]
                .spacing(8)
                .align_y(iced::Alignment::Center),
            text(format!(
                "Active: {}",
                pointing_mode_label(app.imu.pointing_mode)
            ))
            .size(12),
            tuning_slider(
                "Speed",
                app.imu.sensitivity,
                0.02..=0.60,
                Message::Sensitivity,
                format!("{:.2}", app.imu.sensitivity),
            ),
            tuning_slider(
                "Sharpness",
                app.imu.curve_exponent,
                1.0..=2.2,
                Message::CurveExponent,
                format!("{:.2}", app.imu.curve_exponent),
            ),
            tuning_slider(
                "Smoothness",
                app.imu.one_euro_min_cutoff,
                0.05..=3.0,
                Message::OneEuroMinCutoff,
                format!("{:.2} Hz", app.imu.one_euro_min_cutoff),
            ),
            advanced,
            button(text("Recenter / Capture Roll")).on_press(Message::Recenter),
        ]
        .spacing(10),
    )
    .padding(PANEL_PAD)
    .width(Length::Fill)
    .into()
}

fn pointing_mode_label(mode: PointingMode) -> &'static str {
    match mode {
        PointingMode::CanvasGyro => "Canvas Gyro",
        PointingMode::CanvasGyroAutoLevel => "Canvas Gyro Auto-Level",
        PointingMode::AirPointer => "Air Pointer",
        PointingMode::ManualGyro => "Manual Gyro",
    }
}

fn gesture_settings_card(app: &App) -> Element<'_, Message> {
    let mut custom_rows = column![].spacing(8).width(Length::Fill);
    for (index, binding) in app.bindings.custom.iter().enumerate() {
        custom_rows = custom_rows.push(
            row![
                text(format!("0x{:04x}", binding.raw_hex)).width(Length::Fixed(74.0)),
                text(binding.name.clone()).width(Length::FillPortion(2)),
                pick_list(pose_action_options(), Some(binding.action), move |action| {
                    Message::CustomActionChange(index, action)
                })
                .width(Length::FillPortion(2)),
                button(text("Remove")).on_press(Message::CustomRemove(index)),
            ]
            .spacing(8)
            .align_y(iced::Alignment::Center),
        );
    }

    container(
        column![
            section_label("Gesture Settings"),
            text("Myo Pose Bindings")
                .size(22)
                .color(Color::from_rgb(0.88, 0.96, 0.94)),
            built_in_binding_row("Fist Action", app.bindings.fist, Message::BindFist),
            built_in_binding_row(
                "Fingers-Spread Action",
                app.bindings.fingers_spread,
                Message::BindFingersSpread,
            ),
            built_in_binding_row("Wave-In Action", app.bindings.wave_in, Message::BindWaveIn),
            built_in_binding_row(
                "Wave-Out Action",
                app.bindings.wave_out,
                Message::BindWaveOut
            ),
            checkbox(app.engagement_required)
                .label("Engagement Required")
                .on_toggle(Message::ToggleEngagementRequired),
            checkbox(app.safety_double_tap_disable)
                .label("Safety Double-Tap Disable")
                .on_toggle(Message::ToggleSafetyDoubleTap),
            text("Custom Pose Bindings").size(16),
            custom_rows,
            row![
                text_input("0x0400", &app.new_hex)
                    .on_input(Message::CustomHexEdit)
                    .width(Length::Fixed(104.0)),
                button(text("Use Last Pose")).on_press(Message::UseLastPoseHex),
            ]
            .spacing(8),
            row![
                text_input("Binding Name", &app.new_name)
                    .on_input(Message::CustomNameEdit)
                    .width(Length::FillPortion(2)),
                pick_list(
                    pose_action_options(),
                    Some(app.new_action),
                    Message::CustomActionPick
                )
                .width(Length::FillPortion(2)),
                button(text("Add Binding")).on_press(Message::CustomAdd),
            ]
            .spacing(8),
        ]
        .spacing(10),
    )
    .padding(PANEL_PAD)
    .width(Length::Fill)
    .into()
}

fn scenario_strip(app: &App) -> Element<'_, Message> {
    let mut cards = row![].spacing(8);
    for card in &app.scenario_cards {
        let score = card
            .score
            .map(|s| format!("{:>3.0}%", s.clamp(0.0, 1.0) * 100.0))
            .unwrap_or_else(|| " --%".into());
        cards = cards.push(
            container(
                column![
                    text(card.title)
                        .size(15)
                        .color(Color::from_rgb(0.88, 0.96, 0.94)),
                    text(format!("{:?}  {}", card.status, score)).size(12),
                    text(card.description)
                        .size(11)
                        .color(Color::from_rgb(0.66, 0.72, 0.75)),
                    text(card.detail.clone()).size(11),
                ]
                .spacing(3),
            )
            .padding(10)
            .width(Length::Fixed(184.0)),
        );
    }

    container(
        column![
            section_label("Scenario Strip"),
            scrollable(cards).horizontal().height(Length::Fixed(112.0))
        ]
        .spacing(8),
    )
    .padding(PANEL_PAD)
    .width(Length::Fill)
    .into()
}

fn explanation_panel(app: &App) -> Element<'_, Message> {
    let no_engage_binding = app.engagement_required
        && !std::iter::once(app.bindings.fist)
            .chain(std::iter::once(app.bindings.fingers_spread))
            .chain(std::iter::once(app.bindings.wave_in))
            .chain(std::iter::once(app.bindings.wave_out))
            .chain(app.bindings.custom.iter().map(|binding| binding.action))
            .any(|action| matches!(action, handrail::config::PoseAction::EngagePointer));
    let engagement_note = if no_engage_binding {
        "WARNING: engagement is required, but no pose is bound to EngagePointer. Cursor motion is gated off."
    } else if app.engagement_required {
        "Engagement gate armed: pointer motion requires intentional steering."
    } else {
        "Engagement gate bypassed: pointer motion can flow without a clutch pose."
    };

    container(
        column![
            section_label("Explanation Panel"),
            text("Why the cursor behaves this way")
                .size(22)
                .color(Color::from_rgb(0.88, 0.96, 0.94)),
            text(format!("Mode: {}", app.mode.as_str()))
                .size(14)
                .color(mode_color(app.mode)),
            text("Adaptive Smoothing / 1€ Filter")
                .size(14)
                .color(Color::from_rgb(0.49, 0.84, 0.90)),
            text("Smooths jitter at rest while opening the throttle during intentional movement.")
                .size(12),
            text("Clutch / engagement gate")
                .size(14)
                .color(Color::from_rgb(0.49, 0.84, 0.90)),
            text(engagement_note).size(12),
            text("Click stability / suppression window")
                .size(14)
                .color(Color::from_rgb(0.49, 0.84, 0.90)),
            text("Holds cursor motion quiet while a click gesture is recognized.").size(12),
            text("Trust / fusion confidence")
                .size(14)
                .color(Color::from_rgb(0.49, 0.84, 0.90)),
            text("Shows how strongly Handrail trusts the combined device interpretation.").size(12),
        ]
        .spacing(8),
    )
    .padding(PANEL_PAD)
    .height(Length::Fixed(CARD_MIN_HEIGHT + 56.0))
    .width(Length::Fill)
    .into()
}

fn section_label(label: &str) -> iced::widget::Text<'_> {
    text(label)
        .size(12)
        .color(Color::from_rgb(0.95, 0.65, 0.35))
}

fn metric<'a>(label: &'a str, value: String) -> Element<'a, Message> {
    container(
        column![
            text(label)
                .size(11)
                .color(Color::from_rgb(0.66, 0.72, 0.75)),
            text(value)
                .size(16)
                .color(Color::from_rgb(0.88, 0.96, 0.94)),
        ]
        .spacing(2),
    )
    .padding(10)
    .width(Length::Fill)
    .into()
}

fn aim_trace(dx: i32, dy: i32) -> String {
    let offset = ((dx.clamp(-20, 20) + dy.clamp(-20, 20)) / 4).clamp(-10, 10) + 10;
    let mut cells = [b'-'; 21];
    cells[10] = b'|';
    cells[offset as usize] = b'*';

    format!("[{}]", String::from_utf8_lossy(&cells))
}

fn mode_color(mode: OperatingMode) -> Color {
    if mode == OperatingMode::Mouse {
        Color::from_rgb(0.45, 0.9, 0.55)
    } else {
        Color::from_rgb(0.95, 0.65, 0.35)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::Size;

    #[test]
    fn portrait_bounds_stack_deck_cards() {
        assert_eq!(
            deck_layout_for(Size::new(560.0, 980.0)),
            DeckLayout::Portrait
        );
    }

    #[test]
    fn landscape_bounds_use_columns() {
        assert_eq!(
            deck_layout_for(Size::new(1280.0, 760.0)),
            DeckLayout::Landscape
        );
    }

    #[test]
    fn three_sixty_by_six_forty_uses_narrow_portrait_layout() {
        let size = Size::new(360.0, 640.0);

        assert_eq!(deck_layout_for(size), DeckLayout::Portrait);
        assert_eq!(control_band_layout_for(size), ControlBandLayout::Narrow);
        assert_eq!(content_max_width_for(size), None);
    }

    #[test]
    fn large_windows_center_a_max_width_shell() {
        assert_eq!(
            content_max_width_for(Size::new(1600.0, 900.0)),
            Some(1180.0)
        );
    }

    #[test]
    fn mission_control_uses_one_vertical_scroll_shell() {
        let source = include_str!("mission_control.rs");
        let scroll_shell = ["scrollable(container(", "scroll_content"].concat();
        let centered = ["center_x", "(Length::Fill)"].concat();
        let fixed_control_height = ["height(Length::Fixed(", "control_band_height"].concat();

        assert!(source.contains(&scroll_shell));
        assert!(source.contains(&centered));
        assert!(!source.contains(&fixed_control_height));
    }

    #[test]
    fn mission_control_buttons_use_title_case() {
        let source = include_str!("mission_control.rs");
        let button_source = source
            .split_once("fn mode_buttons")
            .and_then(|(_, after)| after.split_once("fn control_band").map(|(body, _)| body))
            .expect("mission control button builders should precede control_band");

        for parts in [
            &["DIS", "ABLED"][..],
            &["M", "OUSE"][..],
            &["MYO", " OFF"][..],
            &["MYO", " ON"][..],
            &["LEAP", " OFF"][..],
            &["LEAP", " ON"][..],
            &["RE", "CENTER"][..],
            &["CALI", "BRATE"][..],
            &["SA", "VE"][..],
        ] {
            let forbidden = parts.concat();
            assert!(
                !button_source.contains(&forbidden),
                "forbidden all-caps label {forbidden}"
            );
        }
        for parts in [
            &["button(text(\"", "Disabled", "\"))"][..],
            &["button(text(\"", "Mouse", "\"))"][..],
            &["\"", "Myo", " Off", "\""][..],
            &["\"", "Myo", " On", "\""][..],
            &["\"", "Leap", " Off", "\""][..],
            &["\"", "Leap", " On", "\""][..],
            &["button(text(\"", "Re", "center", "\"))"][..],
            &["button(text(\"", "Cali", "brate", "\"))"][..],
        ] {
            let expected = parts.concat();
            assert!(
                button_source.contains(&expected),
                "missing Title Case label {expected}"
            );
        }
    }

    #[test]
    fn metric_value_width_is_stable_for_normal_updates() {
        assert_eq!(
            fixed_percent(Some(0.0)).len(),
            fixed_percent(Some(0.99)).len()
        );
        assert_eq!(fixed_percent(None).len(), fixed_percent(Some(0.42)).len());
    }

    #[test]
    fn control_band_layout_stacks_at_narrow_widths() {
        assert_eq!(
            control_band_layout_for(Size::new(420.0, 720.0)),
            ControlBandLayout::Narrow
        );
    }

    #[test]
    fn control_band_layout_uses_compact_between_narrow_and_wide() {
        assert_eq!(
            control_band_layout_for(Size::new(900.0, 700.0)),
            ControlBandLayout::Compact
        );
    }

    #[test]
    fn ipc_summary_preserves_full_status_text() {
        let summary = ipc_summary("disconnected (disabled)", Some(72));

        assert_eq!(summary.title, "IPC");
        assert_eq!(summary.primary, "disconnected (disabled)");
        assert_eq!(summary.secondary, "battery 72%");
    }

    #[test]
    fn device_summary_preserves_disabled_message() {
        let devices = vec![handrail::spatial::DeviceStatus {
            kind: DeviceKind::Myo,
            state: DeviceState::Disabled,
            label: "Myo armband".into(),
            message: "disabled".into(),
            battery: None,
            quality: None,
        }];

        let summary = device_summary(&devices, DeviceKind::Myo);

        assert_eq!(summary.title, "Myo");
        assert_eq!(summary.primary, "disabled");
        assert_eq!(summary.secondary, "disabled");
    }

    #[test]
    fn control_band_no_longer_uses_stable_text_clipping() {
        let source = include_str!("mission_control.rs");
        let clipped_ipc_status = ["stable_text(&", "app.status"].concat();
        let clipped_device_summary = ["stable_text(&", "device_summary"].concat();

        assert!(
            !source.contains(&clipped_ipc_status),
            "IPC status must be rendered as readable card text, not fixed-width clipped text"
        );
        assert!(
            !source.contains(&clipped_device_summary),
            "device state must be rendered as cards, not fixed-width clipped summary text"
        );
    }

    #[test]
    fn narrow_controls_use_fill_width_buttons() {
        let source = include_str!("mission_control.rs");

        assert!(source.contains("ControlBandLayout::Narrow"));
        assert!(source.contains(".width(Length::Fill)"));
    }

    #[test]
    fn status_card_text_uses_fill_width_wrapping() {
        let source = include_str!("mission_control.rs");
        let wrapping = ["wrapping(iced::widget::text::", "Wrapping::WordOrGlyph"].concat();

        assert!(source.matches(".width(Length::Fill)").count() >= 2);
        assert!(source.contains(&wrapping));
    }

    #[test]
    fn mission_control_renders_gesture_settings_controls() {
        let source = include_str!("mission_control.rs");

        for expected in [
            &["Gesture", "Settings"][..],
            &["Fist", "Action"][..],
            &["Fingers-Spread", "Action"][..],
            &["Wave-In", "Action"][..],
            &["Wave-Out", "Action"][..],
            &["Engagement", "Required"][..],
            &["Safety", "Double-Tap", "Disable"][..],
            &["Custom", "Pose", "Bindings"][..],
            &["Use", "Last", "Pose"][..],
            &["Add", "Binding"][..],
        ] {
            let expected = expected.join(" ");
            assert!(source.contains(&expected), "missing {expected}");
        }
    }

    #[test]
    fn myo_output_card_renders_orientation_diagnostics() {
        let source = include_str!("mission_control.rs");
        let start = source
            .find("fn myo_output_card")
            .expect("myo output card should exist");
        let end = source[start..]
            .find("fn pose_action_options")
            .map(|offset| start + offset)
            .expect("pose options should follow myo card");
        let slice = &source[start..end];

        for expected in [
            "Gravity",
            "Roll",
            "Roll Confidence",
            "Pre-Filter",
            "Roll Captured",
        ] {
            assert!(slice.contains(expected), "missing {expected}");
        }
    }

    #[test]
    fn myo_output_card_uses_unknown_placeholder_for_absent_roll_capture() {
        let source = include_str!("mission_control.rs");
        let start = source
            .find("fn myo_output_card")
            .expect("myo output card should exist");
        let end = source[start..]
            .find("fn pose_action_options")
            .map(|offset| start + offset)
            .expect("pose options should follow myo card");
        let slice = &source[start..end];

        assert!(slice.contains(".unwrap_or(\"--\")"));
    }

    #[test]
    fn myo_output_card_allows_space_for_orientation_diagnostics() {
        let source = include_str!("mission_control.rs");
        let start = source
            .find("fn myo_output_card")
            .expect("myo output card should exist");
        let end = source[start..]
            .find("fn pose_action_options")
            .map(|offset| start + offset)
            .expect("pose options should follow myo card");
        let slice = &source[start..end];

        assert!(slice.contains(".height(Length::Fixed(CARD_MIN_HEIGHT + 112.0))"));
    }

    #[test]
    fn mission_control_renders_pointer_feel_controls() {
        let source = include_str!("mission_control.rs");
        let start = source
            .find("fn pointer_feel_card")
            .expect("pointer feel card should exist");
        let end = source[start..]
            .find("fn gesture_settings_card")
            .map(|offset| start + offset)
            .expect("gesture settings should follow pointer feel card");
        let slice = &source[start..end];

        for expected in [
            "Pointer Feel",
            "Pointing Mode",
            "Canvas Gyro",
            "Auto-Level",
            "Air Pointer",
            "Manual Gyro",
            "Speed",
            "Deadzone",
            "Sharpness",
            "Smoothness",
            "Fast-Move Responsiveness",
            "Max Step",
            "Recenter / Capture Roll",
        ] {
            assert!(slice.contains(expected), "missing {expected}");
        }
    }

    #[test]
    fn pointing_mode_picker_options_use_user_facing_labels() {
        let labels: Vec<String> = pointing_mode_options()
            .into_iter()
            .map(|option| option.to_string())
            .collect();

        assert_eq!(
            labels,
            vec![
                "Canvas Gyro",
                "Canvas Gyro Auto-Level",
                "Air Pointer",
                "Manual Gyro",
            ]
        );
    }

    #[test]
    fn scroll_content_includes_controls_deck_and_scenarios() {
        let source = include_str!("mission_control.rs");
        let scroll_content = source
            .split_once("let scroll_content")
            .map(|(_, after)| after)
            .and_then(|after| after.split_once("let content_width").map(|(init, _)| init))
            .expect("instrument_deck should define scroll_content before content_width");
        let control_band = scroll_content
            .find("control_band(app, control_layout)")
            .expect("scroll content should include controls");
        let deck = scroll_content
            .find("deck")
            .expect("scroll content should include the instrument deck");
        let pointer_feel = scroll_content
            .find("pointer_feel_card(app)")
            .expect("scroll content should include pointer feel controls");
        let gesture_settings = scroll_content
            .find("gesture_settings_card(app)")
            .expect("scroll content should include gesture settings");
        let scenario_strip = scroll_content
            .find("scenario_strip(app)")
            .expect("scroll content should include scenarios");

        assert!(
            control_band < deck
                && deck < pointer_feel
                && pointer_feel < gesture_settings
                && gesture_settings < scenario_strip,
            "scroll content must include controls, deck, pointer feel, gesture settings, and scenarios in one vertical shell"
        );
    }
}
