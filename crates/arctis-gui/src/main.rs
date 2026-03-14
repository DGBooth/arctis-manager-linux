use arctis_usb::{AncMode, Command, DeviceError, Headset, HeadsetEvent, SidetoneLevel};
use eframe::egui;
use std::sync::{Arc, Mutex};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

mod config;
use config::Config;

// ---------------------------------------------------------------------------
// Shared state
// ---------------------------------------------------------------------------

#[derive(Clone, Default)]
struct AppState {
    connection: ConnectionState,
    battery: Option<BatteryInfo>,
    chatmix: Option<ChatMixInfo>,
    saved_default_sink: Option<String>,
    anc_mode: AncMode,
    transparency_level: u8,
    sidetone: SidetoneLevel,
}

#[derive(Clone, Default, PartialEq)]
enum ConnectionState {
    #[default]
    Searching,
    Unlinked,
    Linked,
}

#[derive(Clone)]
struct BatteryInfo {
    headset: u8,
    bay: u8,
    charging: bool,
}

#[derive(Clone)]
struct ChatMixInfo {
    game: u8,
    chat: u8,
}

/// Commands sent from the UI/tray into the device loop.
enum DeviceCmd {
    SetAnc(AncMode),
    SetTransparencyLevel(u8),
    SetSidetone(SidetoneLevel),
}

// ---------------------------------------------------------------------------
// Audio control
// ---------------------------------------------------------------------------

fn set_sink_volume(sink: &str, pct: u8) {
    if sink.is_empty() { return; }
    let _ = std::process::Command::new("pactl")
        .args(["set-sink-volume", sink, &format!("{}%", pct)])
        .status();
}

fn apply_chatmix(game: u8, chat: u8, cfg: &Config) {
    set_sink_volume(&cfg.game_sink, game);
    set_sink_volume(&cfg.chat_sink, chat);
}

fn get_default_sink() -> Option<String> {
    let out = std::process::Command::new("pactl")
        .args(["get-default-sink"])
        .output()
        .ok()?;
    let s = String::from_utf8(out.stdout).ok()?;
    let s = s.trim().to_string();
    if s.is_empty() { None } else { Some(s) }
}

fn set_default_sink(sink: &str) {
    let _ = std::process::Command::new("pactl")
        .args(["set-default-sink", sink])
        .status();
}

const CHAT_SINK_NAME: &str = "arctis_chat";

/// Find the Arctis headset sink by scanning pactl output.
fn find_arctis_sink() -> Option<String> {
    let out = std::process::Command::new("pactl")
        .args(["list", "sinks", "short"])
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    for line in text.lines() {
        let name = line.split_whitespace().nth(1)?;
        let lower = name.to_lowercase();
        if lower.contains("arctis") || lower.contains("steelseries") {
            return Some(name.to_string());
        }
    }
    None
}

/// Returns true if the named sink already exists.
fn sink_exists(name: &str) -> bool {
    let Ok(out) = std::process::Command::new("pactl")
        .args(["list", "sinks", "short"])
        .output()
    else {
        return false;
    };
    let text = String::from_utf8(out.stdout).unwrap_or_default();
    text.lines()
        .filter_map(|l| l.split_whitespace().nth(1))
        .any(|n| n == name)
}

/// Ensure the virtual chat sink exists, creating it if necessary.
/// Returns true if the sink is ready.
fn ensure_chat_sink(game_sink: &str) -> bool {
    if sink_exists(CHAT_SINK_NAME) {
        return true;
    }
    std::process::Command::new("pactl")
        .args([
            "load-module",
            "module-virtual-sink",
            &format!("sink_name={CHAT_SINK_NAME}"),
            "sink_properties=device.description=Arctis\\ Chat",
            &format!("master={game_sink}"),
        ])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Auto-detect and configure sinks, creating the virtual chat sink if needed.
/// Saves config if anything was updated.
fn setup_sinks(config: &Arc<Mutex<Config>>) {
    let mut cfg = config.lock().unwrap();

    if cfg.game_sink.is_empty() {
        if let Some(sink) = find_arctis_sink() {
            cfg.game_sink = sink;
        }
    }

    if !cfg.game_sink.is_empty() {
        if ensure_chat_sink(&cfg.game_sink) && cfg.chat_sink.is_empty() {
            cfg.chat_sink = CHAT_SINK_NAME.to_string();
        }
        cfg.save();
    }
}

fn restore_sink(state: &Arc<Mutex<AppState>>) {
    if let Some(sink) = state.lock().unwrap().saved_default_sink.take() {
        set_default_sink(&sink);
    }
}

// ---------------------------------------------------------------------------
// System tray
// ---------------------------------------------------------------------------

enum TrayMsg {
    Show,
    Quit,
}

struct TrayState {
    tx: Sender<TrayMsg>,
    cmd_tx: Sender<DeviceCmd>,
    state: Arc<Mutex<AppState>>,
    connection: ConnectionState,
    anc_mode: AncMode,
    tooltip: String,
}

impl ksni::Tray for TrayState {
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![tray_icon_pixmap(&self.connection)]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.tooltip.clone(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.send(TrayMsg::Show);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;
        vec![
            StandardItem {
                label: "Show".into(),
                activate: Box::new(|this: &mut TrayState| {
                    let _ = this.tx.send(TrayMsg::Show);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            CheckmarkItem {
                label: "Off".into(),
                checked: self.anc_mode == AncMode::Off,
                activate: Box::new(|this: &mut TrayState| {
                    this.anc_mode = AncMode::Off;
                    let _ = this.cmd_tx.send(DeviceCmd::SetAnc(AncMode::Off));
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "ANC".into(),
                checked: self.anc_mode == AncMode::Anc,
                activate: Box::new(|this: &mut TrayState| {
                    this.anc_mode = AncMode::Anc;
                    let _ = this.cmd_tx.send(DeviceCmd::SetAnc(AncMode::Anc));
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Transparency".into(),
                checked: self.anc_mode == AncMode::Transparency,
                activate: Box::new(|this: &mut TrayState| {
                    this.anc_mode = AncMode::Transparency;
                    let _ = this.cmd_tx.send(DeviceCmd::SetAnc(AncMode::Transparency));
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit".into(),
                activate: Box::new(|this: &mut TrayState| {
                    restore_sink(&this.state);
                    let _ = this.tx.send(TrayMsg::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

fn tray_icon_pixmap(connection: &ConnectionState) -> ksni::Icon {
    let [r, g, b]: [u8; 3] = match connection {
        ConnectionState::Linked    => [80, 200, 80],
        ConnectionState::Unlinked  => [220, 180, 0],
        ConnectionState::Searching => [120, 120, 120],
    };
    let size: i32 = 22;
    let cx = size as f32 / 2.0;
    let cy = size as f32 / 2.0;
    let radius = size as f32 / 2.0 - 1.0;
    let mut data = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let i = ((y * size + x) * 4) as usize;
            if dx * dx + dy * dy <= radius * radius {
                data[i]     = 255;
                data[i + 1] = r;
                data[i + 2] = g;
                data[i + 3] = b;
            }
        }
    }
    ksni::Icon { width: size, height: size, data }
}

fn tray_tooltip(state: &AppState) -> String {
    match &state.connection {
        ConnectionState::Searching => "Arctis Nova Pro — searching".into(),
        ConnectionState::Unlinked  => "Arctis Nova Pro — headset off".into(),
        ConnectionState::Linked => match &state.battery {
            Some(bat) => {
                let charge = if bat.charging { " ⚡" } else { "" };
                format!("Arctis Nova Pro — {}%{} / bay {}%", bat.headset, charge, bat.bay)
            }
            None => "Arctis Nova Pro — connected".into(),
        },
    }
}

// ---------------------------------------------------------------------------
// Background device loop
// ---------------------------------------------------------------------------

/// Held in an Arc<Mutex<Option<…>>> so the device loop can request repaints
/// only while a window is actually open.
type CtxHolder = Arc<Mutex<Option<egui::Context>>>;

fn request_repaint(ctx_holder: &CtxHolder) {
    if let Some(ctx) = ctx_holder.lock().unwrap().as_ref() {
        ctx.request_repaint();
    }
}

fn update_tray(
    state: &AppState,
    tray_handle: &ksni::Handle<TrayState>,
    last: &mut Option<(ConnectionState, AncMode, String)>,
) {
    let tooltip = tray_tooltip(state);
    let changed = last.as_ref()
        .map(|(c, a, t)| c != &state.connection || a != &state.anc_mode || t != &tooltip)
        .unwrap_or(true);
    if changed {
        let conn     = state.connection.clone();
        let anc_mode = state.anc_mode;
        let tip      = tooltip.clone();
        tray_handle.update(|tray| {
            tray.connection = conn;
            tray.anc_mode   = anc_mode;
            tray.tooltip    = tip;
        });
        *last = Some((state.connection.clone(), state.anc_mode, tooltip));
    }
}

fn device_loop(
    state: Arc<Mutex<AppState>>,
    config: Arc<Mutex<Config>>,
    ctx_holder: CtxHolder,
    tray_handle: ksni::Handle<TrayState>,
    cmd_rx: std::sync::mpsc::Receiver<DeviceCmd>,
) {
    let mut tray_last: Option<(ConnectionState, AncMode, String)> = None;

    loop {
        let headset = match Headset::open() {
            Ok(h) => h,
            Err(DeviceError::NotFound) => {
                {
                    let mut s = state.lock().unwrap();
                    s.connection = ConnectionState::Searching;
                    s.chatmix    = None;
                    update_tray(&s, &tray_handle, &mut tray_last);
                }
                request_repaint(&ctx_holder);
                thread::sleep(Duration::from_secs(2));
                continue;
            }
            Err(_) => {
                thread::sleep(Duration::from_secs(2));
                continue;
            }
        };

        'link: loop {
            if !headset.probe_wireless_link() {
                {
                    let mut s = state.lock().unwrap();
                    s.connection = ConnectionState::Unlinked;
                    s.chatmix    = None;
                    update_tray(&s, &tray_handle, &mut tray_last);
                }
                request_repaint(&ctx_holder);
                thread::sleep(Duration::from_millis(500));
                continue 'link;
            }

            let _ = headset.send(&Command::EnableChatMix);
            let _ = headset.send(&Command::QueryBatteryStatus);
            let _ = headset.send(&Command::QueryTransparencyLevel);
            {
                let mut s = state.lock().unwrap();
                s.connection = ConnectionState::Linked;
                update_tray(&s, &tray_handle, &mut tray_last);
            }
            request_repaint(&ctx_holder);

            let game_sink = config.lock().unwrap().game_sink.clone();
            if !game_sink.is_empty() {
                let current = get_default_sink();
                if current.as_deref() != Some(game_sink.as_str()) {
                    state.lock().unwrap().saved_default_sink = current;
                    set_default_sink(&game_sink);
                }
            }

            let mut ticks: u32 = 0;
            loop {
                match headset.read_event() {
                    Ok(Some(HeadsetEvent::ChatMixChanged { game, chat })) => {
                        let cfg = config.lock().unwrap().clone();
                        apply_chatmix(game, chat, &cfg);
                        state.lock().unwrap().chatmix = Some(ChatMixInfo { game, chat });
                        request_repaint(&ctx_holder);
                    }

                    Ok(Some(HeadsetEvent::BatteryStatus { headset: h, bay: b, charging })) => {
                        let mut s = state.lock().unwrap();
                        s.battery = Some(BatteryInfo {
                            headset: (h as u16 * 100 / 8) as u8,
                            bay:     (b as u16 * 100 / 8) as u8,
                            charging,
                        });
                        update_tray(&s, &tray_handle, &mut tray_last);
                        request_repaint(&ctx_holder);
                    }

                    Ok(Some(HeadsetEvent::SidetoneChanged(level))) => {
                        state.lock().unwrap().sidetone = level;
                        request_repaint(&ctx_holder);
                    }

                    Ok(Some(HeadsetEvent::AncModeChanged(mode))) => {
                        let mut s = state.lock().unwrap();
                        s.anc_mode = mode;
                        update_tray(&s, &tray_handle, &mut tray_last);
                        request_repaint(&ctx_holder);
                    }

                    Ok(Some(HeadsetEvent::TransparencyLevel(level))) => {
                        state.lock().unwrap().transparency_level = level;
                        request_repaint(&ctx_holder);
                    }

                    Ok(Some(HeadsetEvent::WirelessStatus { linked: false })) => {
                        restore_sink(&state);
                        let mut s = state.lock().unwrap();
                        s.connection         = ConnectionState::Unlinked;
                        s.battery            = None;
                        s.chatmix            = None;
                        s.anc_mode           = AncMode::Off;
                        s.transparency_level = 0;
                        s.sidetone           = SidetoneLevel::Off;
                        update_tray(&s, &tray_handle, &mut tray_last);
                        request_repaint(&ctx_holder);
                        break;
                    }

                    Ok(Some(_)) => {}

                    Ok(None) => {
                        ticks += 1;
                        if ticks % 300 == 0 {
                            let _ = headset.send(&Command::QueryBatteryStatus);
                        }
                        while let Ok(cmd) = cmd_rx.try_recv() {
                            match cmd {
                                DeviceCmd::SetAnc(mode) => {
                                    let _ = headset.send(&Command::SetAncMode(mode));
                                    let mut s = state.lock().unwrap();
                                    s.anc_mode = mode;
                                    update_tray(&s, &tray_handle, &mut tray_last);
                                    request_repaint(&ctx_holder);
                                }
                                DeviceCmd::SetTransparencyLevel(level) => {
                                    let _ = headset.send(&Command::SetTransparencyLevel(level));
                                    state.lock().unwrap().transparency_level = level;
                                    request_repaint(&ctx_holder);
                                }
                                DeviceCmd::SetSidetone(level) => {
                                    let _ = headset.send(&Command::SetSidetone(level));
                                    state.lock().unwrap().sidetone = level;
                                    request_repaint(&ctx_holder);
                                }
                            }
                        }
                    }

                    Err(_) => {
                        restore_sink(&state);
                        let mut s = state.lock().unwrap();
                        s.connection = ConnectionState::Searching;
                        s.battery    = None;
                        s.chatmix    = None;
                        update_tray(&s, &tray_handle, &mut tray_last);
                        request_repaint(&ctx_holder);
                        break 'link;
                    }
                }
            }
        }

        thread::sleep(Duration::from_millis(500));
    }
}

// ---------------------------------------------------------------------------
// GUI — pure display, no tray interaction
// ---------------------------------------------------------------------------

struct ArctisApp {
    state: Arc<Mutex<AppState>>,
    config: Arc<Mutex<Config>>,
    cmd_tx: Sender<DeviceCmd>,
    edit_game_sink: String,
    edit_chat_sink: String,
}

impl ArctisApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        state: Arc<Mutex<AppState>>,
        config: Arc<Mutex<Config>>,
        cmd_tx: Sender<DeviceCmd>,
    ) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let cfg = config.lock().unwrap().clone();
        Self {
            state,
            config,
            cmd_tx,
            edit_game_sink: cfg.game_sink,
            edit_chat_sink: cfg.chat_sink,
        }
    }
}

impl eframe::App for ArctisApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let state = self.state.lock().unwrap().clone();

        let panel_resp = egui::TopBottomPanel::top("content").show(ctx, |ui| {
            ui.heading("Arctis Nova Pro Wireless");
            ui.separator();

            let (dot_color, status_text) = match state.connection {
                ConnectionState::Searching => (egui::Color32::GRAY,   "Searching..."),
                ConnectionState::Unlinked  => (egui::Color32::YELLOW, "Headset off"),
                ConnectionState::Linked    => (egui::Color32::GREEN,  "Connected"),
            };
            ui.colored_label(dot_color, format!("⬤  {}", status_text));

            if let Some(bat) = &state.battery {
                ui.add_space(8.0);
                ui.label("Headset");
                battery_bar(ui, bat.headset, bat.charging);
                ui.add_space(4.0);
                ui.label("Charging bay");
                battery_bar(ui, bat.bay, false);
            }

            if let Some(cm) = &state.chatmix {
                ui.add_space(8.0);
                ui.separator();
                chatmix_display(ui, cm.game, cm.chat);
            }

            if state.connection == ConnectionState::Linked {
                ui.add_space(8.0);
                ui.separator();
                ui.label("Noise control");
                ui.horizontal(|ui| {
                    for (label, mode) in [
                        ("Off",          AncMode::Off),
                        ("ANC",          AncMode::Anc),
                        ("Transparency", AncMode::Transparency),
                    ] {
                        if ui.selectable_label(state.anc_mode == mode, label).clicked() {
                            let _ = self.cmd_tx.send(DeviceCmd::SetAnc(mode));
                        }
                    }
                });

                if state.anc_mode == AncMode::Transparency {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Level");
                        let mut level = state.transparency_level.clamp(1, 10);
                        let resp = ui.add(
                            egui::Slider::new(&mut level, 1..=10).show_value(true),
                        );
                        if resp.changed() {
                            let _ = self.cmd_tx.send(DeviceCmd::SetTransparencyLevel(level));
                        }
                    });
                }

                ui.add_space(8.0);
                ui.separator();
                ui.label("Sidetone");
                ui.horizontal(|ui| {
                    for (label, level) in [
                        ("Off",    SidetoneLevel::Off),
                        ("Low",    SidetoneLevel::Low),
                        ("Medium", SidetoneLevel::Medium),
                        ("High",   SidetoneLevel::High),
                    ] {
                        if ui.selectable_label(state.sidetone == level, label).clicked() {
                            let _ = self.cmd_tx.send(DeviceCmd::SetSidetone(level));
                        }
                    }
                });
            }

            ui.add_space(8.0);
            ui.separator();
            ui.collapsing("⚙ Sink settings", |ui| {
                ui.label("Game sink:");
                ui.text_edit_singleline(&mut self.edit_game_sink);
                ui.add_space(4.0);
                ui.label("Chat sink:");
                ui.text_edit_singleline(&mut self.edit_chat_sink);
                ui.add_space(6.0);
                if ui.button("Save").clicked() {
                    let new_cfg = Config {
                        game_sink: self.edit_game_sink.trim().to_string(),
                        chat_sink: self.edit_chat_sink.trim().to_string(),
                    };
                    new_cfg.save();
                    *self.config.lock().unwrap() = new_cfg;
                }
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(
                        "Sinks are detected automatically on launch.\n\
                         Override here if auto-detection picks the wrong device.",
                    )
                    .weak()
                    .small(),
                );
            });
        });

        // Consume remaining space (required after TopBottomPanel).
        egui::CentralPanel::default().show(ctx, |_| {});

        // Resize window to exactly fit content.
        let content_height = panel_resp.response.rect.height();
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(
            egui::vec2(280.0, content_height),
        ));

        ctx.request_repaint_after(Duration::from_secs(1));
    }
}

fn battery_bar(ui: &mut egui::Ui, pct: u8, charging: bool) {
    let color = match pct {
        0..=20  => egui::Color32::RED,
        21..=50 => egui::Color32::YELLOW,
        _       => egui::Color32::GREEN,
    };
    let label = if charging { format!("{}% ⚡", pct) } else { format!("{}%", pct) };
    ui.add(
        egui::ProgressBar::new(pct as f32 / 100.0)
            .desired_width(200.0)
            .fill(color)
            .text(label),
    );
}

fn chatmix_display(ui: &mut egui::Ui, game: u8, chat: u8) {
    ui.label("ChatMix");
    let balance = 0.5 + (chat as f32 - game as f32) / 200.0;
    ui.horizontal(|ui| {
        ui.label("🎮");
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(180.0, 14.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, 4.0, egui::Color32::from_gray(55));
        let x = rect.left() + rect.width() * balance;
        painter.circle_filled(egui::pos2(x, rect.center().y), 7.0, egui::Color32::WHITE);
        ui.label("💬");
    });
    ui.label(egui::RichText::new(format!("Game {}%   Chat {}%", game, chat)).small());
}

// ---------------------------------------------------------------------------
// Entry point
// ---------------------------------------------------------------------------

fn open_window(
    state: Arc<Mutex<AppState>>,
    config: Arc<Mutex<Config>>,
    ctx_holder: CtxHolder,
    cmd_tx: Sender<DeviceCmd>,
) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Arctis Nova Pro")
            .with_inner_size([280.0, 120.0])
            .with_resizable(false),
        run_and_return: true,
        ..Default::default()
    };

    eframe::run_native(
        "Arctis Nova Pro",
        options,
        Box::new(move |cc| {
            *ctx_holder.lock().unwrap() = Some(cc.egui_ctx.clone());
            Ok(Box::new(ArctisApp::new(cc, state, config, cmd_tx)))
        }),
    )
}

fn main() {
    let config = Arc::new(Mutex::new(Config::load()));
    setup_sinks(&config);

    let state = Arc::new(Mutex::new(AppState::default()));
    let ctx_holder: CtxHolder = Arc::new(Mutex::new(None));

    let (tray_tx, tray_rx)  = mpsc::channel::<TrayMsg>();
    let (cmd_tx, cmd_rx)    = mpsc::channel::<DeviceCmd>();

    let tray_service = ksni::TrayService::new(TrayState {
        tx:         tray_tx,
        cmd_tx:     cmd_tx.clone(),
        state:      Arc::clone(&state),
        connection: ConnectionState::Searching,
        anc_mode:   AncMode::Off,
        tooltip:    "Arctis Nova Pro — searching".into(),
    });
    let tray_handle = tray_service.handle();
    tray_service.spawn();

    {
        let state      = Arc::clone(&state);
        let config     = Arc::clone(&config);
        let ctx_holder = Arc::clone(&ctx_holder);
        thread::spawn(move || device_loop(state, config, ctx_holder, tray_handle, cmd_rx));
    }

    // Wait for tray "Show" before opening the window.
    loop {
        match tray_rx.recv() {
            Ok(TrayMsg::Show) => {}
            Ok(TrayMsg::Quit) | Err(_) => break,
        }

        // Clear any stale context from the previous window instance.
        *ctx_holder.lock().unwrap() = None;

        let _ = open_window(
            Arc::clone(&state),
            Arc::clone(&config),
            Arc::clone(&ctx_holder),
            cmd_tx.clone(),
        );

        // Window closed — clear context so device loop stops requesting repaints.
        *ctx_holder.lock().unwrap() = None;
    }

    restore_sink(&state);
}
