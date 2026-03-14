use arctis_usb::{Command, DeviceError, Headset, HeadsetEvent};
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
    state: Arc<Mutex<AppState>>,
    connection: ConnectionState,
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
    last: &mut (ConnectionState, String),
) {
    let tooltip = tray_tooltip(state);
    if state.connection != last.0 || tooltip != last.1 {
        let conn = state.connection.clone();
        let tip  = tooltip.clone();
        tray_handle.update(|tray| {
            tray.connection = conn;
            tray.tooltip    = tip;
        });
        last.0 = state.connection.clone();
        last.1 = tooltip;
    }
}

fn device_loop(
    state: Arc<Mutex<AppState>>,
    config: Arc<Mutex<Config>>,
    ctx_holder: CtxHolder,
    tray_handle: ksni::Handle<TrayState>,
) {
    let mut tray_last: (ConnectionState, String) =
        (ConnectionState::Searching, String::new());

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

                    Ok(Some(HeadsetEvent::WirelessStatus { linked: false })) => {
                        restore_sink(&state);
                        let mut s = state.lock().unwrap();
                        s.connection = ConnectionState::Unlinked;
                        s.chatmix    = None;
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
    edit_game_sink: String,
    edit_chat_sink: String,
}

impl ArctisApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        state: Arc<Mutex<AppState>>,
        config: Arc<Mutex<Config>>,
    ) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let cfg = config.lock().unwrap().clone();
        Self {
            state,
            config,
            edit_game_sink: cfg.game_sink,
            edit_chat_sink: cfg.chat_sink,
        }
    }
}

impl eframe::App for ArctisApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let state = self.state.lock().unwrap().clone();

        egui::CentralPanel::default().show(ctx, |ui| {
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
                    egui::RichText::new("Run 'pactl list sinks short' to find sink names.")
                        .weak()
                        .small(),
                );
            });
        });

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
) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Arctis Nova Pro")
            .with_inner_size([280.0, 320.0])
            .with_resizable(false),
        run_and_return: true,
        ..Default::default()
    };

    eframe::run_native(
        "Arctis Nova Pro",
        options,
        Box::new(move |cc| {
            *ctx_holder.lock().unwrap() = Some(cc.egui_ctx.clone());
            Ok(Box::new(ArctisApp::new(cc, state, config)))
        }),
    )
}

fn main() {
    let config     = Arc::new(Mutex::new(Config::load()));
    let state      = Arc::new(Mutex::new(AppState::default()));
    let ctx_holder: CtxHolder = Arc::new(Mutex::new(None));

    let (tray_tx, tray_rx) = mpsc::channel::<TrayMsg>();

    let tray_service = ksni::TrayService::new(TrayState {
        tx:         tray_tx,
        state:      Arc::clone(&state),
        connection: ConnectionState::Searching,
        tooltip:    "Arctis Nova Pro — searching".into(),
    });
    let tray_handle = tray_service.handle();
    tray_service.spawn();

    {
        let state      = Arc::clone(&state);
        let config     = Arc::clone(&config);
        let ctx_holder = Arc::clone(&ctx_holder);
        thread::spawn(move || device_loop(state, config, ctx_holder, tray_handle));
    }

    // Show window immediately on first launch, then loop waiting for tray "Show".
    let mut first = true;
    loop {
        if !first {
            match tray_rx.recv() {
                Ok(TrayMsg::Show) => {}
                Ok(TrayMsg::Quit) | Err(_) => break,
            }
        }
        first = false;

        // Clear any stale context from the previous window instance.
        *ctx_holder.lock().unwrap() = None;

        let _ = open_window(
            Arc::clone(&state),
            Arc::clone(&config),
            Arc::clone(&ctx_holder),
        );

        // Window closed — clear context so device loop stops requesting repaints.
        *ctx_holder.lock().unwrap() = None;
    }

    restore_sink(&state);
}
