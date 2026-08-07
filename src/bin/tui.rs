/// handrail-tui: terminal calibration UI for the handrail daemon.
///
/// Connects to the daemon's Unix capnp socket. Same role as the GTK4 GUI —
/// flip OperatingMode, watch IMU live, recenter, save config — but in a
/// keyboard-driven panel that's pleasant over SSH.
///
/// Keys:
///   q       quit
///   d       OperatingMode → Disabled (kill switch)
///   m       OperatingMode → Mouse
///   r       recenter
///   R       reset config to defaults
///   s       save config
///   v       vibrate the band (short)
///   e       toggle engagement-required (typing-safe gating)
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use handrail::{
    config::{
        CustomPoseBinding, GestureConfig, GyroAxis, ImuConfig, OperatingMode, PointingMode,
        PoseAction, PoseBindings,
    },
    ipc,
};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Gauge, Paragraph, Wrap};
use std::io;
use std::path::PathBuf;
use std::time::Duration;
use tokio::net::UnixStream;
use tokio::sync::mpsc;
use tokio_util::compat::{TokioAsyncReadCompatExt, TokioAsyncWriteCompatExt};

use ipc::{Command, ImuTelemetry, StatusTelemetry, Telemetry};

#[tokio::main]
async fn main() -> Result<()> {
    let socket_path = ipc::default_socket_path();
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    // Channel from input + IPC into the render loop.
    let (event_tx, mut event_rx) = mpsc::channel::<TuiEvent>(128);

    // Outbound commands → daemon. Filled in once IPC connects.
    let (cmd_tx, cmd_rx) = mpsc::channel::<Command>(32);

    // IPC pump task — keeps reconnecting on its own.
    {
        let event_tx = event_tx.clone();
        let socket_path = socket_path.clone();
        tokio::spawn(async move {
            ipc_pump(socket_path, event_tx, cmd_rx).await;
        });
    }

    // Keyboard input task — crossterm's polling is blocking, so spawn it on
    // a blocking thread.
    {
        let event_tx = event_tx.clone();
        std::thread::spawn(move || {
            loop {
                if event::poll(Duration::from_millis(100)).unwrap_or(false)
                    && let Ok(Event::Key(k)) = event::read()
                    && k.kind == KeyEventKind::Press
                {
                    let _ = event_tx.blocking_send(TuiEvent::Key(k.code, k.modifiers));
                }
            }
        });
    }

    let mut state = TuiState::new(socket_path);
    let res = run_loop(&mut terminal, &mut state, &mut event_rx, &cmd_tx).await;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    res
}

struct TuiState {
    socket_path: PathBuf,
    mode: OperatingMode,
    status: String,
    last_pose: String,
    /// Last observed raw hex of an unrecognised pose — pre-fills the "add"
    /// row so binding a newly-seen pose code is one keypress.
    last_unknown_hex: Option<u16>,
    last_imu: Option<ImuTelemetry>,
    /// Latest battery percent reported by the band.
    battery: Option<u8>,
    flash: Option<(String, std::time::Instant)>,
    quit: bool,

    /// Live config mirror — what we'll send back to the daemon when edited.
    imu: ImuConfig,
    bindings: PoseBindings,
    pose_hold_ms: u64,
    require_unlock: bool,
    safety_double_tap_disable: bool,
    /// Mirror of `GestureConfig.engagement_required`. When true, cursor
    /// motion is suppressed unless an EngagePointer-bound pose is held.
    engagement_required: bool,

    /// Editor-buffer for adding a custom pose binding.
    editing: bool,
    /// Which field within the editor has focus (0=hex, 1=name, 2=action).
    edit_field: u8,
    edit_hex: String,
    edit_name: String,
    edit_action: PoseAction,
}

impl TuiState {
    fn new(socket_path: PathBuf) -> Self {
        Self {
            socket_path,
            mode: OperatingMode::Disabled,
            status: "(connecting…)".into(),
            last_pose: "—".into(),
            last_unknown_hex: None,
            last_imu: None,
            battery: None,
            flash: None,
            quit: false,
            imu: ImuConfig::default(),
            bindings: PoseBindings::default(),
            pose_hold_ms: GestureConfig::default().pose_hold_ms,
            require_unlock: GestureConfig::default().require_unlock,
            safety_double_tap_disable: false,
            engagement_required: true,
            editing: false,
            edit_field: 0,
            edit_hex: String::new(),
            edit_name: String::new(),
            edit_action: PoseAction::None,
        }
    }

    fn flash(&mut self, msg: impl Into<String>) {
        self.flash = Some((msg.into(), std::time::Instant::now()));
    }

    fn apply_config_snapshot(&mut self, snapshot: ipc::ConfigSnapshotTelemetry) {
        self.imu = snapshot.imu;
        self.pose_hold_ms = snapshot.gestures.pose_hold_ms;
        self.require_unlock = snapshot.gestures.require_unlock;
        self.safety_double_tap_disable = snapshot.gestures.safety_double_tap_disable;
        self.engagement_required = snapshot.gestures.engagement_required;
        self.bindings = snapshot.gestures.bindings;
    }
}

enum TuiEvent {
    Key(KeyCode, KeyModifiers),
    Telemetry(Telemetry),
    Disconnected,
}

async fn run_loop(
    terminal: &mut Terminal<CrosstermBackend<io::Stdout>>,
    state: &mut TuiState,
    rx: &mut mpsc::Receiver<TuiEvent>,
    cmd_tx: &mpsc::Sender<Command>,
) -> Result<()> {
    while !state.quit {
        // Drain any pending events without blocking longer than ~50ms so the
        // gauge animations stay smooth even when nothing is happening.
        let timeout = Duration::from_millis(50);
        let event = tokio::time::timeout(timeout, rx.recv()).await;
        match event {
            Ok(Some(TuiEvent::Key(code, mods))) => {
                handle_key(state, code, mods, cmd_tx).await;
            }
            Ok(Some(TuiEvent::Telemetry(t))) => match t {
                Telemetry::Imu(i) => state.last_imu = Some(i),
                Telemetry::Pose(p) => {
                    state.last_pose = p.pose.clone();
                    if let Some(hex) = parse_pose_label_hex(&p.pose) {
                        state.last_unknown_hex = Some(hex);
                    }
                }
                Telemetry::Status(StatusTelemetry {
                    connected,
                    address,
                    message,
                }) => {
                    state.status = match (connected, address) {
                        (true, Some(a)) => format!("Myo {a} ({message})"),
                        (false, _) => format!("disconnected ({message})"),
                        (true, None) => format!("connected ({message})"),
                    };
                }
                Telemetry::Mode(m) => {
                    state.mode = m;
                    state.flash(format!("mode → {}", m));
                }
                Telemetry::Battery(level) => {
                    state.battery = Some(level);
                }
                Telemetry::DaemonStatus(_) => {}
                Telemetry::ConfigSnapshot(snapshot) => state.apply_config_snapshot(snapshot),
                Telemetry::Interaction(_) => {}
                Telemetry::RawTelemetry(_) => {}
            },
            Ok(Some(TuiEvent::Disconnected)) => {
                state.status = "(daemon socket disconnected, retrying…)".into();
            }
            Ok(None) => break, // channel closed
            Err(_) => {}       // tick
        }

        terminal.draw(|f| draw(f, state))?;
    }
    Ok(())
}

async fn handle_key(
    state: &mut TuiState,
    code: KeyCode,
    mods: KeyModifiers,
    cmd_tx: &mpsc::Sender<Command>,
) {
    if state.editing {
        handle_editor_key(state, code, mods, cmd_tx).await;
        return;
    }

    match (code, mods) {
        (KeyCode::Char('q'), _) | (KeyCode::Char('c'), KeyModifiers::CONTROL) => {
            state.quit = true;
        }
        (KeyCode::Char('d'), _) => {
            let _ = cmd_tx.send(Command::SetMode(OperatingMode::Disabled)).await;
            state.flash("→ Disabled");
        }
        (KeyCode::Char('m'), _) => {
            let _ = cmd_tx.send(Command::SetMode(OperatingMode::Mouse)).await;
            state.flash("→ Mouse");
        }
        (KeyCode::Char('r'), _) => {
            let _ = cmd_tx.send(Command::Recenter).await;
            state.flash("recenter");
        }
        (KeyCode::Char('s'), _) => {
            let _ = cmd_tx.send(Command::SaveConfig { path: None }).await;
            state.flash("save");
        }
        (KeyCode::Char('v'), _) => {
            let _ = cmd_tx
                .send(Command::Vibrate {
                    strength: "short".into(),
                })
                .await;
            state.flash("vibrate");
        }
        // Cycle gyro axes: x for X-axis, y for Y-axis, i/I to invert.
        (KeyCode::Char('x'), _) => {
            state.imu.gyro_x_axis = cycle_axis(state.imu.gyro_x_axis);
            push_imu(state, cmd_tx).await;
            state.flash(format!("cursor X ← {}", state.imu.gyro_x_axis));
        }
        (KeyCode::Char('y'), _) => {
            state.imu.gyro_y_axis = cycle_axis(state.imu.gyro_y_axis);
            push_imu(state, cmd_tx).await;
            state.flash(format!("cursor Y ← {}", state.imu.gyro_y_axis));
        }
        (KeyCode::Char('i'), _) => {
            state.imu.gyro_invert_x = !state.imu.gyro_invert_x;
            push_imu(state, cmd_tx).await;
            state.flash(format!("invert X = {}", state.imu.gyro_invert_x));
        }
        (KeyCode::Char('I'), _) => {
            state.imu.gyro_invert_y = !state.imu.gyro_invert_y;
            push_imu(state, cmd_tx).await;
            state.flash(format!("invert Y = {}", state.imu.gyro_invert_y));
        }
        // Toggle pointing mode quaternion / gyro.
        (KeyCode::Char('p'), _) => {
            state.imu.pointing_mode = next_pointing_mode(state.imu.pointing_mode);
            push_imu(state, cmd_tx).await;
            state.flash(format!("pointing = {:?}", state.imu.pointing_mode));
        }
        // Reset config to defaults (capital R; lowercase r is recenter).
        (KeyCode::Char('R'), _) => {
            state.imu = ImuConfig::default();
            let gestures = GestureConfig::default();
            state.bindings = gestures.bindings;
            state.pose_hold_ms = gestures.pose_hold_ms;
            state.require_unlock = gestures.require_unlock;
            state.safety_double_tap_disable = gestures.safety_double_tap_disable;
            state.engagement_required = gestures.engagement_required;
            push_imu(state, cmd_tx).await;
            push_gesture(state, cmd_tx).await;
            state.flash("reset to defaults");
        }
        // Toggle engagement-required (typing-safe gating).
        (KeyCode::Char('e'), _) => {
            state.engagement_required = !state.engagement_required;
            push_gesture(state, cmd_tx).await;
            state.flash(format!(
                "engagement_required = {}",
                state.engagement_required
            ));
        }
        // Open the custom-pose editor; pre-fill hex from last unknown pose if any.
        (KeyCode::Char('a'), _) => {
            state.editing = true;
            state.edit_field = 0;
            state.edit_hex = state
                .last_unknown_hex
                .map(|h| format!("{:#06x}", h))
                .unwrap_or_default();
            state.edit_name.clear();
            state.edit_action = PoseAction::None;
        }
        _ => {}
    }
}

async fn handle_editor_key(
    state: &mut TuiState,
    code: KeyCode,
    _mods: KeyModifiers,
    cmd_tx: &mpsc::Sender<Command>,
) {
    match code {
        KeyCode::Esc => {
            state.editing = false;
        }
        KeyCode::Tab => {
            state.edit_field = (state.edit_field + 1) % 3;
        }
        KeyCode::BackTab => {
            state.edit_field = (state.edit_field + 2) % 3;
        }
        KeyCode::Backspace => {
            match state.edit_field {
                0 => {
                    state.edit_hex.pop();
                }
                1 => {
                    state.edit_name.pop();
                }
                _ => {}
            };
        }
        KeyCode::Enter => {
            // Commit the new binding.
            if let Some(raw) = parse_hex_u16(&state.edit_hex) {
                let name = if state.edit_name.is_empty() {
                    format!("pose_{:#06x}", raw)
                } else {
                    state.edit_name.clone()
                };
                state.bindings.custom.push(CustomPoseBinding {
                    raw_hex: raw,
                    name,
                    action: state.edit_action,
                });
                push_gesture(state, cmd_tx).await;
                state.flash(format!("bound {:#06x}", raw));
                state.editing = false;
            } else {
                state.flash("invalid hex");
            }
        }
        KeyCode::Char(c) => match state.edit_field {
            0 if c.is_ascii_hexdigit() || c == 'x' || c == 'X' => state.edit_hex.push(c),
            1 if c.is_ascii_alphanumeric() || c == '_' || c == ' ' => state.edit_name.push(c),
            2 => {
                if matches!(c, ' ' | '\t' | 'n') {
                    state.edit_action = cycle_pose_action(state.edit_action);
                }
            }
            _ => {}
        },
        _ => {}
    }
    let _ = cmd_tx; // unused on Esc path
}

async fn push_imu(state: &TuiState, cmd_tx: &mpsc::Sender<Command>) {
    let _ = cmd_tx.send(Command::SetImuConfig(state.imu.clone())).await;
}

async fn push_gesture(state: &TuiState, cmd_tx: &mpsc::Sender<Command>) {
    let g = GestureConfig {
        pose_hold_ms: state.pose_hold_ms,
        require_unlock: state.require_unlock,
        safety_double_tap_disable: state.safety_double_tap_disable,
        engagement_required: state.engagement_required,
        bindings: state.bindings.clone(),
    };
    let _ = cmd_tx.send(Command::SetGestureConfig(g)).await;
}

fn cycle_axis(a: GyroAxis) -> GyroAxis {
    match a {
        GyroAxis::X => GyroAxis::Y,
        GyroAxis::Y => GyroAxis::Z,
        GyroAxis::Z => GyroAxis::X,
    }
}

fn next_pointing_mode(mode: PointingMode) -> PointingMode {
    match mode {
        PointingMode::CanvasGyro => PointingMode::CanvasGyroAutoLevel,
        PointingMode::CanvasGyroAutoLevel => PointingMode::AirPointer,
        PointingMode::AirPointer => PointingMode::ManualGyro,
        PointingMode::ManualGyro => PointingMode::CanvasGyro,
    }
}

fn cycle_pose_action(a: PoseAction) -> PoseAction {
    match a {
        PoseAction::None => PoseAction::LeftClick,
        PoseAction::LeftClick => PoseAction::RightClick,
        PoseAction::RightClick => PoseAction::MiddleClick,
        PoseAction::MiddleClick => PoseAction::LeftButtonHold,
        PoseAction::LeftButtonHold => PoseAction::ScrollUp,
        PoseAction::ScrollUp => PoseAction::ScrollDown,
        PoseAction::ScrollDown => PoseAction::Recenter,
        PoseAction::Recenter => PoseAction::EngagePointer,
        PoseAction::EngagePointer => PoseAction::None,
    }
}

fn parse_hex_u16(s: &str) -> Option<u16> {
    let t = s.trim();
    if let Some(stripped) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u16::from_str_radix(stripped, 16).ok()
    } else if t.chars().all(|c| c.is_ascii_hexdigit()) && !t.is_empty() && t.len() <= 4 {
        u16::from_str_radix(t, 16).ok()
    } else {
        t.parse().ok()
    }
}

/// Best-effort: extract a hex value from a pose label like "Custom(0x0400)".
fn parse_pose_label_hex(label: &str) -> Option<u16> {
    let i = label.find("0x")?;
    let rest = &label[i + 2..];
    let end = rest
        .find(|c: char| !c.is_ascii_hexdigit())
        .unwrap_or(rest.len());
    u16::from_str_radix(&rest[..end], 16).ok()
}

fn draw(f: &mut ratatui::Frame, state: &TuiState) {
    let area = f.area();
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
        .split(area);

    let left = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3), // header
            Constraint::Length(5), // mode + status
            Constraint::Length(7), // gyro bars
            Constraint::Length(4), // pose / cursor
            Constraint::Min(3),    // help
        ])
        .split(columns[0]);

    draw_header(f, state, left[0]);
    draw_mode(f, state, left[1]);
    draw_gyro(f, state, left[2]);
    draw_pose(f, state, left[3]);
    draw_help(f, state, left[4]);

    let right = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(6), // gyro mapping
            Constraint::Min(8),    // bindings list
            Constraint::Length(if state.editing { 7 } else { 0 }),
        ])
        .split(columns[1]);

    draw_gyro_map(f, state, right[0]);
    draw_bindings(f, state, right[1]);
    if state.editing {
        draw_editor(f, state, right[2]);
    }
}

fn draw_header(f: &mut ratatui::Frame, state: &TuiState, area: Rect) {
    let battery = match state.battery {
        Some(level) => {
            let bar = match level {
                91..=100 => "▮▮▮▮▮",
                71..=90 => "▮▮▮▮▯",
                51..=70 => "▮▮▮▯▯",
                31..=50 => "▮▮▯▯▯",
                11..=30 => "▮▯▯▯▯",
                _ => "▯▯▯▯▯",
            };
            format!("{bar} {level}%")
        }
        None => "battery —".into(),
    };
    let title = format!(
        "handrail  ·  battery: {battery}  ·  socket: {}",
        state.socket_path.display()
    );
    let p = Paragraph::new(title).block(Block::default().borders(Borders::BOTTOM));
    f.render_widget(p, area);
}

fn draw_mode(f: &mut ratatui::Frame, state: &TuiState, area: Rect) {
    let (label, color) = match state.mode {
        OperatingMode::Disabled => ("DISABLED", Color::Yellow),
        OperatingMode::Mouse => ("MOUSE", Color::Green),
    };
    let engaged = state.last_imu.as_ref().is_some_and(|i| i.engaged);
    let (engage_label, engage_color) = if !state.engagement_required {
        ("free", Color::DarkGray)
    } else if engaged {
        ("ENGAGED", Color::Green)
    } else {
        ("idle", Color::DarkGray)
    };
    let lines = vec![
        Line::from(vec![
            Span::styled("mode: ", Style::default()),
            Span::styled(
                label,
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ),
            Span::raw("    pointer: "),
            Span::styled(
                engage_label,
                Style::default()
                    .fg(engage_color)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(format!("status: {}", state.status)),
        Line::from(
            state
                .flash
                .as_ref()
                .map(|(s, _)| s.clone())
                .unwrap_or_default(),
        ),
    ];
    let p = Paragraph::new(lines)
        .block(Block::default().borders(Borders::ALL).title(" mode "))
        .wrap(Wrap { trim: true });
    f.render_widget(p, area);
}

fn draw_gyro(f: &mut ratatui::Frame, state: &TuiState, area: Rect) {
    let block = Block::default().borders(Borders::ALL).title(" IMU ");
    let inner = block.inner(area);
    f.render_widget(block, area);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(inner);

    let gyro = state
        .last_imu
        .as_ref()
        .map(|i| i.gyroscope)
        .unwrap_or([0.0, 0.0, 0.0]);

    for (idx, label) in ["gx", "gy", "gz"].iter().enumerate() {
        let v = gyro[idx];
        // Map ±400 deg/s to 0..100 ratio, centered at 50.
        let ratio = ((v / 800.0) + 0.5).clamp(0.0, 1.0);
        let g = Gauge::default()
            .block(Block::default().title(format!("{label} {v:>6.1}°/s")))
            .gauge_style(Style::default().fg(if v.abs() < 8.0 {
                Color::DarkGray
            } else {
                Color::Cyan
            }))
            .ratio(ratio as f64)
            .label("");
        f.render_widget(g, chunks[idx]);
    }
}

fn draw_pose(f: &mut ratatui::Frame, state: &TuiState, area: Rect) {
    let cursor = state
        .last_imu
        .as_ref()
        .map(|i| format!("Δ ({:>3}, {:>3}) px", i.dx, i.dy))
        .unwrap_or_else(|| "—".into());
    let lines = vec![
        Line::from(format!("last pose : {}", state.last_pose)),
        Line::from(format!("cursor    : {cursor}")),
    ];
    let p =
        Paragraph::new(lines).block(Block::default().borders(Borders::ALL).title(" telemetry "));
    f.render_widget(p, area);
}

fn draw_help(f: &mut ratatui::Frame, state: &TuiState, area: Rect) {
    let lines = if state.editing {
        vec![Line::from(
            "[Tab] field  [a-f0-9 / 0x] hex  [space] cycle action  [Enter] add  [Esc] cancel",
        )]
    } else {
        vec![
            Line::from(
                "[m] mouse  [d] disable  [r] recenter  [R] reset defaults  [s] save  [v] vibrate  [p] pointing  [q] quit",
            ),
            Line::from(
                "[x] cycle gyro X  [y] cycle gyro Y  [i/I] invert X/Y  [e] toggle engagement  [a] add custom pose binding",
            ),
        ]
    };
    let p = Paragraph::new(lines).block(Block::default().borders(Borders::TOP));
    f.render_widget(p, area);
}

fn draw_gyro_map(f: &mut ratatui::Frame, state: &TuiState, area: Rect) {
    let lines = vec![
        Line::from(format!("pointing : {:?}", state.imu.pointing_mode)),
        Line::from(format!(
            "cursor X ← gyro {} {}",
            state.imu.gyro_x_axis,
            if state.imu.gyro_invert_x {
                "(inverted)"
            } else {
                ""
            }
        )),
        Line::from(format!(
            "cursor Y ← gyro {} {}",
            state.imu.gyro_y_axis,
            if state.imu.gyro_invert_y {
                "(inverted)"
            } else {
                ""
            }
        )),
    ];
    let p = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" gyro mapping "),
    );
    f.render_widget(p, area);
}

fn draw_bindings(f: &mut ratatui::Frame, state: &TuiState, area: Rect) {
    let mut lines = vec![
        Line::from(format!("fist           → {}", state.bindings.fist)),
        Line::from(format!(
            "fingers spread → {}",
            state.bindings.fingers_spread
        )),
        Line::from(format!("wave in        → {}", state.bindings.wave_in)),
        Line::from(format!("wave out       → {}", state.bindings.wave_out)),
        Line::from(""),
        Line::from(Span::styled(
            "custom",
            Style::default().add_modifier(Modifier::BOLD),
        )),
    ];
    if state.bindings.custom.is_empty() {
        lines.push(Line::from("  (none — press [a] to add)"));
    } else {
        for c in &state.bindings.custom {
            lines.push(Line::from(format!(
                "  {:#06x} {:<18} → {}",
                c.raw_hex, c.name, c.action
            )));
        }
    }
    if let Some(h) = state.last_unknown_hex {
        lines.push(Line::from(""));
        lines.push(Line::from(format!(
            "last raw pose seen: {:#06x}  ([a] to bind)",
            h
        )));
    }

    // Warn loudly if engagement is required but no binding maps to
    // EngagePointer — otherwise the cursor will never move.
    let any_engage = std::iter::once(state.bindings.fist)
        .chain(std::iter::once(state.bindings.fingers_spread))
        .chain(std::iter::once(state.bindings.wave_in))
        .chain(std::iter::once(state.bindings.wave_out))
        .chain(state.bindings.custom.iter().map(|c| c.action))
        .any(|a| matches!(a, PoseAction::EngagePointer));
    if state.engagement_required && !any_engage {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "⚠  no EngagePointer binding — cursor will not move while engagement is required",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )));
    }
    let p = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" pose bindings "),
    );
    f.render_widget(p, area);
}

fn draw_editor(f: &mut ratatui::Frame, state: &TuiState, area: Rect) {
    let highlight = |idx: u8, label: &str, value: &str| {
        let style = if state.edit_field == idx {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Yellow)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        Line::from(vec![
            Span::raw(format!("{label:<8}: ")),
            Span::styled(value.to_string(), style),
        ])
    };

    let action_str = state.edit_action.to_string();
    let lines = vec![
        highlight(0, "hex", &state.edit_hex),
        highlight(1, "name", &state.edit_name),
        highlight(2, "action", &action_str),
        Line::from(""),
        Line::from("Tab cycles · Enter commits · Esc cancels"),
    ];
    let p = Paragraph::new(lines).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" add custom pose binding "),
    );
    f.render_widget(p, area);
}

async fn ipc_pump(
    socket_path: PathBuf,
    event_tx: mpsc::Sender<TuiEvent>,
    mut cmd_rx: mpsc::Receiver<Command>,
) {
    loop {
        match UnixStream::connect(&socket_path).await {
            Ok(stream) => {
                let (read_half, write_half) = stream.into_split();
                let mut reader = read_half.compat();
                let mut writer = write_half.compat_write();

                // Ask for an immediate snapshot.
                let req = ipc::build_command(&Command::RequestSnapshot);
                let _ = ipc::write_message(&mut writer, req).await;

                loop {
                    tokio::select! {
                        t = ipc::read_telemetry(&mut reader) => {
                            match t {
                                Ok(t) => {
                                    if event_tx.send(TuiEvent::Telemetry(t)).await.is_err() {
                                        return;
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                        cmd = cmd_rx.recv() => {
                            match cmd {
                                Some(c) => {
                                    let msg = ipc::build_command(&c);
                                    if ipc::write_message(&mut writer, msg).await.is_err() {
                                        break;
                                    }
                                }
                                None => return,
                            }
                        }
                    }
                }
                let _ = event_tx.send(TuiEvent::Disconnected).await;
            }
            Err(_) => {
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pointing_mode_cycle_visits_all_orientation_modes() {
        let (cmd_tx, mut cmd_rx) = mpsc::channel(8);
        let mut state = TuiState::new(PathBuf::from("/tmp/handrail-test.sock"));
        state.imu.pointing_mode = PointingMode::CanvasGyro;

        handle_key(&mut state, KeyCode::Char('p'), KeyModifiers::NONE, &cmd_tx).await;
        assert!(matches!(
            state.imu.pointing_mode,
            PointingMode::CanvasGyroAutoLevel
        ));
        assert!(matches!(
            cmd_rx.recv().await.unwrap(),
            Command::SetImuConfig(_)
        ));

        handle_key(&mut state, KeyCode::Char('p'), KeyModifiers::NONE, &cmd_tx).await;
        assert!(matches!(state.imu.pointing_mode, PointingMode::AirPointer));

        handle_key(&mut state, KeyCode::Char('p'), KeyModifiers::NONE, &cmd_tx).await;
        assert!(matches!(state.imu.pointing_mode, PointingMode::ManualGyro));

        handle_key(&mut state, KeyCode::Char('p'), KeyModifiers::NONE, &cmd_tx).await;
        assert!(matches!(state.imu.pointing_mode, PointingMode::CanvasGyro));
    }

    #[tokio::test]
    async fn config_snapshot_hydrates_tui_imu_before_mode_cycle() {
        let (cmd_tx, mut cmd_rx) = mpsc::channel(8);
        let mut state = TuiState::new(PathBuf::from("/tmp/handrail-test.sock"));
        let imu = ImuConfig {
            pointing_mode: PointingMode::ManualGyro,
            sensitivity: 0.37,
            gyro_gain_x: 1.23,
            ..Default::default()
        };

        state.apply_config_snapshot(ipc::ConfigSnapshotTelemetry {
            imu,
            gestures: GestureConfig::default(),
        });

        handle_key(&mut state, KeyCode::Char('p'), KeyModifiers::NONE, &cmd_tx).await;

        let Command::SetImuConfig(sent) = cmd_rx.recv().await.unwrap() else {
            panic!("expected SetImuConfig");
        };
        assert_eq!(sent.pointing_mode, PointingMode::CanvasGyro);
        assert_eq!(sent.sensitivity, 0.37);
        assert_eq!(sent.gyro_gain_x, 1.23);
    }

    #[tokio::test]
    async fn config_snapshot_hydrates_tui_gesture_before_pose_update() {
        let (cmd_tx, mut cmd_rx) = mpsc::channel(8);
        let mut state = TuiState::new(PathBuf::from("/tmp/handrail-test.sock"));
        let mut gestures = GestureConfig {
            pose_hold_ms: 240,
            require_unlock: true,
            safety_double_tap_disable: true,
            engagement_required: false,
            ..Default::default()
        };
        gestures.bindings.fist = PoseAction::RightClick;

        state.apply_config_snapshot(ipc::ConfigSnapshotTelemetry {
            imu: ImuConfig::default(),
            gestures,
        });

        handle_key(&mut state, KeyCode::Char('e'), KeyModifiers::NONE, &cmd_tx).await;

        let Command::SetGestureConfig(sent) = cmd_rx.recv().await.unwrap() else {
            panic!("expected SetGestureConfig");
        };
        assert_eq!(sent.pose_hold_ms, 240);
        assert!(sent.require_unlock);
        assert!(sent.safety_double_tap_disable);
        assert!(sent.engagement_required);
        assert_eq!(sent.bindings.fist, PoseAction::RightClick);
    }
}
