use crate::config::OperatingMode;
use crate::gui::state::GuiState;
use crate::gui::view_model::OverviewViewModel;
use crate::ipc::{self, Command, Telemetry};
use crate::spatial::{DeviceKind, DeviceState, LeapCalibrationStep};
use adw::prelude::*;
use gtk::{Align, Orientation, glib};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc as std_mpsc;
use std::time::Duration;
use tokio::sync::mpsc;

const APP_ID: &str = "co.fourray.Handrail";
const CARD_INSET: i32 = 20;

pub fn run() {
    let smoke_test = std::env::args().any(|argument| argument == "--smoke-test");
    let layout_failure = Rc::new(Cell::new(None));
    let app = adw::Application::builder().application_id(APP_ID).build();

    let activation_layout_failure = layout_failure.clone();
    app.connect_activate(move |app| {
        if let Some(window) = app.active_window() {
            window.present();
            return;
        }

        let (command_tx, telemetry_rx) = spawn_ipc_bridge();
        let state = Rc::new(RefCell::new(GuiState::new()));
        let ui = Rc::new(build_window(app, state.clone(), command_tx));
        ui.refresh(&state.borrow());
        start_telemetry_updates(state, ui.clone(), telemetry_rx);
        ui.window.present();

        if smoke_test {
            let app = app.clone();
            let window = ui.window.clone();
            let stack = ui.stack.clone();
            let layout_failure = activation_layout_failure.clone();
            glib::timeout_add_local_once(Duration::from_millis(100), move || {
                let window_height = window.height();
                let stack_height = stack.height();
                if stack_height * 4 < window_height * 3 {
                    layout_failure.set(Some((window_height, stack_height)));
                } else {
                    eprintln!(
                        "layout smoke passed: window={window_height}px stack={stack_height}px"
                    );
                }
                app.quit();
            });
        }
    });

    let args = ["handrail-gui"];
    app.run_with_args(&args);
    if let Some((window_height, stack_height)) = layout_failure.get() {
        panic!(
            "tab viewport did not fill the window: window={window_height}px stack={stack_height}px"
        );
    }
}

struct GtkUi {
    window: adw::ApplicationWindow,
    stack: gtk::Stack,
    headline: gtk::Label,
    guidance: gtk::Label,
    mode: gtk::Label,
    daemon_status: gtk::Label,
    myo_status: gtk::Label,
    myo_detail: gtk::Label,
    leap_status: gtk::Label,
    leap_detail: gtk::Label,
    tracking_state: gtk::Label,
    tracking_detail: gtk::Label,
    leap_power: gtk::Label,
    calibration_step: gtk::Label,
    calibration_progress: gtk::ProgressBar,
    leap_tracking_card: gtk::Box,
    leap_unavailable_card: gtk::Box,
    leap_unavailable_message: gtk::Label,
    leap_enable: gtk::Button,
    leap_actions: gtk::Box,
    scenario_box: gtk::Box,
    scenario_key: RefCell<String>,
}

impl GtkUi {
    fn refresh(&self, state: &GuiState) {
        let overview = OverviewViewModel::from(state);
        self.headline.set_label(&overview.headline);
        self.guidance.set_label(&overview.guidance);
        self.mode.set_label(&overview.mode);
        self.daemon_status.set_label(&state.status);

        set_device_labels(&overview, "Myo", &self.myo_status, &self.myo_detail);
        set_device_labels(&overview, "Leap", &self.leap_status, &self.leap_detail);

        let availability = leap_calibration_availability(state);
        let tracking_visible = availability.show_tracking();
        self.leap_tracking_card.set_visible(tracking_visible);
        self.leap_actions.set_visible(tracking_visible);
        self.leap_unavailable_card.set_visible(!tracking_visible);
        self.leap_enable.set_visible(availability.show_enable());
        self.leap_unavailable_message
            .set_label(&calibration_availability_message(state, availability));
        self.leap_power.set_label(availability.label());

        let (step, progress) = if tracking_visible {
            if let Some(tracking) = state.last_leap_tracking.as_ref() {
                self.tracking_state.set_label(tracking.state.label());
                self.tracking_detail.set_label(&tracking.reason);
                (tracking.calibration_step, tracking.calibration_progress)
            } else {
                self.tracking_state.set_label("No tracking frame yet");
                self.tracking_detail
                    .set_label("Waiting for calibrated Leap telemetry.");
                (LeapCalibrationStep::Idle, 0.0)
            }
        } else {
            (LeapCalibrationStep::Idle, 0.0)
        };
        self.calibration_step.set_label(step.label());
        self.calibration_progress.set_fraction(progress.into());
        self.calibration_progress
            .set_visible(tracking_visible && calibration_progress_visible(step, progress));
        self.tracking_detail
            .set_visible(tracking_visible && !self.tracking_detail.label().trim().is_empty());

        let scenario_key = state.scenario_cards_json();
        if *self.scenario_key.borrow() == scenario_key {
            return;
        }
        *self.scenario_key.borrow_mut() = scenario_key;

        while let Some(child) = self.scenario_box.first_child() {
            self.scenario_box.remove(&child);
        }
        for scenario in &state.scenario_cards {
            let content = gtk::Box::new(Orientation::Vertical, 4);
            let title = gtk::Label::new(Some(scenario.title));
            title.set_halign(Align::Start);
            let detail = gtk::Label::new(Some(&scenario.detail));
            detail.set_halign(Align::Start);
            detail.set_wrap(true);
            detail.add_css_class("dim-label");
            content.append(&title);
            content.append(&detail);

            let card = card_surface(content);
            card.set_margin_top(6);
            card.set_margin_bottom(6);
            card.set_margin_start(6);
            card.set_margin_end(6);
            self.scenario_box.append(&card);
        }
    }
}

fn build_window(
    app: &adw::Application,
    state: Rc<RefCell<GuiState>>,
    command_tx: mpsc::Sender<Command>,
) -> GtkUi {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Handrail")
        .default_width(920)
        .default_height(720)
        .build();

    let root = gtk::Box::new(Orientation::Vertical, 0);
    let header = gtk::HeaderBar::new();
    let stack = gtk::Stack::builder()
        .transition_type(gtk::StackTransitionType::Crossfade)
        .hexpand(true)
        .vexpand(true)
        .build();
    let switcher = gtk::StackSwitcher::builder().stack(&stack).build();
    header.set_title_widget(Some(&switcher));
    root.append(&header);
    root.append(&stack);
    window.set_content(Some(&root));

    let headline = heading("Pointer output is disabled", "title-1");
    let guidance = body("Choose Mouse mode when you are ready to move the pointer.");
    let mode = value_label("Disabled");
    let daemon_status = value_label("disconnected");
    let myo_status = value_label("Waiting");
    let myo_detail = body("Waiting for daemon device status.");
    let leap_status = value_label("Waiting");
    let leap_detail = body("Waiting for daemon device status.");
    let tracking_state = value_label("No tracking frame yet");
    let tracking_detail = body("Waiting for calibrated Leap telemetry.");
    let leap_power = value_label("Waiting");
    let calibration_step = value_label("Idle");
    let calibration_progress = gtk::ProgressBar::new();
    calibration_progress.set_visible(false);
    let scenario_box = gtk::Box::new(Orientation::Vertical, 0);

    let overview = page();
    overview.append(&headline);
    overview.append(&guidance);
    overview.append(&section(
        "Readiness",
        &[
            metric_row("Mode", &mode),
            metric_row("Daemon", &daemon_status),
            metric_row("Myo", &myo_status),
            metric_row("Leap", &leap_status),
        ],
    ));

    let mode_actions = gtk::Box::new(Orientation::Horizontal, 8);
    let disabled_button = gtk::Button::with_label("Disable pointer output");
    disabled_button.add_css_class("destructive-action");
    let mouse_button = gtk::Button::with_label("Use Mouse mode");
    mouse_button.add_css_class("suggested-action");
    mode_actions.append(&disabled_button);
    mode_actions.append(&mouse_button);
    overview.append(&mode_actions);

    let source_actions = gtk::Box::new(Orientation::Horizontal, 8);
    let myo_button = gtk::Button::with_label("Toggle Myo");
    let leap_button = gtk::Button::with_label("Toggle Leap");
    let recenter_button = gtk::Button::with_label("Recenter");
    source_actions.append(&myo_button);
    source_actions.append(&leap_button);
    source_actions.append(&recenter_button);
    overview.append(&source_actions);
    overview.append(&detail_card("Myo detail", &myo_detail));
    overview.append(&detail_card("Leap detail", &leap_detail));

    connect_state_action(
        &disabled_button,
        state.clone(),
        command_tx.clone(),
        |state| state.set_mode(OperatingMode::Disabled),
    );
    connect_state_action(&mouse_button, state.clone(), command_tx.clone(), |state| {
        state.set_mode(OperatingMode::Mouse)
    });
    connect_state_action(&myo_button, state.clone(), command_tx.clone(), |state| {
        let enabled = !device_enabled(state, DeviceKind::Myo);
        state.set_source(DeviceKind::Myo, enabled)
    });
    connect_state_action(&leap_button, state.clone(), command_tx.clone(), |state| {
        let enabled = !device_enabled(state, DeviceKind::Leap);
        state.set_source(DeviceKind::Leap, enabled)
    });
    connect_commands(&recenter_button, command_tx.clone(), || {
        vec![Command::Recenter]
    });

    stack.add_titled(&scroll_page(&overview), Some("overview"), "Overview");

    let calibration = page();
    calibration.append(&heading("Calibration", "title-1"));
    calibration.append(&body(
        "Calibrate one input at a time. Handrail keeps pointer output locked until tracking is trustworthy.",
    ));
    let leap_tracking_card = section(
        "Leap tracking",
        &[
            metric_row("Power", &leap_power),
            metric_row("Tracking", &tracking_state),
            metric_row("Step", &calibration_step),
        ],
    );
    calibration.append(&leap_tracking_card);

    let leap_unavailable_message = body("Waiting for Leap Motion status from the daemon.");
    let leap_enable = gtk::Button::with_label("Enable Leap Motion");
    leap_enable.add_css_class("suggested-action");
    leap_enable.set_halign(Align::Start);
    let unavailable_content = gtk::Box::new(Orientation::Vertical, 10);
    unavailable_content.append(&leap_unavailable_message);
    unavailable_content.append(&leap_enable);
    let leap_unavailable_card = grouped_card("Leap calibration", unavailable_content);
    calibration.append(&leap_unavailable_card);

    calibration.append(&tracking_detail);
    calibration.append(&calibration_progress);
    let leap_actions = gtk::Box::new(Orientation::Horizontal, 8);
    let leap_start = gtk::Button::with_label("Start");
    leap_start.add_css_class("suggested-action");
    let leap_capture = gtk::Button::with_label("Capture step");
    let leap_cancel = gtk::Button::with_label("Cancel");
    let leap_reset = gtk::Button::with_label("Reset");
    leap_actions.append(&leap_start);
    leap_actions.append(&leap_capture);
    leap_actions.append(&leap_cancel);
    leap_actions.append(&leap_reset);
    calibration.append(&leap_actions);
    connect_state_action(&leap_start, state.clone(), command_tx.clone(), |state| {
        state.start_leap_calibration()
    });
    connect_state_action(&leap_capture, state.clone(), command_tx.clone(), |state| {
        state.capture_leap_calibration_step()
    });
    connect_state_action(&leap_cancel, state.clone(), command_tx.clone(), |state| {
        state.cancel_leap_calibration()
    });
    connect_state_action(&leap_enable, state.clone(), command_tx.clone(), |state| {
        state.set_source(DeviceKind::Leap, true)
    });
    connect_state_action(&leap_reset, state, command_tx, |state| {
        state.reset_leap_calibration()
    });
    stack.add_titled(
        &scroll_page(&calibration),
        Some("calibration"),
        "Calibration",
    );

    let diagnostics = page();
    diagnostics.append(&heading("Diagnostics", "title-1"));
    diagnostics.append(&body(
        "Scenario checks summarize behavior without making raw telemetry the primary interface.",
    ));
    diagnostics.append(&scenario_box);
    stack.add_titled(
        &scroll_page(&diagnostics),
        Some("diagnostics"),
        "Diagnostics",
    );

    GtkUi {
        window,
        stack,
        headline,
        guidance,
        mode,
        daemon_status,
        myo_status,
        myo_detail,
        leap_status,
        leap_detail,
        tracking_state,
        tracking_detail,
        leap_power,
        calibration_step,
        calibration_progress,
        leap_tracking_card,
        leap_unavailable_card,
        leap_unavailable_message,
        leap_enable,
        leap_actions,
        scenario_box,
        scenario_key: RefCell::new(String::new()),
    }
}

fn page() -> gtk::Box {
    let page = gtk::Box::new(Orientation::Vertical, 16);
    page.set_margin_top(24);
    page.set_margin_bottom(24);
    page.set_margin_start(24);
    page.set_margin_end(24);
    page
}

fn scroll_page(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    let clamp = adw::Clamp::builder().maximum_size(900).child(child).build();
    gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .hexpand(true)
        .vexpand(true)
        .child(&clamp)
        .build()
}

fn heading(text: &str, class: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_halign(Align::Start);
    label.set_wrap(true);
    label.add_css_class(class);
    label
}

fn body(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_halign(Align::Start);
    label.set_wrap(true);
    label.add_css_class("dim-label");
    label
}

fn value_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_halign(Align::End);
    label
}

fn metric_row(name: &str, value: &gtk::Label) -> gtk::Box {
    let row = gtk::Box::new(Orientation::Horizontal, 12);
    let name = gtk::Label::new(Some(name));
    name.set_halign(Align::Start);
    name.set_hexpand(true);
    row.append(&name);
    row.append(value);
    row
}

fn section(title: &str, rows: &[gtk::Box]) -> gtk::Box {
    let content = gtk::Box::new(Orientation::Vertical, 10);
    for row in rows {
        content.append(row);
    }
    grouped_card(title, content)
}

fn detail_card(title: &str, detail: &gtk::Label) -> gtk::Box {
    let content = gtk::Box::new(Orientation::Vertical, 4);
    content.append(detail);
    grouped_card(title, content)
}

fn grouped_card(title: &str, content: gtk::Box) -> gtk::Box {
    let group = adw::PreferencesGroup::builder().title(title).build();
    group.add(&card_surface(content));

    let wrapper = gtk::Box::new(Orientation::Vertical, 0);
    wrapper.append(&group);
    wrapper
}

fn card_surface(content: gtk::Box) -> gtk::Box {
    content.set_margin_top(CARD_INSET);
    content.set_margin_bottom(CARD_INSET);
    content.set_margin_start(CARD_INSET);
    content.set_margin_end(CARD_INSET);

    let card = gtk::Box::new(Orientation::Vertical, 0);
    card.add_css_class("card");
    card.append(&content);
    card
}

fn set_device_labels(
    overview: &OverviewViewModel,
    name: &str,
    status: &gtk::Label,
    detail: &gtk::Label,
) {
    if let Some(device) = overview.devices.iter().find(|device| device.name == name) {
        status.set_label(&device.status);
        detail.set_label(&device.detail);
    } else {
        status.set_label("Unavailable");
        detail.set_label("No device status received yet.");
    }
}

fn device_enabled(state: &GuiState, kind: DeviceKind) -> bool {
    state
        .devices
        .iter()
        .find(|device| device.kind == kind)
        .is_none_or(|device| device.state != DeviceState::Disabled)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CalibrationAvailability {
    Unknown,
    Off,
    Unavailable,
    Ready,
}

impl CalibrationAvailability {
    fn label(self) -> &'static str {
        match self {
            Self::Unknown => "Waiting",
            Self::Off => "Off",
            Self::Unavailable => "Unavailable",
            Self::Ready => "Connected",
        }
    }

    fn show_tracking(self) -> bool {
        self == Self::Ready
    }

    fn show_enable(self) -> bool {
        self == Self::Off
    }
}

fn leap_calibration_availability(state: &GuiState) -> CalibrationAvailability {
    match state
        .devices
        .iter()
        .find(|device| device.kind == DeviceKind::Leap)
    {
        None => CalibrationAvailability::Unknown,
        Some(device) if device.state == DeviceState::Disabled => CalibrationAvailability::Off,
        Some(device)
            if matches!(
                device.state,
                DeviceState::Connected | DeviceState::Streaming
            ) =>
        {
            CalibrationAvailability::Ready
        }
        Some(_) => CalibrationAvailability::Unavailable,
    }
}

fn calibration_availability_message(
    state: &GuiState,
    availability: CalibrationAvailability,
) -> String {
    match availability {
        CalibrationAvailability::Unknown => {
            "Waiting for Leap Motion status from the daemon.".into()
        }
        CalibrationAvailability::Off => {
            "Leap Motion support is off. Enable it to begin calibration.".into()
        }
        CalibrationAvailability::Unavailable => {
            let Some(device) = state
                .devices
                .iter()
                .find(|device| device.kind == DeviceKind::Leap)
            else {
                return "Leap Motion is not available yet.".into();
            };
            if device.message.trim().is_empty() {
                format!(
                    "Leap Motion support is enabled, but the daemon reports {}.",
                    device.state.as_str()
                )
            } else {
                format!(
                    "Leap Motion support is enabled, but the daemon reports {}: {}",
                    device.state.as_str(),
                    device.message
                )
            }
        }
        CalibrationAvailability::Ready => String::new(),
    }
}

fn calibration_progress_visible(step: LeapCalibrationStep, progress: f32) -> bool {
    step != LeapCalibrationStep::Idle || progress > 0.0
}

fn connect_state_action(
    button: &gtk::Button,
    state: Rc<RefCell<GuiState>>,
    command_tx: mpsc::Sender<Command>,
    action: impl Fn(&mut GuiState) -> Vec<Command> + 'static,
) {
    button.connect_clicked(move |_| {
        let commands = action(&mut state.borrow_mut());
        send_commands(&command_tx, commands);
    });
}

fn connect_commands(
    button: &gtk::Button,
    command_tx: mpsc::Sender<Command>,
    action: impl Fn() -> Vec<Command> + 'static,
) {
    button.connect_clicked(move |_| send_commands(&command_tx, action()));
}

fn send_commands(command_tx: &mpsc::Sender<Command>, commands: Vec<Command>) {
    for command in commands {
        if command_tx.try_send(command).is_err() {
            break;
        }
    }
}

fn spawn_ipc_bridge() -> (mpsc::Sender<Command>, std_mpsc::Receiver<Telemetry>) {
    let (command_tx, command_rx) = mpsc::channel(64);
    let (ui_tx, ui_rx) = std_mpsc::sync_channel(256);

    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().expect("create GTK IPC runtime");
        runtime.block_on(async move {
            let (telemetry_tx, mut telemetry_rx) = mpsc::channel(256);
            tokio::spawn(crate::gui::ipc_task::run_ipc_loop(
                ipc::default_socket_path(),
                command_rx,
                telemetry_tx,
            ));
            while let Some(telemetry) = telemetry_rx.recv().await {
                if ui_tx.send(telemetry).is_err() {
                    break;
                }
            }
        });
    });

    (command_tx, ui_rx)
}

fn start_telemetry_updates(
    state: Rc<RefCell<GuiState>>,
    ui: Rc<GtkUi>,
    telemetry_rx: std_mpsc::Receiver<Telemetry>,
) {
    glib::timeout_add_local(Duration::from_millis(33), move || {
        let mut changed = false;
        while let Ok(telemetry) = telemetry_rx.try_recv() {
            state.borrow_mut().apply_telemetry(telemetry);
            changed = true;
        }
        if changed {
            ui.refresh(&state.borrow());
        }
        glib::ControlFlow::Continue
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spatial::{DeviceStatus, LeapCalibrationStep};

    #[test]
    fn calibration_progress_is_hidden_while_idle_and_empty() {
        assert!(!calibration_progress_visible(
            LeapCalibrationStep::Idle,
            0.0
        ));
        assert!(calibration_progress_visible(
            LeapCalibrationStep::EmptyScene,
            0.0
        ));
    }

    #[test]
    fn leap_calibration_surfaces_require_a_connected_source() {
        let mut state = GuiState::new();
        let unknown = leap_calibration_availability(&state);
        assert!(!unknown.show_tracking());
        assert!(!unknown.show_enable());

        state.devices.push(DeviceStatus {
            kind: DeviceKind::Leap,
            state: DeviceState::Disabled,
            label: "Leap Motion".into(),
            message: String::new(),
            battery: None,
            quality: None,
        });
        let off = leap_calibration_availability(&state);
        assert_eq!(off, CalibrationAvailability::Off);
        assert!(!off.show_tracking());
        assert!(off.show_enable());

        state.devices[0].state = DeviceState::Hunting;
        let unavailable = leap_calibration_availability(&state);
        assert_eq!(unavailable, CalibrationAvailability::Unavailable);
        assert!(!unavailable.show_tracking());
        assert!(!unavailable.show_enable());

        state.devices[0].state = DeviceState::Streaming;
        let ready = leap_calibration_availability(&state);
        assert_eq!(ready, CalibrationAvailability::Ready);
        assert!(ready.show_tracking());
        assert!(!ready.show_enable());
    }
}
