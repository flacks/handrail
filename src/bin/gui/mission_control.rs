use super::{App, Message};
use handrail::config::OperatingMode;
use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Color, Element, Length};

const PANEL_GAP: u32 = 12;
const SHELL_PAD: u16 = 12;
const PANEL_PAD: u16 = 14;

pub fn view(app: &App) -> Element<'_, Message> {
    let shell = row![
        device_rail(app),
        column![fusion_canvas(app), scenario_strip(app)]
            .spacing(PANEL_GAP)
            .width(Length::FillPortion(2)),
        explanation_panel(app),
    ]
    .spacing(PANEL_GAP)
    .padding(SHELL_PAD);

    scrollable(container(shell).width(Length::Fill)).into()
}

fn device_rail(app: &App) -> Element<'_, Message> {
    let battery = app
        .battery
        .map(|level| format!("BAT {:>3}%", level))
        .unwrap_or_else(|| "BAT  --%".into());
    let mode_color = mode_color(app.mode);

    let mut rail = column![
        text("HANDRAIL")
            .size(13)
            .color(Color::from_rgb(0.52, 0.72, 0.78)),
        text("Mission Control")
            .size(28)
            .color(Color::from_rgb(0.88, 0.96, 0.94)),
        text(format!("MODE {:>8}", app.mode.as_str().to_uppercase()))
            .size(16)
            .color(mode_color),
        text(format!("LINK {}", app.status)).size(12),
        text(battery).size(12),
    ]
    .spacing(6);

    rail = rail.push(section_label("Device Rail"));
    if app.devices.is_empty() {
        rail = rail.push(device_card(
            "Daemon",
            "connecting",
            "waiting for snapshot",
            None,
        ));
    } else {
        for device in &app.devices {
            rail = rail.push(device_card(
                device.kind.as_str(),
                device.state.as_str(),
                &device.message,
                device.quality,
            ));
        }
    }

    let controls = column![
        text("Pointer authority")
            .size(13)
            .color(Color::from_rgb(0.66, 0.82, 0.84)),
        row![
            button(text("DISABLED")).on_press(Message::SetMode(OperatingMode::Disabled)),
            button(text("MOUSE")).on_press(Message::SetMode(OperatingMode::Mouse)),
        ]
        .spacing(8),
        button(text("RECENTER")).on_press(Message::Recenter),
    ]
    .spacing(8);

    container(rail.push(controls))
        .padding(PANEL_PAD)
        .width(Length::FillPortion(1))
        .into()
}

fn device_card<'a>(
    name: &'a str,
    state: &'a str,
    message: &'a str,
    quality: Option<f32>,
) -> Element<'a, Message> {
    let quality_text = quality
        .map(|q| format!("TRUST {:>3.0}%", q.clamp(0.0, 1.0) * 100.0))
        .unwrap_or_else(|| "TRUST  --%".into());

    container(
        column![
            row![
                text(name.to_uppercase())
                    .size(17)
                    .color(Color::from_rgb(0.88, 0.96, 0.94)),
                text(state.to_uppercase())
                    .size(12)
                    .color(status_color(state)),
            ]
            .spacing(10),
            text(message).size(12),
            text(quality_text)
                .size(12)
                .color(Color::from_rgb(0.49, 0.84, 0.90)),
        ]
        .spacing(4),
    )
    .padding(12)
    .width(Length::Fill)
    .into()
}

fn fusion_canvas(app: &App) -> Element<'_, Message> {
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

    container(
        column![
            section_label("Fusion Canvas"),
            text("Myo aim vector + Leap intent envelope")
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
            text(format!("Last interaction: {}", app.last_interaction)).size(13),
            text(format!("Raw channel: {}", app.last_raw_telemetry)).size(12),
        ]
        .spacing(9),
    )
    .padding(18)
    .height(Length::FillPortion(2))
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
            scrollable(cards).height(Length::Fixed(112.0))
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
            text("Adaptive smoothing / 1 Euro filter")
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
            button(text("SAVE CONFIG")).on_press(Message::SaveConfig),
            button(text("CALIBRATE MYO")).on_press(Message::StartCalibration),
        ]
        .spacing(8),
    )
    .padding(PANEL_PAD)
    .width(Length::FillPortion(1))
    .into()
}

fn section_label(label: &str) -> iced::widget::Text<'_> {
    text(label.to_uppercase())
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

fn status_color(state: &str) -> Color {
    match state {
        "streaming" | "connected" => Color::from_rgb(0.45, 0.9, 0.55),
        "error" | "disconnected" => Color::from_rgb(0.95, 0.35, 0.30),
        _ => Color::from_rgb(0.95, 0.65, 0.35),
    }
}
