//! Trạng thái mẫu của từng trang trung tâm điều khiển: cho ảnh xem trước (`bar --preview-panel`) và
//! test vẽ lại.

use std::collections::HashMap;

use chrono::NaiveDate;

use crate::model::{self, clipboard::History, player::Player, system::System, tray::{MenuItem, TrayItem}};
use crate::ui::bar::Fonts;

use super::{ClipView, Composed, Extra, Page, PanelHit, Power, TabAction, Ui, compose};

/// Các trang có mẫu (giá trị của `--page`).
#[cfg(test)]
pub const PAGES: [&str; 23] = [
    "main",
    "hub",
    "hub-small",
    "hub-tray-3",
    "hub-tray-many",
    "hub-calendar",
    "wifi",
    "bt",
    "tray",
    "night",
    "clipboard",
    "clipboard-qr",
    "clipboard-edit",
    "clipboard-search",
    "display",
    "display-keep",
    "accent",
    "accent-edit",
    "accent-typed",
    "accent-tabs",
    "windows",
    "tab-menu",
    "tab-menu-side",
];

/// Mọi thứ bảng đọc khi dựng.
#[derive(Clone)]
pub struct Sample {
    pub sys: System,
    pub ui: Ui,
    pub clip: History,
    pub night: ipc::NightLight,
    pub tray: Vec<TrayItem>,
    pub menu: Vec<MenuItem>,
    pub player: Player,
    pub outputs: Vec<ipc::OutputInfo>,
    pub state: ipc::State,
    pub names: HashMap<String, String>,
    pub icons: HashMap<String, Option<ui_kit::Icon>>,
    /// Chiều cao phần thân khi là cột phải của bảng gộp.
    pub body: Option<f32>,
}

impl Sample {
    /// Mẫu của trang `page` (một trong [`PAGES`]; tên khác là trang chính).
    pub fn new(page: &str) -> Self {
        let mut sys = model::system::sample();
        let mut ui = Ui::default();
        let mut state = crate::ui::bar::sample_state();
        let mut tray = model::tray::sample_items();
        let body = page.starts_with("hub").then_some(if page == "hub-small" { 340.0 } else { 548.0 });
        match page {
            "hub" | "hub-small" => ui.hover = Some(PanelHit::DisplayOpen),
            "hub-tray-3" | "hub-tray-many" => {
                let want = if page == "hub-tray-3" { 6 } else { 9 };
                tray = tray.iter().cycle().take(want).cloned().collect();
                ui.confirm = Some(Power::Reboot);
            }
            "hub-calendar" => {
                ui.page = Page::Calendar;
                ui.month = 1;
                sys.busy = Some("Connecting to Home-5G…".into());
            }
            "tab-menu" => {
                ui.page = Page::TabMenu;
                ui.tab_menu = Some(6);
                ui.hover = Some(PanelHit::TabMenu(TabAction::Close));
            }
            // Menu của tab một cửa sổ trên màn hình phụ (`sample_state`: cửa sổ 9 trên HDMI-A-1).
            "tab-menu-side" => {
                ui.page = Page::TabMenu;
                ui.tab_menu = Some(9);
                ui.hover = Some(PanelHit::TabMenu(TabAction::Minimize));
            }
            "windows" => {
                ui.page = Page::Windows;
                ui.hover = Some(PanelHit::Window(5));
            }
            "display" => {
                ui.page = Page::Display;
                ui.hover = Some(PanelHit::DisplayResolution(0, 3840, 2160));
            }
            "display-keep" => {
                ui.page = Page::Display;
                ui.display_confirm = Some(12);
                ui.hover = Some(PanelHit::DisplayKeep);
            }
            "night" => {
                ui.page = Page::NightLight;
                ui.hover = Some(PanelHit::NightTemp);
            }
            "accent" => {
                ui.page = Page::Accent;
                ui.hover = Some(PanelHit::AccentPreset(2));
            }
            "accent-edit" => {
                ui.page = Page::Accent;
                ui.accent_input = Some("e85c".into());
            }
            "accent-typed" => {
                ui.page = Page::Accent;
                ui.accent_input = Some("3daee9".into());
                ui.hover = Some(PanelHit::AccentField);
            }
            "accent-tabs" => {
                ui.page = Page::Accent;
                state.desktop_tabs = ipc::DesktopTabs::Strip;
                ui.hover = Some(PanelHit::DesktopTabs(ipc::DesktopTabs::Slices));
            }
            "clipboard" => {
                ui.page = Page::Clipboard;
                ui.clip_query = String::new();
                ui.clip_selected = 1;
                ui.hover = Some(PanelHit::ClipItem(3));
            }
            "clipboard-qr" => {
                ui.page = Page::Clipboard;
                ui.clip_view = ClipView::Qr(5);
                ui.clip_note = Some("QR code copied as an image".into());
            }
            "clipboard-edit" => {
                ui.page = Page::Clipboard;
                ui.clip_view = ClipView::Edit;
                let text = "fn main() {\n    println!(\"hello\");\n}\n\nMột dòng chữ tiếng Việt rất dài để xem ô sửa tự ngắt dòng theo bề rộng khung như thế nào";
                let mut ed = model::editor::Editor::new(4, text.into());
                ed.cursor = 14;
                ui.clip_edit = Some(ed);
                ui.hover = Some(PanelHit::ClipEditSave);
            }
            "clipboard-search" => {
                ui.page = Page::Clipboard;
                ui.clip_query = "tieng".into();
                ui.clip_confirm_clear = true;
            }
            "wifi" => {
                ui.page = Page::Wifi;
                ui.password = Some(("TP-Link_5G".into(), 6));
                ui.hover = Some(PanelHit::Network(1));
                sys.busy = Some("Scanning for networks…".into());
            }
            "tray" => {
                ui.page = Page::Tray;
                ui.tray_key = Some(":1.20".into());
                ui.hover = Some(PanelHit::MenuItem(4));
            }
            "bt" => {
                ui.page = Page::Bluetooth;
                ui.hover = Some(PanelHit::Device(1));
                if let Some(bt) = sys.bluetooth.as_mut() {
                    bt.scanning = true;
                }
            }
            _ => {
                ui.hover = Some(PanelHit::WifiOpen);
                ui.confirm = Some(Power::PowerOff);
            }
        }
        Self {
            sys,
            ui,
            clip: model::clipboard::sample(),
            night: ipc::NightLight {
                available: true,
                enabled: true,
                active: true,
                temperature: 4500,
                schedule: Some(("17:16".into(), "06:21".into())),
                sun: true,
            },
            tray,
            menu: model::tray::sample_menu(),
            player: model::player::sample_player(),
            outputs: model::display::sample(),
            state,
            names: model::apps::name_map(&model::apps::sample_apps()),
            icons: HashMap::new(),
            body,
        }
    }

    pub fn compose(&self, fonts: &mut Fonts, today: NaiveDate, scale: f32) -> Composed {
        let extra = Extra {
            body: self.body,
            clip: &self.clip,
            clip_available: true,
            night: &self.night,
            outputs: &self.outputs,
            state: &self.state,
            names: &self.names,
            icons: &self.icons,
        };
        compose(fonts, &self.sys, &self.tray, Some(&self.menu), Some(&self.player), &extra, &self.ui, today, scale)
    }
}
