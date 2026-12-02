//! The user interface (egui): compact toolbar, device menus, settings,
//! diagnostics, on-screen keyboard, paste dialog, notifications and the
//! status overlays drawn over the video.

use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Align, Align2, Color32, CornerRadius, Layout, RichText, Stroke, Ui, Vec2};
use kvm_core::ch9329::{AcpiKey, MediaKey};
use kvm_core::coords::{ScaleMode, View};
use kvm_core::hid::MouseMode;
use kvm_core::identity::{known_uart_bridge, SerialDeviceRef, VideoDeviceRef};
use kvm_core::keys::{self, Usage};
use kvm_core::layout::Layout as KbLayout;
use kvm_core::macros::{self, Macro};
use kvm_core::modmap::ModifierMapping;
use kvm_core::release::ReleaseShortcut;
use kvm_core::settings::{Profile, Settings, Theme};
use kvm_hid::{HidStatus, LinkState};
use kvm_video::pipeline::VideoStatus;
use kvm_video::{Mode, VideoFrame, VideoState};
use parking_lot::Mutex;

use crate::app::{Grab, Stats};
use crate::icons::{self, Icon};

#[derive(Debug, Clone)]
pub enum Action {
    ToggleFullscreen,
    SetAlwaysOnTop(bool),
    Screenshot,
    ToggleRecording,
    SelectSerial(SerialDeviceRef),
    DisconnectSerial,
    RescanSerial,
    SelectVideo(VideoDeviceRef),
    SelectMode(Option<Mode>),
    RescanVideo,
    RestartVideo,
    StopVideo,
    Chord(String),
    RunMacro(usize),
    TypeText(String),
    PasteClipboard,
    CancelJob,
    ReleaseAll,
    #[allow(dead_code)]
    OskKey(Usage, bool),
    Media(MediaKey),
    Acpi(AcpiKey),
    SetMouseMode(MouseMode),
    SettingsChanged,
    VideoSettingsChanged,
    AudioChanged,
    RestartAudio,
    ConfigureBaud(u32),
    FactoryReset,
    ReadChipConfig,
    NewWindow,
    OpenPath(std::path::PathBuf),
    OpenScreenshots,
    OpenRecordings,
    Zoom(f64),
    ZoomReset,
    ApplyProfile(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    General,
    Video,
    Input,
    Controller,
    Audio,
    Macros,
    Profiles,
    Diagnostics,
    About,
}

pub struct UiState {
    pub settings_open: bool,
    pub tab: Tab,
    pub osk_open: bool,
    pub paste_open: bool,
    pub paste_text: String,
    pub toasts: Vec<(String, Instant)>,
    pub hid: HidStatus,
    pub video: VideoStatus,
    #[cfg(feature = "audio")]
    pub audio: Option<(kvm_audio::AudioStatus, f32)>,
    pub last_frame: Option<VideoFrame>,
    pub background_result: Arc<Mutex<Option<String>>>,
    pub reveal_toolbar: bool,
    pub capture_hint_until: Option<Instant>,
    pub spawned_sessions: Vec<u32>,
    osk_mods: u8,
    confirm: Option<(String, String, Action)>,
    audio_inputs: Vec<String>,
    audio_outputs: Vec<String>,
    baud_choice: u32,
    new_profile_name: String,
    macro_errors: Vec<Option<String>>,
}

impl UiState {
    pub fn new(s: &Settings) -> Self {
        Self {
            settings_open: false,
            tab: Tab::General,
            osk_open: false,
            paste_open: false,
            paste_text: String::new(),
            toasts: Vec::new(),
            hid: HidStatus::default(),
            video: VideoStatus::default(),
            #[cfg(feature = "audio")]
            audio: None,
            last_frame: None,
            background_result: Arc::new(Mutex::new(None)),
            reveal_toolbar: false,
            capture_hint_until: None,
            spawned_sessions: Vec::new(),
            osk_mods: 0,
            confirm: None,
            audio_inputs: Vec::new(),
            audio_outputs: Vec::new(),
            baud_choice: if s.hid.baud == 9600 { 115_200 } else { 9600 },
            new_profile_name: String::new(),
            macro_errors: Vec::new(),
        }
    }

    pub fn toast(&mut self, msg: String) {
        log::info!("notice: {msg}");
        self.toasts.retain(|(m, _)| *m != msg);
        self.toasts.push((msg, Instant::now()));
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }
}

/// Everything the UI may read or change during one frame.
pub struct Frame<'a> {
    pub settings: &'a mut Settings,
    pub ui: &'a mut UiState,
    pub view: &'a mut View,
    pub capture_active: bool,
    pub capture_grab: Grab,
    pub keyboard_grab: Option<&'static str>,
    pub virtual_pointer: Option<(f64, f64)>,
    pub fullscreen: bool,
    pub demo: bool,
    pub stats: &'a Stats,
    #[allow(dead_code)]
    pub pointer: Option<(f64, f64)>,
    pub video_size: Option<(u32, u32)>,
    pub has_video: bool,
    pub gpu: Option<String>,
    pub actions: &'a mut Vec<Action>,
    /// The free area for the video, in points.
    pub viewport_out: Option<egui::Rect>,
}

// ----- style ------------------------------------------------------------

const ACCENT: Color32 = Color32::from_rgb(0x4C, 0x8D, 0xFF);
const OK: Color32 = Color32::from_rgb(0x32, 0xD1, 0x74);
const WARN: Color32 = Color32::from_rgb(0xFF, 0xB0, 0x2E);
const ERR: Color32 = Color32::from_rgb(0xFF, 0x52, 0x52);
const IDLE: Color32 = Color32::from_rgb(0x8A, 0x90, 0x9A);

pub const SEMIBOLD: &str = "semibold";

fn semibold() -> egui::FontFamily {
    egui::FontFamily::Name(SEMIBOLD.into())
}

/// Bundled fonts only (no system fonts): Inter for the interface, Hack for
/// monospace and as a symbol fallback.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "Inter".into(),
        Arc::new(egui::FontData::from_static(include_bytes!(
            "../assets/fonts/Inter-Regular.ttf"
        ))),
    );
    fonts.font_data.insert(
        "Inter-SemiBold".into(),
        Arc::new(egui::FontData::from_static(include_bytes!(
            "../assets/fonts/Inter-SemiBold.ttf"
        ))),
    );
    let prop = fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default();
    prop.insert(0, "Inter".into());
    if !prop.iter().any(|f| f == "Hack") {
        prop.push("Hack".into());
    }
    let mut bold = vec!["Inter-SemiBold".to_string(), "Inter".to_string()];
    bold.extend(
        fonts
            .families
            .get(&egui::FontFamily::Proportional)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .skip(1),
    );
    fonts.families.insert(semibold(), bold);
    ctx.set_fonts(fonts);
}

/// Colours that are not part of egui's visuals.
#[derive(Clone, Copy)]
struct Palette {
    chrome: Color32,
    raised: Color32,
    hover: Color32,
    border: Color32,
    muted: Color32,
}

fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            chrome: Color32::from_rgb(0x14, 0x16, 0x1A),
            raised: Color32::from_rgb(0x20, 0x23, 0x29),
            hover: Color32::from_rgb(0x2A, 0x2E, 0x36),
            border: Color32::from_rgb(0x2B, 0x2F, 0x37),
            muted: Color32::from_rgb(0x8F, 0x96, 0xA1),
        }
    } else {
        Palette {
            chrome: Color32::from_rgb(0xF5, 0xF6, 0xF8),
            raised: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            hover: Color32::from_rgb(0xE8, 0xEB, 0xEF),
            border: Color32::from_rgb(0xDD, 0xE1, 0xE6),
            muted: Color32::from_rgb(0x6B, 0x72, 0x7D),
        }
    }
}

fn pal(ui: &Ui) -> Palette {
    palette(ui.visuals().dark_mode)
}

pub fn apply_style(ctx: &egui::Context, dark: bool) {
    let p = palette(dark);
    let mut v = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.selection.bg_fill = ACCENT.linear_multiply(if dark { 0.45 } else { 0.25 });
    v.selection.stroke = Stroke::new(1.0, if dark { Color32::WHITE } else { ACCENT });
    v.hyperlink_color = ACCENT;
    v.panel_fill = p.chrome;
    v.window_fill = if dark {
        Color32::from_rgb(0x1A, 0x1D, 0x22)
    } else {
        Color32::WHITE
    };
    v.faint_bg_color = if dark {
        Color32::from_rgb(0x1E, 0x21, 0x27)
    } else {
        Color32::from_rgb(0xF4, 0xF5, 0xF7)
    };
    v.extreme_bg_color = if dark {
        Color32::from_rgb(0x0F, 0x11, 0x14)
    } else {
        Color32::from_rgb(0xF0, 0xF2, 0xF5)
    };
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.window_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 28,
        spread: 0,
        color: Color32::from_black_alpha(if dark { 110 } else { 40 }),
    };
    v.popup_shadow = egui::epaint::Shadow {
        offset: [0, 6],
        blur: 18,
        spread: 0,
        color: Color32::from_black_alpha(if dark { 100 } else { 36 }),
    };
    let text = if dark {
        Color32::from_rgb(0xE7, 0xE9, 0xEC)
    } else {
        Color32::from_rgb(0x1F, 0x23, 0x29)
    };
    let w = &mut v.widgets;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, text);
    w.inactive.weak_bg_fill = p.raised;
    w.inactive.bg_fill = p.raised;
    w.inactive.bg_stroke = Stroke::new(1.0, p.border);
    w.inactive.fg_stroke = Stroke::new(1.0, text);
    w.hovered.weak_bg_fill = p.hover;
    w.hovered.bg_fill = p.hover;
    w.hovered.bg_stroke = Stroke::new(1.0, p.border);
    w.hovered.fg_stroke = Stroke::new(1.0, text);
    w.hovered.expansion = 0.0;
    w.active.weak_bg_fill = p.hover;
    w.active.bg_fill = p.hover;
    w.active.bg_stroke = Stroke::new(1.0, ACCENT);
    w.active.expansion = 0.0;
    w.open.weak_bg_fill = p.hover;
    w.open.bg_fill = p.hover;
    for s in [
        &mut w.noninteractive,
        &mut w.inactive,
        &mut w.hovered,
        &mut w.active,
        &mut w.open,
    ] {
        s.corner_radius = CornerRadius::same(7);
    }
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        use egui::{FontFamily, FontId, TextStyle};
        s.text_styles = [
            (
                TextStyle::Small,
                FontId::new(11.0, FontFamily::Proportional),
            ),
            (TextStyle::Body, FontId::new(13.0, FontFamily::Proportional)),
            (
                TextStyle::Button,
                FontId::new(13.0, FontFamily::Proportional),
            ),
            (TextStyle::Heading, FontId::new(17.0, semibold())),
            (
                TextStyle::Monospace,
                FontId::new(12.0, FontFamily::Monospace),
            ),
        ]
        .into();
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.spacing.button_padding = Vec2::new(10.0, 4.0);
        s.spacing.interact_size = Vec2::new(36.0, 26.0);
        s.spacing.menu_margin = egui::Margin::same(8);
        s.spacing.window_margin = egui::Margin::same(16);
        s.spacing.combo_width = 180.0;
        s.spacing.slider_width = 160.0;
        s.spacing.icon_width = 15.0;
        s.spacing.icon_spacing = 6.0;
        s.animation_time = 0.08;
    });
}

fn dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.0, color);
    if color == OK {
        ui.painter()
            .circle_filled(rect.center(), 6.0, color.linear_multiply(0.18));
    }
}

fn hid_color(h: &HidStatus) -> Color32 {
    match h.state {
        LinkState::Connected => match h.chip {
            Some(c) if !c.target_connected => WARN,
            _ => OK,
        },
        LinkState::Connecting(_) | LinkState::Searching => IDLE,
        LinkState::NotResponding => WARN,
        LinkState::Disconnected => IDLE,
    }
}

fn video_color(v: &VideoStatus) -> Color32 {
    match v.state {
        VideoState::Streaming => OK,
        VideoState::NoSignal | VideoState::Stalled | VideoState::Opening(_) => WARN,
        VideoState::Error(_) | VideoState::PermissionNeeded(_) => ERR,
        VideoState::Searching | VideoState::Stopped => IDLE,
    }
}

fn release_label(s: &Settings) -> String {
    let mut t = s.keyboard.release_shortcut.label().to_string();
    if s.keyboard.esc_hold_release {
        t.push_str(" or hold Esc");
    }
    t
}

/// A rounded "device chip": status dot, title, detail; opens a menu.
fn chip_menu(
    ui: &mut Ui,
    color: Color32,
    title: &str,
    detail: &str,
    tooltip: Option<String>,
    add: impl FnOnce(&mut Ui),
) {
    let p = pal(ui);
    let title_g = ui.painter().layout_no_wrap(
        title.to_string(),
        egui::FontId::new(12.5, semibold()),
        ui.visuals().text_color(),
    );
    let detail_g = ui.painter().layout_no_wrap(
        detail.to_string(),
        egui::FontId::new(12.0, egui::FontFamily::Proportional),
        p.muted,
    );
    let pad = 10.0;
    let w = pad
        + 10.0
        + 7.0
        + title_g.size().x
        + if detail.is_empty() {
            0.0
        } else {
            6.0 + detail_g.size().x
        }
        + 8.0
        + 9.0
        + pad;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 28.0), egui::Sense::click());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&resp));
    let fill = if resp.hovered() || open {
        p.hover
    } else {
        p.raised
    };
    ui.painter().rect(
        rect,
        CornerRadius::same(14),
        fill,
        Stroke::new(1.0, p.border),
        egui::StrokeKind::Inside,
    );
    let mut x = rect.left() + pad;
    let cy = rect.center().y;
    if color == OK {
        ui.painter()
            .circle_filled(egui::pos2(x + 5.0, cy), 6.0, color.linear_multiply(0.2));
    }
    ui.painter()
        .circle_filled(egui::pos2(x + 5.0, cy), 4.0, color);
    x += 17.0;
    ui.painter().galley(
        egui::pos2(x, cy - title_g.size().y / 2.0),
        title_g.clone(),
        Color32::WHITE,
    );
    x += title_g.size().x;
    if !detail.is_empty() {
        x += 6.0;
        ui.painter().galley(
            egui::pos2(x, cy - detail_g.size().y / 2.0),
            detail_g.clone(),
            p.muted,
        );
        x += detail_g.size().x;
    }
    x += 8.0;
    icons::paint(
        ui.painter(),
        egui::Rect::from_center_size(egui::pos2(x + 4.5, cy + 0.5), Vec2::splat(9.0)),
        Icon::ChevronDown,
        p.muted,
    );
    let resp = match tooltip {
        Some(t) => resp.on_hover_text(t),
        None => resp,
    };
    egui::Popup::menu(&resp).show(|ui| {
        ui.set_min_width(rect.width().max(300.0));
        add(ui);
    });
}

/// A menu section header inside popups.
fn menu_header(ui: &mut Ui, text: &str) {
    ui.add_space(2.0);
    ui.label(
        RichText::new(text.to_uppercase())
            .size(10.5)
            .color(pal(ui).muted)
            .family(semibold()),
    );
}

// ----- main entry -------------------------------------------------------------

pub fn draw(root: &mut Ui, f: &mut Frame) {
    let ctx = root.ctx().clone();
    let p = palette(ctx.global_style().visuals.dark_mode);
    let autohide = f.fullscreen && f.settings.general.autohide_toolbar_fullscreen && f.has_video;
    let show_toolbar = !autohide || f.ui.reveal_toolbar;
    let toolbar_frame = egui::Frame::new()
        .fill(p.chrome)
        .stroke(Stroke::NONE)
        .inner_margin(egui::Margin {
            left: 10,
            right: 10,
            top: 7,
            bottom: 7,
        });
    if show_toolbar && !f.settings.general.toolbar_collapsed {
        if autohide {
            // Overlay: revealing the toolbar must not move the picture.
            egui::Area::new(egui::Id::unique("toolbar-overlay"))
                .anchor(Align2::LEFT_TOP, Vec2::ZERO)
                .order(egui::Order::Foreground)
                .show(&ctx, |ui| {
                    ui.set_width(ctx.content_rect().width());
                    toolbar_frame.show(ui, |ui| toolbar(ui, f));
                });
        } else {
            let r = egui::Panel::top("toolbar")
                .frame(toolbar_frame)
                .show(root, |ui| toolbar(ui, f));
            // Hairline separating the chrome from the picture.
            let y = r.response.rect.bottom();
            root.painter().hline(
                r.response.rect.x_range(),
                y - 0.5,
                Stroke::new(1.0, p.border),
            );
        }
    }
    if f.settings.general.show_status_bar && !f.fullscreen {
        let r = egui::Panel::bottom("status")
            .exact_size(26.0)
            .frame(
                egui::Frame::new()
                    .fill(p.chrome)
                    .inner_margin(egui::Margin::symmetric(12, 4)),
            )
            .show(root, |ui| status_bar(ui, f));
        root.painter().hline(
            r.response.rect.x_range(),
            r.response.rect.top() + 0.5,
            Stroke::new(1.0, p.border),
        );
    }
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(root, |ui| {
            f.viewport_out = Some(ui.max_rect());
            overlays(ui, f);
        });
    if f.settings.general.toolbar_collapsed && show_toolbar {
        collapsed_handle(&ctx, f);
    }
    settings_window(&ctx, f);
    osk_window(&ctx, f);
    paste_window(&ctx, f);
    confirm_dialog(&ctx, f);
    toasts(&ctx, f);
}

fn collapsed_handle(ctx: &egui::Context, f: &mut Frame) {
    egui::Area::new(egui::Id::unique("collapsed-toolbar"))
        .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 6.0))
        .show(ctx, |ui| {
            egui::Frame::popup(&ctx.global_style())
                .corner_radius(CornerRadius::same(16))
                .inner_margin(egui::Margin::symmetric(10, 3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        dot(ui, video_color(&f.ui.video));
                        dot(ui, hid_color(&f.ui.hid));
                        if icons::button(ui, Icon::ChevronDown, false, None)
                            .on_hover_text("Show the toolbar")
                            .clicked()
                        {
                            f.settings.general.toolbar_collapsed = false;
                            f.actions.push(Action::SettingsChanged);
                        }
                    });
                });
        });
}

// ----- toolbar ------------------------------------------------------------------

fn toolbar(ui: &mut Ui, f: &mut Frame) {
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        video_menu(ui, f);
        hid_menu(ui, f);
        if f.demo {
            ui.add_space(2.0);
            let r = ui.label(
                RichText::new("DEMO")
                    .size(10.5)
                    .family(semibold())
                    .color(WARN),
            );
            r.on_hover_text("Started with --demo: the capture card and controller are simulated.");
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            if icons::button(ui, Icon::ChevronUp, false, None)
                .on_hover_text("Hide the toolbar")
                .clicked()
            {
                f.settings.general.toolbar_collapsed = true;
                f.actions.push(Action::SettingsChanged);
            }
            let fs_icon = if f.fullscreen {
                Icon::ExitFullscreen
            } else {
                Icon::Fullscreen
            };
            if icons::button(ui, fs_icon, f.fullscreen, None)
                .on_hover_text("Fullscreen (F11)")
                .clicked()
            {
                f.actions.push(Action::ToggleFullscreen);
            }
            if icons::button(ui, Icon::Gear, f.ui.settings_open, None)
                .on_hover_text("Settings (Ctrl/Cmd+,)")
                .clicked()
            {
                f.ui.settings_open = !f.ui.settings_open;
            }
            #[cfg(feature = "audio")]
            audio_menu(ui, f);
            view_menu(ui, f);
            toolbar_divider(ui);
            let recording = f.ui.video.recording.is_some();
            if let Some(r) = &f.ui.video.recording {
                ui.label(
                    RichText::new(format!(
                        "{:02}:{:02}",
                        r.seconds as u64 / 60,
                        r.seconds as u64 % 60
                    ))
                    .color(ERR)
                    .family(semibold()),
                );
            }
            if icons::button(
                ui,
                Icon::Record,
                recording,
                Some(if recording { ERR } else { pal(ui).muted }),
            )
            .on_hover_text(if recording {
                "Stop recording (Ctrl/Cmd+Shift+R)"
            } else {
                "Record to a local video file (Ctrl/Cmd+Shift+R)"
            })
            .clicked()
            {
                f.actions.push(Action::ToggleRecording);
            }
            if icons::button(ui, Icon::Camera, false, None)
                .on_hover_text("Screenshot (Ctrl/Cmd+Shift+S)")
                .clicked()
            {
                f.actions.push(Action::Screenshot);
            }
            toolbar_divider(ui);
            mouse_mode_toggle(ui, f);
            toolbar_divider(ui);
            if icons::button(ui, Icon::Keyboard, f.ui.osk_open, None)
                .on_hover_text("On-screen keyboard (Ctrl/Cmd+Shift+K)")
                .clicked()
            {
                f.ui.osk_open = !f.ui.osk_open;
            }
            if icons::button(ui, Icon::Clipboard, f.ui.paste_open, None)
                .on_hover_text("Type text into the target (Ctrl/Cmd+Shift+V types the clipboard)")
                .clicked()
            {
                f.ui.paste_open = !f.ui.paste_open;
            }
            keys_menu(ui, f);
            // Pinned macros, then the capture state, fill the middle.
            for (i, m) in f
                .settings
                .macros
                .clone()
                .iter()
                .enumerate()
                .rev()
                .filter(|(_, m)| m.pinned)
            {
                let b = egui::Button::new(RichText::new(&m.name).size(12.0))
                    .corner_radius(CornerRadius::same(13))
                    .min_size(Vec2::new(0.0, 26.0));
                if ui.add(b).on_hover_text(&m.script).clicked() {
                    if m.confirm {
                        f.ui.confirm = Some((
                            format!("Run '{}'?", m.name),
                            m.script.clone(),
                            Action::RunMacro(i),
                        ));
                    } else {
                        f.actions.push(Action::RunMacro(i));
                    }
                }
            }
        });
    });
}

fn toolbar_divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(11.0, 18.0), egui::Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        Stroke::new(1.0, pal(ui).border),
    );
}

/// Segmented Absolute / Relative control.
fn mouse_mode_toggle(ui: &mut Ui, f: &mut Frame) {
    let p = pal(ui);
    let abs = f.settings.mouse.mode == MouseMode::Absolute;
    let font = egui::FontId::new(12.0, semibold());
    let labels = ["Absolute", "Relative"];
    let galleys: Vec<_> = labels
        .iter()
        .map(|l| {
            ui.painter()
                .layout_no_wrap(l.to_string(), font.clone(), p.muted)
        })
        .collect();
    let seg_w: Vec<f32> = galleys.iter().map(|g| g.size().x + 18.0).collect();
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(seg_w[0] + seg_w[1] + 4.0, 26.0),
        egui::Sense::hover(),
    );
    ui.painter().rect(
        rect,
        CornerRadius::same(13),
        p.raised,
        Stroke::new(1.0, p.border),
        egui::StrokeKind::Inside,
    );
    let mut x = rect.left() + 2.0;
    for (i, g) in galleys.into_iter().enumerate() {
        let seg =
            egui::Rect::from_min_size(egui::pos2(x, rect.top() + 2.0), Vec2::new(seg_w[i], 22.0));
        let resp = ui.interact(
            seg,
            ui.scope_id().with(("mousemode", i)),
            egui::Sense::click(),
        );
        let selected = (i == 0) == abs;
        if selected {
            ui.painter()
                .rect_filled(seg, CornerRadius::same(11), ACCENT);
        } else if resp.hovered() {
            ui.painter()
                .rect_filled(seg, CornerRadius::same(11), p.hover);
        }
        let color = if selected { Color32::WHITE } else { p.muted };
        ui.painter()
            .galley_with_override_text_color(seg.center() - g.size() / 2.0, g, color);
        let tip = if i == 0 {
            "Absolute: the target pointer follows yours exactly. Best for desktop operating systems."
        } else {
            "Relative: pointer lock with raw motion. Needed for BIOS/UEFI setup, installers and games."
        };
        if resp.on_hover_text(tip).clicked() && !selected {
            f.actions.push(Action::SetMouseMode(if i == 0 {
                MouseMode::Absolute
            } else {
                MouseMode::Relative
            }));
        }
        x += seg_w[i];
    }
    // Laid out right-to-left: allocating last puts the icon on the left.
    let (icon_rect, _) = ui.allocate_exact_size(Vec2::new(18.0, 26.0), egui::Sense::hover());
    icons::paint(
        ui.painter(),
        egui::Rect::from_center_size(icon_rect.center(), Vec2::splat(13.0)),
        Icon::Mouse,
        p.muted,
    );
}

fn video_menu(ui: &mut Ui, f: &mut Frame) {
    let v = &f.ui.video;
    let title = match (&v.state, &v.device, &v.mode) {
        (VideoState::Streaming | VideoState::NoSignal | VideoState::Stalled, _, Some(m)) => {
            format!(
                "{}×{} {}",
                m.width,
                m.height,
                if m.fps > 0 {
                    format!("{}fps", m.fps)
                } else {
                    String::new()
                }
            )
        }
        (VideoState::Opening(_), _, _) => "opening…".into(),
        (VideoState::Error(_), _, _) => "error".into(),
        (VideoState::PermissionNeeded(_), _, _) => "needs permission".into(),
        (VideoState::Stopped, _, _) => "off".into(),
        _ => "not connected".into(),
    };
    let color = video_color(v);
    let tip = v.device.as_ref().map(|d| d.name.clone());
    chip_menu(ui, color, "Video", &title, tip, |ui| {
        menu_header(ui, "Capture device");
        let devices = f.ui.video.devices.clone();
        if devices.is_empty() {
            ui.label(RichText::new("No video capture devices found.").weak());
        }
        for d in devices {
            let selected = f.ui.video.device.as_ref().is_some_and(|c| c.id == d.id);
            let mut label = d.name.clone();
            if let (Some(vid), Some(pid)) = (d.vid, d.pid) {
                label.push_str(&format!("  [{vid:04x}:{pid:04x}]"));
                if let Some(k) = kvm_core::identity::known_capture_card(vid, pid) {
                    label.push_str(&format!(" · {k}"));
                }
            }
            if ui.radio(selected, label).clicked() {
                f.actions.push(Action::SelectVideo(d));
                ui.close();
            }
        }
        ui.separator();
        menu_header(ui, "Mode");
        ui.menu_button("Resolution & frame rate", |ui| {
            let auto = f.settings.video.width.is_none();
            if ui
                .radio(auto, "Automatic (best ≤ 1080p, ≥ 30 fps)")
                .clicked()
            {
                f.actions.push(Action::SelectMode(None));
                ui.close();
            }
            let mut modes = f.ui.video.modes.clone();
            modes.sort_by_key(|m| std::cmp::Reverse((m.width * m.height, m.fps)));
            egui::ScrollArea::vertical()
                .max_height(320.0)
                .show(ui, |ui| {
                    for m in modes {
                        let sel = !auto
                            && f.ui.video.mode.is_some_and(|c| {
                                c.width == m.width && c.height == m.height && c.fps == m.fps
                            });
                        if ui.radio(sel, m.to_string()).clicked() {
                            f.actions.push(Action::SelectMode(Some(m)));
                            ui.close();
                        }
                    }
                });
        });
        ui.horizontal(|ui| {
            if ui.button("Rescan").clicked() {
                f.actions.push(Action::RescanVideo);
                ui.close();
            }
            if matches!(f.ui.video.state, VideoState::Stopped) {
                if ui.button("Start video").clicked() {
                    f.actions.push(Action::RestartVideo);
                    ui.close();
                }
            } else if ui.button("Stop video").clicked() {
                f.actions.push(Action::StopVideo);
                ui.close();
            }
        });
    });
}

fn hid_menu(ui: &mut Ui, f: &mut Frame) {
    let h = &f.ui.hid;
    let title = match &h.state {
        LinkState::Connected => {
            let name = h
                .port
                .as_ref()
                .and_then(|p| p.usb.as_ref().and_then(|u| known_uart_bridge(u.vid, u.pid)))
                .unwrap_or("CH9329");
            if h.simulated {
                "simulated".to_string()
            } else {
                format!("{name} · {} baud", h.baud)
            }
        }
        LinkState::Connecting(_) => "connecting…".into(),
        LinkState::NotResponding => "not responding".into(),
        LinkState::Disconnected => "off".into(),
        LinkState::Searching => "not connected".into(),
    };
    let color = hid_color(h);
    let tip = f.ui.hid.chip.map(|c| {
        format!(
            "Target USB: {}\nNum Lock {} · Caps Lock {} · Scroll Lock {}",
            if c.target_connected {
                "connected"
            } else {
                "not connected"
            },
            on_off(c.num_lock),
            on_off(c.caps_lock),
            on_off(c.scroll_lock)
        )
    });
    chip_menu(ui, color, "Keyboard & mouse", &title, tip, |ui| {
        menu_header(ui, "Controller (CH9329)");
        ui.label(RichText::new(f.ui.hid.summary()).weak());
        if let Some(e) = &f.ui.hid.last_error {
            if !f.ui.hid.is_connected() {
                ui.label(RichText::new(e).color(WARN).small());
            }
        }
        if !f.ui.hid.ignored_ports.is_empty() {
            ui.label(
                RichText::new(format!(
                    "No answer from {}; not probed automatically any more. Rescan to retry.",
                    f.ui.hid.ignored_ports.join(", ")
                ))
                .weak()
                .small(),
            );
        }
        ui.separator();
        menu_header(ui, "Serial port");
        let ports = f.ui.hid.ports.clone();
        if ports.is_empty() {
            ui.label(RichText::new("No serial ports found.").weak());
        }
        for p in ports {
            let selected = f.ui.hid.port.as_ref().is_some_and(|c| c.path == p.path);
            let mut label = if p.path == kvm_hid::discovery::MOCK_PATH {
                "Simulated CH9329 (demo)".to_string()
            } else {
                p.display_name()
            };
            if let Some(u) = &p.usb {
                label.push_str(&format!("  [{:04x}:{:04x}]", u.vid, u.pid));
            }
            if ui.radio(selected, label).clicked() {
                f.actions
                    .push(Action::SelectSerial(SerialDeviceRef::from(&p)));
                ui.close();
            }
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Baud");
            let before = f.settings.hid.baud;
            egui::ComboBox::from_id_salt("baud")
                .selected_text(f.settings.hid.baud.to_string())
                .show_ui(ui, |ui| {
                    for b in kvm_core::ch9329::COMMON_BAUDS {
                        ui.selectable_value(&mut f.settings.hid.baud, b, b.to_string());
                    }
                });
            if ui
                .checkbox(&mut f.settings.hid.auto_baud, "Auto-detect")
                .changed()
                || before != f.settings.hid.baud
            {
                f.actions.push(Action::SettingsChanged);
                f.actions.push(Action::RescanSerial);
            }
        });
        ui.horizontal(|ui| {
            if ui.button("Rescan").clicked() {
                f.actions.push(Action::RescanSerial);
                ui.close();
            }
            if f.ui.hid.is_connected() && ui.button("Disconnect").clicked() {
                f.actions.push(Action::DisconnectSerial);
                ui.close();
            }
            if ui
                .button("Release all keys")
                .on_hover_text("Send 'nothing pressed' reports to the target")
                .clicked()
            {
                f.actions.push(Action::ReleaseAll);
                ui.close();
            }
        });
    });
}

fn on_off(b: bool) -> &'static str {
    if b {
        "on"
    } else {
        "off"
    }
}

fn keys_menu(ui: &mut Ui, f: &mut Frame) {
    icons::menu(
        ui,
        Icon::Command,
        "Send keys: Ctrl+Alt+Del, system and BIOS shortcuts, media, power, macros",
        |ui| {
            ui.set_min_width(240.0);
            menu_header(ui, "Send to target");
            for (group, actions) in macros::builtin_actions() {
                ui.menu_button(group, |ui| {
                    for (label, chord) in actions {
                        if ui.button(*label).clicked() {
                            f.actions.push(Action::Chord(chord.to_string()));
                            ui.close();
                        }
                    }
                });
            }
            ui.menu_button("Media", |ui| {
                for m in MediaKey::ALL {
                    if ui.button(m.label()).clicked() {
                        f.actions.push(Action::Media(m));
                        ui.close();
                    }
                }
            });
            ui.menu_button("Power", |ui| {
                for (k, label) in [
                    (AcpiKey::Power, "Power button"),
                    (AcpiKey::Sleep, "Sleep"),
                    (AcpiKey::Wake, "Wake up"),
                ] {
                    if ui.button(label).clicked() {
                        f.ui.confirm = Some((
                            format!("Send {label}?"),
                            "This sends the ACPI key to the target computer.".into(),
                            Action::Acpi(k),
                        ));
                        ui.close();
                    }
                }
            });
            if !f.settings.macros.is_empty() {
                ui.separator();
                ui.label(RichText::new("Macros").weak().small());
                for (i, m) in f.settings.macros.clone().iter().enumerate() {
                    if ui.button(&m.name).clicked() {
                        if m.confirm {
                            f.ui.confirm = Some((
                                format!("Run '{}'?", m.name),
                                m.script.clone(),
                                Action::RunMacro(i),
                            ));
                        } else {
                            f.actions.push(Action::RunMacro(i));
                        }
                        ui.close();
                    }
                }
            }
            ui.separator();
            if ui.button("Edit macros…").clicked() {
                f.ui.settings_open = true;
                f.ui.tab = Tab::Macros;
                ui.close();
            }
            if ui.button("Release all keys").clicked() {
                f.actions.push(Action::ReleaseAll);
                ui.close();
            }
        },
    );
}

fn view_menu(ui: &mut Ui, f: &mut Frame) {
    icons::menu(
        ui,
        Icon::Zoom,
        "View: scaling, zoom, aspect ratio, window",
        |ui| {
            ui.set_min_width(230.0);
            let before = f.settings.video.scale_mode;
            ui.radio_value(
                &mut f.settings.video.scale_mode,
                ScaleMode::Fit,
                "Fit to window",
            );
            ui.radio_value(
                &mut f.settings.video.scale_mode,
                ScaleMode::Native,
                "Native resolution (1:1 pixels)",
            );
            ui.radio_value(
                &mut f.settings.video.scale_mode,
                ScaleMode::Fill,
                "Fill window (crop)",
            );
            if before != f.settings.video.scale_mode {
                f.view.zoom = 1.0;
                f.actions.push(Action::SettingsChanged);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .button(" - ")
                    .on_hover_text("Zoom out (Ctrl/Cmd -)")
                    .clicked()
                {
                    f.actions.push(Action::Zoom(0.8));
                }
                ui.label(format!("{:.0}%", f.view.zoom * 100.0));
                if ui
                    .button(" + ")
                    .on_hover_text("Zoom in (Ctrl/Cmd +, or Ctrl/Cmd + wheel over the video)")
                    .clicked()
                {
                    f.actions.push(Action::Zoom(1.25));
                }
                if ui.button("Reset").clicked() {
                    f.actions.push(Action::ZoomReset);
                }
            });
            ui.label(
                RichText::new("When zoomed, scroll over the video to pan (while not controlling).")
                    .weak()
                    .small(),
            );
            ui.separator();
            ui.menu_button("Aspect ratio", |ui| {
                for (label, a) in [
                    ("Source pixels", None),
                    ("16:9", Some(16.0 / 9.0)),
                    ("16:10", Some(1.6)),
                    ("4:3", Some(4.0 / 3.0)),
                    ("5:4", Some(1.25)),
                ] {
                    if ui.radio(f.view.aspect_override == a, label).clicked() {
                        f.view.aspect_override = a;
                        ui.close();
                    }
                }
            });
            if ui
                .checkbox(&mut f.settings.video.smooth_scaling, "Smooth scaling")
                .on_hover_text("Off = sharp nearest-neighbour pixels")
                .changed()
            {
                f.actions.push(Action::SettingsChanged);
            }
            ui.separator();
            let mut top = f.settings.general.always_on_top;
            if ui.checkbox(&mut top, "Always on top").changed() {
                f.actions.push(Action::SetAlwaysOnTop(top));
            }
            if ui
                .checkbox(&mut f.settings.general.show_status_bar, "Status bar")
                .changed()
            {
                f.actions.push(Action::SettingsChanged);
            }
            if ui
                .checkbox(
                    &mut f.settings.general.autohide_toolbar_fullscreen,
                    "Auto-hide toolbar in fullscreen",
                )
                .changed()
            {
                f.actions.push(Action::SettingsChanged);
            }
            if ui
                .button(if f.fullscreen {
                    "Exit fullscreen"
                } else {
                    "Fullscreen"
                })
                .clicked()
            {
                f.actions.push(Action::ToggleFullscreen);
                ui.close();
            }
            ui.separator();
            if ui.button("Open screenshots folder").clicked() {
                f.actions.push(Action::OpenScreenshots);
                ui.close();
            }
            if ui.button("Open recordings folder").clicked() {
                f.actions.push(Action::OpenRecordings);
                ui.close();
            }
            if ui
                .button("New session window")
                .on_hover_text("Control another KVM with a second capture card and cable")
                .clicked()
            {
                f.actions.push(Action::NewWindow);
                ui.close();
            }
        },
    );
}

#[cfg(feature = "audio")]
fn audio_menu(ui: &mut Ui, f: &mut Frame) {
    let a = &f.settings.audio;
    let icon = if !a.enabled {
        Icon::SpeakerOff
    } else if a.muted {
        Icon::SpeakerMuted
    } else {
        Icon::Speaker
    };
    icons::menu(ui, icon, "Capture-card audio", |ui| {
        ui.set_min_width(260.0);
        let mut changed = ui
            .checkbox(&mut f.settings.audio.enabled, "Play capture-card audio")
            .changed();
        if f.settings.audio.enabled {
            changed |= ui.checkbox(&mut f.settings.audio.muted, "Mute").changed();
            ui.horizontal(|ui| {
                ui.label("Volume");
                changed |= ui
                    .add(
                        egui::Slider::new(&mut f.settings.audio.volume, 0.0..=4.0)
                            .show_value(false),
                    )
                    .changed();
                ui.label(format!("{:.0}%", f.settings.audio.volume * 100.0));
            });
            if let Some((st, peak)) = &f.ui.audio {
                {
                    if let Some(e) = &st.error {
                        ui.label(RichText::new(e).color(WARN).small());
                    } else if st.running {
                        ui.add(egui::ProgressBar::new(peak.clamp(0.0, 1.0)).desired_height(6.0));
                        ui.label(
                            RichText::new(format!(
                                "{} → {}",
                                st.input.clone().unwrap_or_default(),
                                st.output.clone().unwrap_or_default()
                            ))
                            .weak()
                            .small(),
                        );
                    } else {
                        ui.label(RichText::new("Starting…").weak().small());
                    }
                }
            }
            if ui.button("Audio devices…").clicked() {
                f.ui.settings_open = true;
                f.ui.tab = Tab::Audio;
                ui.close();
            }
        }
        if changed {
            f.actions.push(Action::AudioChanged);
        }
    });
}

// ----- status bar -------------------------------------------------------------

fn status_bar(ui: &mut Ui, f: &mut Frame) {
    let p = pal(ui);
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let item = |ui: &mut Ui, label: &str, value: String| {
            ui.label(RichText::new(label).size(11.0).color(p.muted));
            ui.label(RichText::new(value).size(11.0));
            ui.add_space(10.0);
        };
        let v = &f.ui.video;
        if let Some(m) = v.mode {
            item(
                ui,
                "Video",
                format!("{}×{} {}", m.width, m.height, m.format),
            );
            item(
                ui,
                "fps",
                format!("{:.0} / {:.0}", v.stats.capture_fps, f.stats.display_fps),
            );
            if m.format == kvm_video::PixelFormat::Mjpeg {
                item(ui, "decode", format!("{:.1} ms", v.stats.decode_ms));
            }
        } else {
            item(ui, "Video", video_state_text(&v.state));
        }
        let h = &f.ui.hid;
        if h.is_connected() {
            item(ui, "HID", format!("{} baud", h.baud));
            item(
                ui,
                "round trip",
                format!("{:.1} ms", h.stats.avg_rtt.as_secs_f64() * 1000.0),
            );
        } else {
            item(ui, "HID", h.summary());
        }
        if let Some(job) = &f.ui.hid.job {
            ui.add(
                egui::ProgressBar::new(job.done as f32 / job.total.max(1) as f32)
                    .desired_width(90.0)
                    .desired_height(6.0),
            );
            ui.label(RichText::new(&job.label).size(11.0));
            if ui.small_button("Cancel").clicked() {
                f.actions.push(Action::CancelJob);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let ready = f.ui.hid.is_connected() && f.has_video;
            if let Some(c) = f.ui.hid.chip.filter(|_| f.ui.hid.is_connected()) {
                let led = |ui: &mut Ui, name: &str, on: bool| {
                    let g = ui.painter().layout_no_wrap(
                        name.to_string(),
                        egui::FontId::new(9.5, semibold()),
                        if on { Color32::WHITE } else { p.muted },
                    );
                    let (rect, _) = ui.allocate_exact_size(
                        Vec2::new(g.size().x + 10.0, 16.0),
                        egui::Sense::hover(),
                    );
                    if on {
                        ui.painter().rect_filled(
                            rect,
                            CornerRadius::same(8),
                            OK.linear_multiply(0.8),
                        );
                    } else {
                        ui.painter().rect_stroke(
                            rect,
                            CornerRadius::same(8),
                            Stroke::new(1.0, p.border),
                            egui::StrokeKind::Inside,
                        );
                    }
                    ui.painter()
                        .galley(rect.center() - g.size() / 2.0, g, Color32::WHITE);
                };
                led(ui, "SCROLL", c.scroll_lock);
                led(ui, "CAPS", c.caps_lock);
                led(ui, "NUM", c.num_lock);
                ui.add_space(6.0);
                let (t, col) = if c.target_connected {
                    ("Target connected", p.muted)
                } else {
                    ("Target USB not connected", WARN)
                };
                ui.label(RichText::new(t).size(11.0).color(col));
            }
            if f.capture_active {
                ui.add_space(12.0);
                let mut tip = format!(
                    "Keyboard and mouse go to the target.\nPointer: {}.",
                    match f.capture_grab {
                        Grab::Locked => "locked",
                        Grab::Confined => "confined to the window",
                        Grab::None => "not confined (the platform refused)",
                    }
                );
                if let Some(g) = f.keyboard_grab {
                    tip.push_str(&format!("\nSystem shortcuts captured ({g})."));
                }
                ui.label(
                    RichText::new("Controlling")
                        .size(11.0)
                        .family(semibold())
                        .color(OK),
                )
                .on_hover_text(tip);
            } else if ready {
                ui.add_space(12.0);
                ui.label(
                    RichText::new("Click the picture to take control")
                        .size(11.0)
                        .family(semibold())
                        .color(ACCENT),
                );
            }
        });
    });
}

fn video_state_text(s: &VideoState) -> String {
    match s {
        VideoState::Searching => "Waiting for a capture card".into(),
        VideoState::Opening(n) => format!("Opening {n}…"),
        VideoState::Streaming => "Streaming".into(),
        VideoState::NoSignal => "No HDMI signal".into(),
        VideoState::Stalled => "Video stalled".into(),
        VideoState::Stopped => "Video stopped".into(),
        VideoState::PermissionNeeded(m) | VideoState::Error(m) => m.clone(),
    }
}

// ----- overlays on the video area ------------------------------------------------

fn overlays(ui: &mut Ui, f: &mut Frame) {
    let rect = ui.max_rect();
    let painter = ui.painter_at(rect);
    // Centre card when there is nothing to show.
    let (title, detail): (String, String) = match &f.ui.video.state {
        VideoState::Searching if f.ui.video.devices.is_empty() => (
            "Connect the HDMI capture card".into(),
            "Plug the capture card into this computer and the target's HDMI output into the card. It is detected automatically.".into(),
        ),
        VideoState::Searching => (
            "Choose a capture device".into(),
            "Video devices were found, but none looks like an HDMI capture card. Pick one from the video menu (top left).".into(),
        ),
        VideoState::Opening(n) => (format!("Opening {n}…"), String::new()),
        VideoState::PermissionNeeded(m) => ("Camera permission needed".into(), m.clone()),
        VideoState::Error(m) => ("Video unavailable".into(), format!("{m}\nRetrying automatically…")),
        VideoState::Stopped => ("Video stopped".into(), "Start it again from the video menu.".into()),
        VideoState::NoSignal => (
            "No HDMI signal".into(),
            "The capture card is connected but receives no picture. Check that the target is on and its display output is enabled.".into(),
        ),
        VideoState::Stalled if !f.has_video => ("Waiting for video…".into(), String::new()),
        _ if !f.has_video => ("Starting video…".into(), String::new()),
        _ => (String::new(), String::new()),
    };
    if !title.is_empty() {
        let w = (rect.width() - 48.0).clamp(240.0, 440.0);
        let p = pal(ui);
        egui::Area::new(egui::Id::unique("center-card"))
            .order(egui::Order::Background)
            .pivot(Align2::CENTER_CENTER)
            .fixed_pos(rect.center())
            .interactable(true)
            .show(ui.ctx(), |ui| {
                egui::Frame::new()
                    .fill(ui.visuals().window_fill)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(16))
                    .shadow(ui.visuals().window_shadow)
                    .inner_margin(egui::Margin::symmetric(26, 24))
                    .show(ui, |ui| {
                        ui.set_width(w);
                        ui.vertical_centered(|ui| {
                            // Illustration: a monitor with the app accent.
                            let (r, _) =
                                ui.allocate_exact_size(Vec2::new(64.0, 52.0), egui::Sense::hover());
                            ui.painter().rect_filled(
                                r.shrink(2.0),
                                CornerRadius::same(14),
                                ACCENT.linear_multiply(0.14),
                            );
                            icons::paint(
                                ui.painter(),
                                egui::Rect::from_center_size(r.center(), Vec2::splat(26.0)),
                                Icon::Monitor,
                                ACCENT,
                            );
                            ui.add_space(10.0);
                            ui.label(RichText::new(&title).size(18.0).family(semibold()));
                            if !detail.is_empty() {
                                ui.add_space(4.0);
                                ui.label(RichText::new(&detail).color(p.muted));
                            }
                        });
                        ui.add_space(16.0);
                        let row = |ui: &mut Ui, color: Color32, name: &str, state: String| {
                            egui::Frame::new()
                                .fill(ui.visuals().faint_bg_color)
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(egui::Margin::symmetric(12, 9))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        dot(ui, color);
                                        ui.label(RichText::new(name).family(semibold()));
                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(state).color(p.muted),
                                                    )
                                                    .truncate(),
                                                );
                                            },
                                        );
                                    });
                                });
                        };
                        let v = &f.ui.video;
                        let vstate = match (&v.state, &v.device) {
                            (
                                VideoState::Streaming | VideoState::NoSignal | VideoState::Stalled,
                                Some(d),
                            ) => d.name.clone(),
                            (VideoState::Opening(n), _) => format!("opening {n}…"),
                            (VideoState::Error(_), _) => "error".into(),
                            (VideoState::PermissionNeeded(_), _) => "needs permission".into(),
                            (VideoState::Stopped, _) => "stopped".into(),
                            _ => "waiting…".into(),
                        };
                        row(ui, video_color(v), "HDMI capture card", vstate);
                        ui.add_space(6.0);
                        let h = &f.ui.hid;
                        let hstate = match &h.state {
                            LinkState::Connected => h
                                .port
                                .as_ref()
                                .map(|p| p.display_name())
                                .unwrap_or_else(|| "connected".into()),
                            LinkState::Connecting(_) => "connecting…".into(),
                            LinkState::NotResponding => "not responding — is the target on?".into(),
                            LinkState::Disconnected => "disconnected".into(),
                            LinkState::Searching => "waiting…".into(),
                        };
                        row(ui, hid_color(h), "Keyboard & mouse cable", hstate);
                    });
            });
    }
    // Local cursor for absolute mode with a locked pointer (macOS).
    if let Some((x, y)) = f.virtual_pointer {
        let ppp = ui.ctx().pixels_per_point();
        let p = egui::pos2(x as f32 / ppp, y as f32 / ppp);
        let pts = vec![
            p,
            p + Vec2::new(0.0, 16.0),
            p + Vec2::new(4.5, 12.0),
            p + Vec2::new(11.0, 11.0),
        ];
        painter.add(egui::Shape::convex_polygon(
            pts,
            Color32::WHITE,
            Stroke::new(1.0, Color32::BLACK),
        ));
    }
    // Capture indicator: a prominent hint right after taking control, then
    // a compact pill that stays while controlling.
    if f.capture_active {
        let fresh = f.ui.capture_hint_until.is_some_and(|t| Instant::now() < t);
        let (text, size, alpha) = if fresh {
            (
                format!(
                    "Controlling the target  ·  {} to release",
                    release_label(f.settings)
                ),
                13.5,
                200,
            )
        } else {
            f.ui.capture_hint_until = None;
            (
                format!(
                    "Controlling  ·  {}",
                    f.settings.keyboard.release_shortcut.label()
                ),
                11.5,
                140,
            )
        };
        let galley =
            painter.layout_no_wrap(text, egui::FontId::new(size, semibold()), Color32::WHITE);
        let h = galley.size().y + if fresh { 14.0 } else { 9.0 };
        let wdt = galley.size().x + 34.0;
        let bg = egui::Rect::from_center_size(
            egui::pos2(rect.center().x, rect.top() + 12.0 + h / 2.0),
            Vec2::new(wdt, h),
        );
        painter.rect_filled(
            bg,
            CornerRadius::same((h / 2.0) as u8),
            Color32::from_black_alpha(alpha),
        );
        painter.circle_filled(egui::pos2(bg.left() + 13.0, bg.center().y), 3.5, OK);
        painter.galley(
            egui::pos2(bg.left() + 22.0, bg.center().y - galley.size().y / 2.0),
            galley,
            Color32::WHITE,
        );
        if fresh {
            ui.ctx().request_repaint_after(Duration::from_millis(250));
        }
    }
    // Zoom indicator.
    if f.view.zoom > 1.001 && f.has_video {
        let text = format!("{:.0}%", f.view.zoom * 100.0);
        let galley = painter.layout_no_wrap(text, egui::FontId::proportional(12.0), Color32::WHITE);
        let pos = egui::pos2(
            rect.right() - galley.size().x - 16.0,
            rect.bottom() - galley.size().y - 12.0,
        );
        painter.rect_filled(
            egui::Rect::from_min_size(pos, galley.size()).expand(5.0),
            CornerRadius::same(6),
            Color32::from_black_alpha(160),
        );
        painter.galley(pos, galley, Color32::WHITE);
    }
}

// ----- windows: settings ---------------------------------------------------------

const TABS: [(Tab, &str); 9] = [
    (Tab::General, "General"),
    (Tab::Video, "Video"),
    (Tab::Input, "Keyboard & mouse"),
    (Tab::Controller, "Controller"),
    (Tab::Audio, "Audio"),
    (Tab::Macros, "Macros"),
    (Tab::Profiles, "Profiles"),
    (Tab::Diagnostics, "Diagnostics"),
    (Tab::About, "About"),
];

fn settings_window(ctx: &egui::Context, f: &mut Frame) {
    if !f.ui.settings_open {
        return;
    }
    let mut open = true;
    let size = Vec2::new(760.0, 540.0)
        .min(ctx.content_rect().size() - Vec2::splat(40.0))
        .max(Vec2::new(480.0, 320.0));
    egui::Window::new("Settings")
        .open(&mut open)
        .title_bar(false)
        .pivot(Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .resizable(false)
        .fixed_size(size)
        .frame(egui::Frame::window(&ctx.global_style()).inner_margin(egui::Margin::ZERO))
        .show(ctx, |ui| {
            let p = pal(ui);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                // Sidebar.
                egui::Frame::new()
                    .fill(p.chrome)
                    .corner_radius(CornerRadius {
                        nw: 12,
                        sw: 12,
                        ne: 0,
                        se: 0,
                    })
                    .inner_margin(egui::Margin::symmetric(10, 14))
                    .show(ui, |ui| {
                        ui.set_width(170.0);
                        ui.set_height(size.y - 28.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(RichText::new("Settings").size(15.0).family(semibold()));
                            ui.add_space(10.0);
                            for (t, label) in TABS {
                                let selected = f.ui.tab == t;
                                let (rect, resp) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), 28.0),
                                    egui::Sense::click(),
                                );
                                if selected {
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(7),
                                        ACCENT.linear_multiply(0.18),
                                    );
                                } else if resp.hovered() {
                                    ui.painter()
                                        .rect_filled(rect, CornerRadius::same(7), p.hover);
                                }
                                let color = if selected {
                                    ui.visuals().strong_text_color()
                                } else {
                                    ui.visuals().text_color()
                                };
                                let font = egui::FontId::new(
                                    13.0,
                                    if selected {
                                        semibold()
                                    } else {
                                        egui::FontFamily::Proportional
                                    },
                                );
                                ui.painter().text(
                                    rect.left_center() + Vec2::new(10.0, 0.0),
                                    Align2::LEFT_CENTER,
                                    label,
                                    font,
                                    color,
                                );
                                if resp.clicked() {
                                    f.ui.tab = t;
                                }
                            }
                        });
                    });
                ui.painter().vline(
                    ui.cursor().left(),
                    ui.min_rect().y_range(),
                    Stroke::new(1.0, p.border),
                );
                // Content.
                ui.vertical(|ui| {
                    ui.set_width(size.x - 190.0);
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        ui.add_space(22.0);
                        let title = TABS
                            .iter()
                            .find(|(t, _)| *t == f.ui.tab)
                            .map(|(_, l)| *l)
                            .unwrap_or("");
                        ui.label(RichText::new(title).size(18.0).family(semibold()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(12.0);
                            if icons::button(ui, Icon::Close, false, None)
                                .on_hover_text("Close")
                                .clicked()
                            {
                                f.ui.settings_open = false;
                            }
                        });
                    });
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .max_height(size.y - 60.0)
                        .show(ui, |ui| {
                            egui::Frame::new()
                                .inner_margin(egui::Margin {
                                    left: 22,
                                    right: 22,
                                    top: 0,
                                    bottom: 18,
                                })
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 7.0);
                                    match f.ui.tab {
                                        Tab::General => tab_general(ui, f),
                                        Tab::Video => tab_video(ui, f),
                                        Tab::Input => tab_input(ui, f),
                                        Tab::Controller => tab_controller(ui, f),
                                        Tab::Audio => tab_audio(ui, f),
                                        Tab::Macros => tab_macros(ui, f),
                                        Tab::Profiles => tab_profiles(ui, f),
                                        Tab::Diagnostics => tab_diagnostics(ui, f),
                                        Tab::About => tab_about(ui, f),
                                    }
                                });
                        });
                });
            });
        });
    if !open {
        f.ui.settings_open = false;
    }
}

fn section(ui: &mut Ui, title: &str) {
    ui.add_space(12.0);
    ui.label(
        RichText::new(title.to_uppercase())
            .size(10.5)
            .family(semibold())
            .color(pal(ui).muted),
    );
    ui.add_space(1.0);
}

fn hint(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(11.5).color(pal(ui).muted));
}

fn tab_general(ui: &mut Ui, f: &mut Frame) {
    section(ui, "Appearance");
    let before = f.settings.general.theme;
    ui.horizontal(|ui| {
        ui.radio_value(
            &mut f.settings.general.theme,
            Theme::System,
            "Follow system",
        );
        ui.radio_value(&mut f.settings.general.theme, Theme::Light, "Light");
        ui.radio_value(&mut f.settings.general.theme, Theme::Dark, "Dark");
    });
    if before != f.settings.general.theme {
        let dark = match f.settings.general.theme {
            Theme::Dark => true,
            Theme::Light => false,
            Theme::System => ui
                .ctx()
                .system_theme()
                .map(|t| t == egui::Theme::Dark)
                .unwrap_or(true),
        };
        apply_style(ui.ctx(), dark);
        f.actions.push(Action::SettingsChanged);
    }
    let mut changed = false;
    changed |= ui
        .checkbox(&mut f.settings.general.show_status_bar, "Show status bar")
        .changed();
    changed |= ui
        .checkbox(
            &mut f.settings.general.autohide_toolbar_fullscreen,
            "Auto-hide the toolbar in fullscreen (move the pointer to the top edge to show it)",
        )
        .changed();
    let mut top = f.settings.general.always_on_top;
    if ui
        .checkbox(&mut top, "Keep the window on top of others")
        .changed()
    {
        f.actions.push(Action::SetAlwaysOnTop(top));
    }
    section(ui, "Files");
    for (label, dir, action) in [
        (
            "Screenshots",
            &mut f.settings.general.screenshot_dir,
            Action::OpenScreenshots,
        ),
        (
            "Recordings",
            &mut f.settings.general.recording_dir,
            Action::OpenRecordings,
        ),
    ] {
        ui.horizontal(|ui| {
            ui.label(format!("{label}:"));
            let mut text = dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let r = ui.add(
                egui::TextEdit::singleline(&mut text)
                    .hint_text("Default (Pictures/Videos › TetherKVM)")
                    .desired_width(260.0),
            );
            if r.changed() {
                *dir = if text.trim().is_empty() {
                    None
                } else {
                    Some(text.trim().into())
                };
                changed = true;
            }
            if ui.button("Open").clicked() {
                f.actions.push(action);
            }
        });
    }
    hint(ui, "Screenshots (PNG) and recordings (MJPEG AVI) are only saved when you ask for them. Nothing leaves this computer.");
    section(ui, "Shortcuts (when not controlling the target)");
    let p = if cfg!(target_os = "macos") {
        "Cmd"
    } else {
        "Ctrl"
    };
    for (k, d) in [
        ("F11".to_string(), "Fullscreen"),
        (format!("{p}+Shift+S"), "Screenshot"),
        (format!("{p}+Shift+R"), "Start/stop recording"),
        (format!("{p}+Shift+V"), "Type the clipboard into the target"),
        (format!("{p}+Shift+K"), "On-screen keyboard"),
        (format!("{p}+,"), "Settings"),
        (format!("{p}+ +/−/0"), "Zoom in / out / reset"),
    ] {
        ui.horizontal(|ui| {
            ui.label(RichText::new(k).monospace());
            ui.label(RichText::new(d).weak());
        });
    }
    if changed {
        f.actions.push(Action::SettingsChanged);
    }
}

fn tab_video(ui: &mut Ui, f: &mut Frame) {
    section(ui, "Device");
    ui.label(match &f.ui.video.device {
        Some(d) => format!("{} ({})", d.name, d.id),
        None => "None".into(),
    });
    if let Some(m) = f.ui.video.mode {
        ui.label(format!("Mode: {m}"));
    }
    hint(ui, "Choose the device and mode from the video menu in the toolbar. The choice is remembered by USB identity, so it survives re-plugging into another port.");
    let mut changed = false;
    changed |= ui
        .checkbox(
            &mut f.settings.video.detect_no_signal,
            "Detect the capture card's \"no signal\" colour bars",
        )
        .changed();
    if changed {
        f.actions.push(Action::VideoSettingsChanged);
    }
    section(ui, "Picture");
    let mut adj = false;
    ui.horizontal(|ui| {
        ui.label("Brightness");
        adj |= ui
            .add(egui::Slider::new(
                &mut f.settings.video.brightness,
                -0.5..=0.5,
            ))
            .changed();
    });
    ui.horizontal(|ui| {
        ui.label("Contrast");
        adj |= ui
            .add(egui::Slider::new(&mut f.settings.video.contrast, 0.5..=2.0))
            .changed();
    });
    ui.horizontal(|ui| {
        ui.label("Saturation");
        adj |= ui
            .add(egui::Slider::new(
                &mut f.settings.video.saturation,
                0.0..=2.0,
            ))
            .changed();
    });
    ui.horizontal(|ui| {
        ui.label("Gamma");
        adj |= ui
            .add(egui::Slider::new(&mut f.settings.video.gamma, 0.5..=2.5))
            .changed();
    });
    if ui.button("Reset picture").clicked() {
        f.settings.video.brightness = 0.0;
        f.settings.video.contrast = 1.0;
        f.settings.video.saturation = 1.0;
        f.settings.video.gamma = 1.0;
        adj = true;
    }
    adj |= ui
        .checkbox(
            &mut f.settings.video.smooth_scaling,
            "Smooth scaling (off = sharp pixels, good for text at 1:1)",
        )
        .changed();
    hint(ui, "Adjustments are applied on the GPU while drawing; they cost no CPU and do not affect latency.");
    if adj {
        f.actions.push(Action::SettingsChanged);
    }
}

fn tab_input(ui: &mut Ui, f: &mut Frame) {
    let mut changed = false;
    section(ui, "Mouse");
    ui.horizontal(|ui| {
        let before = f.settings.mouse.mode;
        ui.radio_value(&mut f.settings.mouse.mode, MouseMode::Absolute, "Absolute");
        ui.radio_value(
            &mut f.settings.mouse.mode,
            MouseMode::Relative,
            "Relative (pointer lock)",
        );
        if before != f.settings.mouse.mode {
            let m = f.settings.mouse.mode;
            f.settings.mouse.mode = before;
            f.actions.push(Action::SetMouseMode(m));
        }
    });
    hint(ui, "Absolute suits Windows, macOS and Linux desktops. Use Relative for BIOS/UEFI setup, installers and games.");
    ui.horizontal(|ui| {
        ui.label("Relative sensitivity");
        changed |= ui
            .add(egui::Slider::new(&mut f.settings.mouse.sensitivity, 0.1..=5.0).logarithmic(true))
            .changed();
    });
    ui.horizontal(|ui| {
        ui.label("Scroll speed (detents per notch)");
        changed |= ui
            .add(
                egui::Slider::new(&mut f.settings.mouse.scroll_sensitivity, 0.25..=8.0)
                    .logarithmic(true),
            )
            .changed();
    });
    ui.horizontal(|ui| {
        ui.label("Trackpad pixels per detent");
        changed |= ui
            .add(
                egui::Slider::new(&mut f.settings.mouse.scroll_pixels_per_detent, 5.0..=200.0)
                    .logarithmic(true),
            )
            .changed();
    });
    changed |= ui
        .checkbox(
            &mut f.settings.mouse.invert_scroll,
            "Invert scrolling direction",
        )
        .changed();
    changed |= ui
        .checkbox(
            &mut f.settings.mouse.horizontal_as_shift_wheel,
            "Horizontal scrolling as Shift+wheel",
        )
        .changed();
    changed |= ui
        .checkbox(
            &mut f.settings.mouse.side_buttons_as_navigation,
            "Back/forward buttons send Alt+←/Alt+→",
        )
        .changed();
    hint(ui, "The CH9329 reports three buttons and one vertical wheel; side buttons and horizontal scrolling are translated as above.");
    changed |= ui
        .checkbox(
            &mut f.settings.mouse.hide_cursor_absolute,
            "Hide the local cursor while controlling in absolute mode",
        )
        .changed();
    changed |= ui
        .checkbox(
            &mut f.settings.mouse.absolute_hover,
            "Absolute mode: move the target cursor on hover, without clicking first",
        )
        .changed();
    section(ui, "Releasing control");
    ui.horizontal(|ui| {
        ui.label("Release shortcut");
        egui::ComboBox::from_id_salt("release")
            .selected_text(f.settings.keyboard.release_shortcut.label())
            .show_ui(ui, |ui| {
                for r in ReleaseShortcut::ALL {
                    changed |= ui
                        .selectable_value(&mut f.settings.keyboard.release_shortcut, r, r.label())
                        .changed();
                }
            });
    });
    changed |= ui
        .checkbox(
            &mut f.settings.keyboard.esc_hold_release,
            "Hold Escape to release (a short tap still reaches the target)",
        )
        .changed();
    if f.settings.keyboard.esc_hold_release {
        ui.horizontal(|ui| {
            ui.label("Hold time");
            let mut ms = f.settings.keyboard.esc_hold_ms as f64;
            if ui
                .add(egui::Slider::new(&mut ms, 300.0..=2000.0).suffix(" ms"))
                .changed()
            {
                f.settings.keyboard.esc_hold_ms = ms as u64;
                changed = true;
            }
        });
    }
    hint(ui, "Switching to another window also releases control, and every key and button on the target is released.");
    section(ui, "Keyboard");
    ui.horizontal(|ui| {
        ui.label("Modifier mapping");
        egui::ComboBox::from_id_salt("modmap")
            .selected_text(f.settings.keyboard.modifier_mapping.label())
            .show_ui(ui, |ui| {
                for m in ModifierMapping::ALL {
                    changed |= ui
                        .selectable_value(&mut f.settings.keyboard.modifier_mapping, m, m.label())
                        .changed();
                }
            });
    });
    changed |= ui
        .checkbox(
            &mut f.settings.keyboard.capture_system_shortcuts,
            "Send system shortcuts (Win key, Alt+Tab) to the target while controlling",
        )
        .changed();
    hint(ui, platform_shortcut_note());
    section(ui, "Typing text (paste)");
    ui.horizontal(|ui| {
        ui.label("Target keyboard layout");
        egui::ComboBox::from_id_salt("layout")
            .selected_text(f.settings.keyboard.target_layout.label())
            .show_ui(ui, |ui| {
                for l in KbLayout::ALL {
                    changed |= ui
                        .selectable_value(&mut f.settings.keyboard.target_layout, l, l.label())
                        .changed();
                }
            });
    });
    ui.horizontal(|ui| {
        ui.label("Delay between characters");
        let mut d = f.settings.keyboard.type_delay_ms as f64;
        if ui
            .add(egui::Slider::new(&mut d, 0.0..=100.0).suffix(" ms"))
            .changed()
        {
            f.settings.keyboard.type_delay_ms = d as u64;
            changed = true;
        }
    });
    hint(ui, "Live typing forwards physical key positions, so it works with any layout as long as this computer and the target use the same one. Pasting needs the target's layout.");
    if changed {
        f.actions.push(Action::SettingsChanged);
    }
}

fn platform_shortcut_note() -> &'static str {
    if cfg!(target_os = "windows") {
        "Uses a low-level keyboard hook while controlling. Ctrl+Alt+Delete is always handled by Windows; use Keys › System › Ctrl+Alt+Delete."
    } else if cfg!(target_os = "macos") {
        "macOS keeps CmdTab, CmdSpace and Mission Control shortcuts for itself; use the Keys menu to send them. All other Cmd shortcuts reach the target."
    } else {
        "Works on X11 (keyboard grab). On Wayland the compositor keeps its own shortcuts; use the Keys menu to send them."
    }
}

fn tab_controller(ui: &mut Ui, f: &mut Frame) {
    let h = f.ui.hid.clone();
    section(ui, "Connection");
    ui.label(h.summary());
    if let Some(p) = &h.port {
        ui.label(format!("Port: {}", p.display_name()));
        if let Some(u) = &p.usb {
            ui.label(format!(
                "USB {:04x}:{:04x}{}{}",
                u.vid,
                u.pid,
                u.product
                    .as_ref()
                    .map(|s| format!(" · {s}"))
                    .unwrap_or_default(),
                u.serial
                    .as_ref()
                    .map(|s| format!(" · S/N {s}"))
                    .unwrap_or_default()
            ));
        }
        ui.label(format!("Baud rate: {}", h.baud));
    }
    if let Some(c) = h.chip {
        ui.label(format!(
            "CH9329 firmware {} · target USB {}",
            c.version_string(),
            if c.target_connected {
                "enumerated"
            } else {
                "not connected"
            }
        ));
    }
    let mut changed = false;
    changed |= ui
        .checkbox(
            &mut f.settings.hid.auto_connect,
            "Connect automatically to likely KVM cables (CH340/CH341/CP210x/FTDI/PL2303)",
        )
        .changed();
    changed |= ui
        .checkbox(
            &mut f.settings.hid.auto_baud,
            "Try other baud rates if the preferred one gets no answer",
        )
        .changed();
    ui.horizontal(|ui| {
        ui.label("Chip address");
        let mut a = f.settings.hid.address as u32;
        if ui
            .add(egui::DragValue::new(&mut a).range(0..=254))
            .changed()
        {
            f.settings.hid.address = a as u8;
            changed = true;
        }
        hint(ui, "0 = default (accepts any)");
    });
    if changed {
        f.actions.push(Action::SettingsChanged);
    }
    section(ui, "CH9329 configuration");
    match &h.chip_config {
        Some(c) => {
            egui::Grid::new("cfg").num_columns(2).show(ui, |ui| {
                ui.label("Working mode");
                ui.label(format!(
                    "{} (0x{:02X}{})",
                    c.work_mode_label(),
                    c.work_mode(),
                    if c.work_mode_from_pins() {
                        ", set by MODE pins"
                    } else {
                        ""
                    }
                ));
                ui.end_row();
                ui.label("Serial mode");
                ui.label(match c.serial_mode() & 0x03 {
                    0 => "Protocol (required)",
                    1 => "ASCII",
                    _ => "Pass-through",
                });
                ui.end_row();
                ui.label("Configured baud");
                ui.label(c.baud().to_string());
                ui.end_row();
                ui.label("Address");
                ui.label(format!("0x{:02X}", c.address()));
                ui.end_row();
                let (vid, pid) = c.vid_pid();
                ui.label("USB identity");
                ui.label(format!("{vid:04x}:{pid:04x}"));
                ui.end_row();
            });
        }
        None => hint(ui, "Not read yet."),
    }
    ui.horizontal(|ui| {
        if ui.add_enabled(h.is_connected(), egui::Button::new("Read")).clicked() {
            f.actions.push(Action::ReadChipConfig);
        }
        ui.label("Set baud rate to");
        egui::ComboBox::from_id_salt("newbaud").selected_text(f.ui.baud_choice.to_string()).show_ui(ui, |ui| {
            for b in kvm_core::ch9329::COMMON_BAUDS {
                ui.selectable_value(&mut f.ui.baud_choice, b, b.to_string());
            }
        });
        if ui.add_enabled(h.is_connected(), egui::Button::new("Write")).clicked() {
            let b = f.ui.baud_choice;
            f.ui.confirm = Some((
                format!("Configure the CH9329 for {b} baud?"),
                "This also sets keyboard+mouse mode and protocol mode. The change takes effect after the controller is power-cycled (unplug and reconnect the KVM cable).".into(),
                Action::ConfigureBaud(b),
            ));
        }
    });
    if ui
        .add_enabled(
            h.is_connected(),
            egui::Button::new("Restore factory defaults…"),
        )
        .clicked()
    {
        f.ui.confirm = Some((
            "Restore CH9329 factory defaults?".into(),
            "Resets baud rate (9600), mode and USB strings after the next power cycle.".into(),
            Action::FactoryReset,
        ));
    }
    hint(ui, "115200 baud gives the smoothest mouse; the factory default is 9600. The app detects either automatically.");
}

fn tab_audio(ui: &mut Ui, f: &mut Frame) {
    #[cfg(not(feature = "audio"))]
    {
        hint(ui, "This build was compiled without audio support.");
        let _ = f;
    }
    #[cfg(feature = "audio")]
    {
        if f.ui.audio_inputs.is_empty() && f.ui.audio_outputs.is_empty() {
            f.ui.audio_inputs = kvm_audio::list_inputs();
            f.ui.audio_outputs = kvm_audio::list_outputs();
        }
        let mut changed = ui
            .checkbox(
                &mut f.settings.audio.enabled,
                "Play the capture card's audio on this computer",
            )
            .changed();
        hint(ui, "Audio is played locally with a ~40 ms buffer and is never recorded unless you record video (recordings are video-only).");
        ui.horizontal(|ui| {
            ui.label("Input");
            let sel = f
                .settings
                .audio
                .input
                .clone()
                .unwrap_or_else(|| "Automatic (capture card)".into());
            egui::ComboBox::from_id_salt("ain")
                .selected_text(sel)
                .width(300.0)
                .show_ui(ui, |ui| {
                    changed |= ui
                        .selectable_value(
                            &mut f.settings.audio.input,
                            None,
                            "Automatic (capture card)",
                        )
                        .changed();
                    for n in &f.ui.audio_inputs {
                        changed |= ui
                            .selectable_value(&mut f.settings.audio.input, Some(n.clone()), n)
                            .changed();
                    }
                });
        });
        ui.horizontal(|ui| {
            ui.label("Output");
            let sel = f
                .settings
                .audio
                .output
                .clone()
                .unwrap_or_else(|| "System default".into());
            egui::ComboBox::from_id_salt("aout")
                .selected_text(sel)
                .width(300.0)
                .show_ui(ui, |ui| {
                    changed |= ui
                        .selectable_value(&mut f.settings.audio.output, None, "System default")
                        .changed();
                    for n in &f.ui.audio_outputs {
                        changed |= ui
                            .selectable_value(&mut f.settings.audio.output, Some(n.clone()), n)
                            .changed();
                    }
                });
        });
        ui.horizontal(|ui| {
            if ui.button("Refresh devices").clicked() {
                f.ui.audio_inputs = kvm_audio::list_inputs();
                f.ui.audio_outputs = kvm_audio::list_outputs();
            }
            if ui.button("Restart audio").clicked() {
                f.actions.push(Action::RestartAudio);
            }
        });
        if let Some((st, _)) = &f.ui.audio {
            ui.label(
                RichText::new(format!(
                    "{} · {} Hz · buffer {} ms · underruns {} · overruns {}",
                    if st.running { "Playing" } else { "Stopped" },
                    st.sample_rate,
                    st.buffered_ms,
                    st.underruns,
                    st.overruns
                ))
                .small(),
            );
            if let Some(e) = &st.error {
                ui.label(RichText::new(e).color(WARN));
            }
        }
        if cfg!(target_os = "macos") {
            hint(ui, "macOS asks for microphone permission the first time, because the capture card's audio is an input device.");
        }
        if changed {
            f.actions.push(Action::AudioChanged);
            f.actions.push(Action::RestartAudio);
        }
    }
}

fn tab_macros(ui: &mut Ui, f: &mut Frame) {
    hint(ui, "One step per line: a key combination (Ctrl+Alt+Delete), 'wait 500', 'type: text', 'hold Shift', 'release Shift', 'release all', 'media Mute', 'repeat 3 Tab'. Lines starting with # are comments.");
    f.ui.macro_errors.resize(f.settings.macros.len(), None);
    let mut remove = None;
    let mut changed = false;
    for i in 0..f.settings.macros.len() {
        ui.add_space(4.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            let m = &mut f.settings.macros[i];
            ui.horizontal(|ui| {
                changed |= ui
                    .add(egui::TextEdit::singleline(&mut m.name).desired_width(180.0))
                    .changed();
                changed |= ui.checkbox(&mut m.pinned, "Toolbar button").changed();
                changed |= ui.checkbox(&mut m.confirm, "Ask first").changed();
                if ui.button("Run").clicked() {
                    f.actions.push(Action::RunMacro(i));
                }
                if ui.button("Delete").clicked() {
                    remove = Some(i);
                }
            });
            let r = ui.add(
                egui::TextEdit::multiline(&mut m.script)
                    .desired_rows(2)
                    .code_editor()
                    .desired_width(f32::INFINITY),
            );
            if r.changed() {
                changed = true;
                f.ui.macro_errors[i] = macros::parse(&m.script).err().map(|e| e.to_string());
            }
            if let Some(e) = &f.ui.macro_errors[i] {
                ui.label(RichText::new(e).color(ERR).small());
            }
        });
    }
    if let Some(i) = remove {
        f.settings.macros.remove(i);
        f.ui.macro_errors.remove(i);
        changed = true;
    }
    ui.horizontal(|ui| {
        if ui.button("+ New macro").clicked() {
            f.settings.macros.push(Macro {
                name: "New macro".into(),
                script: "Ctrl+Alt+Delete".into(),
                pinned: false,
                confirm: false,
            });
            changed = true;
        }
        if ui.button("Restore examples").clicked() {
            for m in macros::default_macros() {
                if !f.settings.macros.iter().any(|x| x.name == m.name) {
                    f.settings.macros.push(m);
                }
            }
            changed = true;
        }
    });
    if changed {
        f.actions.push(Action::SettingsChanged);
    }
}

fn tab_profiles(ui: &mut Ui, f: &mut Frame) {
    hint(ui, "A profile remembers a capture card, a HID cable (by USB identity), the baud rate, mouse mode and keyboard settings — handy when you move between several KVM setups.");
    let mut remove = None;
    for (i, p) in f.settings.profiles.iter().enumerate() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(&p.name).strong());
            ui.label(
                RichText::new(format!(
                    "{} · {} · {} baud",
                    p.video
                        .as_ref()
                        .map(|v| v.name.as_str())
                        .unwrap_or("any video"),
                    p.serial
                        .as_ref()
                        .map(|s| s.path.as_str())
                        .unwrap_or("any serial"),
                    p.baud
                ))
                .weak()
                .small(),
            );
            if ui.button("Apply").clicked() {
                f.actions.push(Action::ApplyProfile(i));
            }
            if ui.button("Delete").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        f.settings.profiles.remove(i);
        f.actions.push(Action::SettingsChanged);
    }
    ui.separator();
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut f.ui.new_profile_name)
                .hint_text("Profile name")
                .desired_width(200.0),
        );
        let name = f.ui.new_profile_name.trim().to_string();
        if ui
            .add_enabled(!name.is_empty(), egui::Button::new("Save current setup"))
            .clicked()
        {
            let p = Profile {
                name,
                serial: f
                    .ui
                    .hid
                    .port
                    .as_ref()
                    .map(SerialDeviceRef::from)
                    .or_else(|| f.settings.hid.device.clone()),
                video: f
                    .ui
                    .video
                    .device
                    .clone()
                    .or_else(|| f.settings.video.device.clone()),
                baud: f.settings.hid.baud,
                mouse_mode: f.settings.mouse.mode,
                target_layout: f.settings.keyboard.target_layout,
                modifier_mapping: f.settings.keyboard.modifier_mapping,
            };
            f.settings.profiles.retain(|x| x.name != p.name);
            f.settings.profiles.push(p);
            f.ui.new_profile_name.clear();
            f.actions.push(Action::SettingsChanged);
        }
    });
}

fn rss_mb() -> Option<f64> {
    #[cfg(target_os = "linux")]
    {
        let s = std::fs::read_to_string("/proc/self/statm").ok()?;
        let pages: f64 = s.split_whitespace().nth(1)?.parse().ok()?;
        Some(pages * 4096.0 / 1_048_576.0)
    }
    #[cfg(not(target_os = "linux"))]
    None
}

fn tab_diagnostics(ui: &mut Ui, f: &mut Frame) {
    let v = f.ui.video.clone();
    let h = f.ui.hid.clone();
    let ms = |d: Duration| format!("{:.1} ms", d.as_secs_f64() * 1000.0);
    egui::Grid::new("diag")
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            let row = |ui: &mut Ui, k: &str, val: String| {
                ui.label(k);
                ui.label(RichText::new(val).monospace());
                ui.end_row();
            };
            row(ui, "Video state", video_state_text(&v.state));
            row(
                ui,
                "Device",
                v.device
                    .as_ref()
                    .map(|d| format!("{} ({})", d.name, d.id))
                    .unwrap_or("—".into()),
            );
            row(
                ui,
                "Mode",
                v.mode.map(|m| m.to_string()).unwrap_or("—".into()),
            );
            row(
                ui,
                "Capture rate",
                format!("{:.1} fps", v.stats.capture_fps),
            );
            row(
                ui,
                "Display rate",
                format!("{:.1} fps", f.stats.display_fps),
            );
            row(ui, "MJPEG decode", format!("{:.2} ms", v.stats.decode_ms));
            row(ui, "Capture → upload", ms(f.stats.pipeline_latency));
            row(
                ui,
                "Frames / skipped / bad",
                format!(
                    "{} / {} / {}",
                    v.stats.frames, v.stats.dropped, v.stats.decode_errors
                ),
            );
            row(
                ui,
                "Frame size",
                format!("{} KiB", v.stats.bytes_per_frame / 1024),
            );
            row(ui, "GPU", f.gpu.clone().unwrap_or("—".into()));
            row(ui, "HID state", h.summary());
            row(
                ui,
                "HID port",
                h.port
                    .as_ref()
                    .map(|p| p.display_name())
                    .unwrap_or("—".into()),
            );
            row(ui, "Baud", h.baud.to_string());
            row(
                ui,
                "Packets / errors / timeouts",
                format!(
                    "{} / {} / {}",
                    h.stats.packets, h.stats.errors, h.stats.timeouts
                ),
            );
            row(
                ui,
                "Round trip (avg / last)",
                format!("{} / {}", ms(h.stats.avg_rtt), ms(h.stats.last_rtt)),
            );
            row(
                ui,
                "Bad checksums / dropped inputs",
                format!("{} / {}", h.stats.bad_checksums, h.stats.dropped_inputs),
            );
            if let Some(e) = &h.last_error {
                row(ui, "Last HID error", e.clone());
            }
            row(
                ui,
                "Startup → window",
                f.stats.startup_to_window.map(ms).unwrap_or("—".into()),
            );
            row(
                ui,
                "Startup → first frame",
                f.stats.startup_to_first_frame.map(ms).unwrap_or("—".into()),
            );
            row(
                ui,
                "Memory (resident)",
                rss_mb()
                    .map(|m| format!("{m:.1} MiB"))
                    .unwrap_or("n/a on this OS".into()),
            );
            if let Some(sz) = f.video_size {
                row(ui, "Texture", format!("{}×{}", sz.0, sz.1));
            }
        });
    ui.add_space(6.0);
    if let Some(p) = crate::logger::log_path() {
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Log: {}", p.display())).small());
            if ui.small_button("Open folder").clicked() {
                if let Some(d) = p.parent() {
                    f.actions.push(Action::OpenPath(d.to_path_buf()));
                }
            }
        });
    }
    ui.ctx().request_repaint_after(Duration::from_millis(500));
}

const THIRD_PARTY: &str = include_str!("../../THIRD_PARTY_LICENSES.md");
const LICENSE: &str = include_str!("../../LICENSE");

fn tab_about(ui: &mut Ui, _f: &mut Frame) {
    ui.label(
        RichText::new(format!("{} {}", crate::APP_NAME, crate::VERSION))
            .size(18.0)
            .strong(),
    );
    ui.label("A lightweight, offline USB KVM client for HDMI capture cards and CH9329 keyboard/mouse controllers.");
    ui.add_space(4.0);
    ui.label("Licence: GNU GPL v3.0 or later.");
    ui.label("Source code, releases and issues: github.com/palermostest25/TetherKVM");
    ui.label("Based on ideas and protocol work from DezKVM-Go by Toby Chui (GPL-3.0) and LinkKVM (MIT). CH9329 protocol implemented from the WCH datasheet.");
    section(ui, "Privacy");
    hint(ui, "No network connections, accounts, analytics or telemetry. Video, keystrokes and clipboard contents are never stored unless you explicitly take a screenshot, record, or paste.");
    ui.collapsing("Third-party software", |ui| {
        egui::ScrollArea::vertical()
            .max_height(260.0)
            .id_salt("tp")
            .show(ui, |ui| {
                ui.label(RichText::new(THIRD_PARTY).monospace().small());
            });
    });
    ui.collapsing("GNU General Public License v3", |ui| {
        egui::ScrollArea::vertical()
            .max_height(260.0)
            .id_salt("gpl")
            .show(ui, |ui| {
                ui.label(RichText::new(LICENSE).monospace().small());
            });
    });
}

// ----- on-screen keyboard ---------------------------------------------------------

fn osk_window(ctx: &egui::Context, f: &mut Frame) {
    if !f.ui.osk_open {
        return;
    }
    let mut open = true;
    egui::Window::new("On-screen keyboard")
        .open(&mut open)
        .pivot(Align2::CENTER_BOTTOM)
        .default_pos(ctx.content_rect().center_bottom() - Vec2::new(0.0, 36.0))
        .resizable(false)
        .collapsible(true)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(3.0, 3.0);
            let rows: &[&[(&str, f32)]] = &[
                &[
                    ("Esc", 1.0),
                    ("F1", 1.0),
                    ("F2", 1.0),
                    ("F3", 1.0),
                    ("F4", 1.0),
                    ("F5", 1.0),
                    ("F6", 1.0),
                    ("F7", 1.0),
                    ("F8", 1.0),
                    ("F9", 1.0),
                    ("F10", 1.0),
                    ("F11", 1.0),
                    ("F12", 1.0),
                    ("PrintScreen", 1.3),
                    ("Delete", 1.2),
                ],
                &[
                    ("`", 1.0),
                    ("1", 1.0),
                    ("2", 1.0),
                    ("3", 1.0),
                    ("4", 1.0),
                    ("5", 1.0),
                    ("6", 1.0),
                    ("7", 1.0),
                    ("8", 1.0),
                    ("9", 1.0),
                    ("0", 1.0),
                    ("-", 1.0),
                    ("=", 1.0),
                    ("Backspace", 2.0),
                ],
                &[
                    ("Tab", 1.5),
                    ("q", 1.0),
                    ("w", 1.0),
                    ("e", 1.0),
                    ("r", 1.0),
                    ("t", 1.0),
                    ("y", 1.0),
                    ("u", 1.0),
                    ("i", 1.0),
                    ("o", 1.0),
                    ("p", 1.0),
                    ("[", 1.0),
                    ("]", 1.0),
                    ("\\", 1.5),
                ],
                &[
                    ("CapsLock", 1.8),
                    ("a", 1.0),
                    ("s", 1.0),
                    ("d", 1.0),
                    ("f", 1.0),
                    ("g", 1.0),
                    ("h", 1.0),
                    ("j", 1.0),
                    ("k", 1.0),
                    ("l", 1.0),
                    (";", 1.0),
                    ("'", 1.0),
                    ("Enter", 2.2),
                ],
                &[
                    ("LeftShift", 2.3),
                    ("z", 1.0),
                    ("x", 1.0),
                    ("c", 1.0),
                    ("v", 1.0),
                    ("b", 1.0),
                    ("n", 1.0),
                    ("m", 1.0),
                    (",", 1.0),
                    (".", 1.0),
                    ("/", 1.0),
                    ("RightShift", 2.7),
                ],
                &[
                    ("LeftCtrl", 1.5),
                    ("LeftGui", 1.3),
                    ("LeftAlt", 1.3),
                    ("Space", 6.0),
                    ("RightAlt", 1.3),
                    ("ContextMenu", 1.3),
                    ("RightCtrl", 1.5),
                ],
            ];
            let unit = 30.0;
            for row in rows {
                ui.horizontal(|ui| {
                    for (name, w) in *row {
                        let Some(usage) = keys::parse_key(name) else {
                            continue;
                        };
                        let label = if name.len() == 1 {
                            name.to_uppercase()
                        } else {
                            keys::label(usage)
                        };
                        let is_mod = keys::modifier_bit(usage);
                        let latched = is_mod.is_some_and(|b| f.ui.osk_mods & b != 0);
                        let btn = egui::Button::new(RichText::new(label).small())
                            .min_size(Vec2::new(unit * w, 26.0))
                            .selected(latched);
                        if ui.add(btn).clicked() {
                            if let Some(bit) = is_mod {
                                f.ui.osk_mods ^= bit; // sticky modifier
                            } else {
                                let mut chord = String::new();
                                for b in 0..8u8 {
                                    if f.ui.osk_mods & (1 << b) != 0 {
                                        chord.push_str(&keys::name(0xE0 + b));
                                        chord.push('+');
                                    }
                                }
                                chord.push_str(&keys::name(usage));
                                f.actions.push(Action::Chord(chord));
                                f.ui.osk_mods = 0;
                            }
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                for name in [
                    "Insert",
                    "Home",
                    "End",
                    "PageUp",
                    "PageDown",
                    "Left",
                    "Up",
                    "Down",
                    "Right",
                    "NumLock",
                    "ScrollLock",
                    "Pause",
                ] {
                    let Some(usage) = keys::parse_key(name) else {
                        continue;
                    };
                    if ui
                        .add(
                            egui::Button::new(RichText::new(keys::label(usage)).small())
                                .min_size(Vec2::new(30.0, 24.0)),
                        )
                        .clicked()
                    {
                        let mut chord = String::new();
                        for b in 0..8u8 {
                            if f.ui.osk_mods & (1 << b) != 0 {
                                chord.push_str(&keys::name(0xE0 + b));
                                chord.push('+');
                            }
                        }
                        chord.push_str(&keys::name(usage));
                        f.actions.push(Action::Chord(chord));
                        f.ui.osk_mods = 0;
                    }
                }
            });
            hint(
                ui,
                "Modifiers are sticky: click Ctrl, then Alt, then Delete.",
            );
        });
    if !open {
        f.ui.osk_open = false;
    }
}

// ----- paste ---------------------------------------------------------------------

fn paste_window(ctx: &egui::Context, f: &mut Frame) {
    if !f.ui.paste_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Type text into the target")
        .open(&mut open)
        .pivot(Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
        .default_width(420.0)
        .show(ctx, |ui| {
            ui.add(
                egui::TextEdit::multiline(&mut f.ui.paste_text)
                    .desired_rows(6)
                    .desired_width(f32::INFINITY)
                    .hint_text("Text to type…"),
            );
            ui.horizontal(|ui| {
                ui.label("Target layout");
                let mut changed = false;
                egui::ComboBox::from_id_salt("pastelayout")
                    .selected_text(f.settings.keyboard.target_layout.label())
                    .show_ui(ui, |ui| {
                        for l in KbLayout::ALL {
                            changed |= ui
                                .selectable_value(
                                    &mut f.settings.keyboard.target_layout,
                                    l,
                                    l.label(),
                                )
                                .changed();
                        }
                    });
                if changed {
                    f.actions.push(Action::SettingsChanged);
                }
            });
            let (_, bad) = f
                .settings
                .keyboard
                .target_layout
                .text_to_strokes(&f.ui.paste_text);
            if !bad.is_empty() {
                let list: String = bad.iter().take(12).collect();
                ui.label(
                    RichText::new(format!(
                        "Cannot be typed on this layout (will be skipped): {list}"
                    ))
                    .color(WARN)
                    .small(),
                );
            }
            ui.horizontal(|ui| {
                let busy = f.ui.hid.job.is_some();
                if ui
                    .add_enabled(
                        !busy && f.ui.hid.is_connected() && !f.ui.paste_text.is_empty(),
                        egui::Button::new("Type"),
                    )
                    .clicked()
                {
                    f.actions.push(Action::TypeText(f.ui.paste_text.clone()));
                }
                if ui
                    .add_enabled(
                        !busy && f.ui.hid.is_connected(),
                        egui::Button::new("Type clipboard"),
                    )
                    .clicked()
                {
                    f.actions.push(Action::PasteClipboard);
                }
                if busy && ui.button("Stop").clicked() {
                    f.actions.push(Action::CancelJob);
                }
                if ui.button("Clear").clicked() {
                    f.ui.paste_text.clear();
                }
            });
            if let Some(job) = &f.ui.hid.job {
                ui.add(
                    egui::ProgressBar::new(job.done as f32 / job.total.max(1) as f32)
                        .show_percentage(),
                );
            }
            hint(
                ui,
                "Text is typed as keystrokes; the text itself is never stored.",
            );
        });
    if !open {
        f.ui.paste_open = false;
    }
}

// ----- dialogs & notifications ----------------------------------------------------------

fn confirm_dialog(ctx: &egui::Context, f: &mut Frame) {
    let Some((title, detail, action)) = f.ui.confirm.clone() else {
        return;
    };
    let r = egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
        ui.set_max_width(380.0);
        ui.label(RichText::new(&title).strong());
        ui.label(RichText::new(&detail).weak().monospace());
        ui.add_space(8.0);
        let mut result = None;
        ui.horizontal(|ui| {
            if ui.button("Cancel").clicked() {
                result = Some(false);
            }
            if ui.button(RichText::new("Continue").color(ACCENT)).clicked() {
                result = Some(true);
            }
        });
        result
    });
    match r.inner {
        Some(true) => {
            f.actions.push(action);
            f.ui.confirm = None;
        }
        Some(false) => f.ui.confirm = None,
        None if r.should_close() => f.ui.confirm = None,
        None => {}
    }
}

fn toasts(ctx: &egui::Context, f: &mut Frame) {
    let ttl = Duration::from_secs(6);
    f.ui.toasts.retain(|(_, t)| t.elapsed() < ttl);
    if f.ui.toasts.is_empty() {
        return;
    }
    let bottom = if f.settings.general.show_status_bar && !f.fullscreen {
        -38.0
    } else {
        -14.0
    };
    egui::Area::new(egui::Id::unique("toasts"))
        .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-14.0, bottom))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            ui.set_max_width(360.0);
            let p = pal(ui);
            let mut dismiss = None;
            for (i, (msg, _)) in f.ui.toasts.iter().enumerate() {
                let lower = msg.to_ascii_lowercase();
                let accent = if lower.contains("cannot")
                    || lower.contains("failed")
                    || lower.contains("error")
                    || lower.contains("lost")
                {
                    ERR
                } else if lower.contains("demo") || lower.contains("not ") || lower.contains("no ")
                {
                    WARN
                } else {
                    ACCENT
                };
                let r = egui::Frame::new()
                    .fill(ui.visuals().window_fill)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(10))
                    .shadow(ui.visuals().popup_shadow)
                    .inner_margin(egui::Margin {
                        left: 16,
                        right: 8,
                        top: 10,
                        bottom: 10,
                    })
                    .show(ui, |ui| {
                        ui.set_width(340.0);
                        ui.horizontal_top(|ui| {
                            ui.allocate_ui(Vec2::new(300.0, 0.0), |ui| {
                                ui.add(egui::Label::new(msg.as_str()).wrap());
                            });
                            ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                                if icons::button(ui, Icon::Close, false, Some(p.muted)).clicked() {
                                    dismiss = Some(i);
                                }
                            });
                        });
                    });
                let bar = egui::Rect::from_min_max(
                    r.response.rect.left_top() + Vec2::new(5.0, 9.0),
                    r.response.rect.left_bottom() + Vec2::new(8.0, -9.0),
                );
                ui.painter().rect_filled(bar, CornerRadius::same(2), accent);
                ui.add_space(6.0);
            }
            if let Some(i) = dismiss {
                f.ui.toasts.remove(i);
            }
        });
    ctx.request_repaint_after(Duration::from_millis(500));
}
