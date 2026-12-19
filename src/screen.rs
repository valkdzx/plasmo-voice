// The settings screen, drawn and driven as Plasmo Voice's: tabs along the top, a row per setting
// (its label, its control, a reset button), sliders, switches, lists and key buttons in the
// game's own widget sprites, and Plasmo Voice's icons. It is this mod's own screen
// (`ClientHost::mod_screen_open`): the screen hooks draw it and take its input while it is open.
//
// The screen hooks see the game read-only and may run apart from the ticks: they read the
// engine's copy (`voice::snapshot`), keep the settings through `voice::save`, and leave what
// needs the game (binding a key, showing the distance) to the next tick (`voice::queue`).

use crate::lang::tr;
use crate::voice::{self, Action, Overlay, TALK};
use crate::{ID, VERSION};
use mod_api::prelude::*;
use mod_api::*;
use proximity_voice_engine::icons::{self, Icon};
use proximity_voice_engine::{self as engine, Mode, Settings};
use std::sync::{LazyLock, Mutex, MutexGuard};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Devices,
    Volume,
    Activations,
    Overlay,
    Advanced,
    Keys,
}

const TABS: [(Tab, &str, &str); 6] = [
    (Tab::Devices, "Devices", "tabs/devices"),
    (Tab::Volume, "Volume", "tabs/volume"),
    (Tab::Activations, "Activations", "tabs/activation"),
    (Tab::Overlay, "Overlay", "tabs/overlay"),
    (Tab::Advanced, "Advanced", "tabs/advanced"),
    (Tab::Keys, "Keys", "tabs/hotkeys"),
];

const CORNERS: [&str; 4] = ["Top left", "Top right", "Bottom left", "Bottom right"];

/// What a row sets.
#[derive(Clone, Debug, PartialEq)]
enum Id {
    Threshold,
    Input,
    MicrophoneGain,
    InputDisabled,
    Output,
    Volume,
    NoiseGate,
    NoiseGateDb,
    Compressor,
    Limiter,
    Exponential,
    Occlusion,
    Panning,
    Line(String),
    Player(u128),
    Mode(String),
    Toggle(String),
    Distance(String),
    Hud,
    Corner,
    Speakers,
    Nametags,
    Key(String),
}

/// A row's control.
#[derive(Clone, Debug, PartialEq)]
enum Control {
    /// A slider at 0..1, with its text.
    Slider(f32, String),
    Switch(bool),
    /// A list: its options and the chosen one.
    Choice(Vec<String>, usize),
    /// A key: its name (`key.keyboard.v`).
    Key(String),
}

/// A button beside the control: a mute switch, or the microphone test.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Side {
    Mute(bool),
    Test(bool),
}

#[derive(Clone)]
enum Item {
    Header(String),
    Row { id: Id, icon: Option<&'static Icon>, label: String, control: Control, side: Option<Side> },
    Search,
}

#[derive(Clone, Default)]
struct State {
    tab: Tab,
    scroll: f32,
    dragging: Option<Id>,
    /// An open list: its row, options and the rectangle under its control.
    choice: Option<(Id, Vec<String>, [f32; 4])>,
    /// A key button waiting for a key.
    binding: Option<String>,
    search: String,
    searching: bool,
    /// The GUI's size, as the last frame drew it.
    size: [f32; 2],
}

impl State {
    /// The GUI's size: the last frame's, else what the hook worked out.
    fn gui(&self, fallback: [f32; 2]) -> [f32; 2] {
        if self.size[0] > 0.0 { self.size } else { fallback }
    }
}

static SCREEN: LazyLock<Mutex<Option<State>>> = LazyLock::new(Default::default);

fn screen() -> MutexGuard<'static, Option<State>> {
    SCREEN.lock().unwrap_or_else(|e| e.into_inner())
}

/// A copy of the screen's state while this mod's screen is open.
fn state(host: &dyn ClientHost) -> Option<State> {
    if host.mod_screen() != Some(ID) {
        return None;
    }
    screen().clone()
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    screen().as_mut().map(f)
}

const ROW: f32 = 24.0;
const HEADER: f32 = 20.0;
const TOP: f32 = 36.0;
const WHITE: u32 = 0xFFFF_FFFF;
const GREY: u32 = 0xFFA0_A0A0;

/// Open the screen (from the menu key or `/vc menu`, on the client thread).
pub(crate) fn open(host: &mut dyn ClientHost) {
    voice::refresh_devices();
    voice::with(|e| e.release_keys());
    if host.mod_screen_open(ID) {
        *screen() = Some(State::default());
    }
}

fn click_sound(host: &dyn ClientHost) {
    let _ = host.play_local_sound(&SoundPlay::ui("minecraft:ui.button.click"), 0);
}

fn percent(v: f32) -> (f32, String) {
    ((v / 2.0).clamp(0.0, 1.0), format!("{:.0}%", v * 100.0))
}

fn on_off(b: bool) -> &'static str {
    if b { "On" } else { "Off" }
}

fn row(id: Id, icon: Option<&'static Icon>, label: &str, control: Control, side: Option<Side>) -> Item {
    Item::Row { id, icon, label: tr(label), control, side }
}

fn device_choice(names: &[String], chosen: &Option<String>) -> Control {
    let mut options = vec!["System default".to_string()];
    let index = chosen.as_ref().and_then(|c| names.iter().position(|n| n == c)).map_or(0, |i| i + 1);
    options.extend(names.iter().cloned());
    Control::Choice(options, index)
}

/// The rows of `tab`, from the settings and what the server offers.
fn items(host: &dyn ClientHost, tab: Tab, search: &str) -> Vec<Item> {
    let s = voice::settings(host);
    let o = voice::overlay(host);
    let snap = voice::snapshot();
    let mut out = Vec::new();
    match tab {
        Tab::Devices => {
            out.push(Item::Header("Microphone".into()));
            let t = ((s.threshold_db + 60.0) / 60.0).clamp(0.0, 1.0);
            out.push(row(
                Id::Threshold,
                None,
                "Activation threshold",
                Control::Slider(t, format!("{:.0} dB", s.threshold_db)),
                Some(Side::Test(s.monitor)),
            ));
            out.push(row(Id::Input, None, "Microphone", device_choice(&snap.inputs, &s.input_device), None));
            let (v, t) = percent(s.microphone_gain);
            out.push(row(Id::MicrophoneGain, None, "Microphone volume", Control::Slider(v, t), None));
            out.push(row(Id::InputDisabled, None, "Disable input device", Control::Switch(s.input_disabled), None));
            out.push(Item::Header("Output device".into()));
            out.push(row(Id::Output, None, "Output device", device_choice(&snap.outputs, &s.output_device), None));
            let (v, t) = percent(s.volume);
            out.push(row(Id::Volume, None, "Voice chat volume", Control::Slider(v, t), None));
            out.push(row(Id::Occlusion, None, "Blocks muffle voices", Control::Switch(s.occlusion), None));
        }
        Tab::Volume => {
            out.push(Item::Header("Source volume".into()));
            for l in &snap.lines {
                let v = s.line_volumes.get(&l.name).copied().unwrap_or(l.default_volume);
                let (p, t) = percent(v);
                let icon = engine::texture::icon(&l.icon).or_else(|| icons::icon("speaker"));
                out.push(row(Id::Line(l.name.clone()), icon, &l.label, Control::Slider(p, t), Some(Side::Mute(v == 0.0))));
            }
            out.push(Item::Header("Player volume".into()));
            out.push(Item::Search);
            let search = search.to_lowercase();
            for p in &snap.players {
                if Some(p.id) == snap.me || !p.name.to_lowercase().contains(&search) {
                    continue;
                }
                let v = s.player_volumes.get(&p.id).copied().unwrap_or(1.0);
                let (pv, t) = percent(v);
                let icon = if p.voice_disabled {
                    icons::icon("headset_disabled")
                } else if p.microphone_muted || p.muted {
                    icons::icon("microphone_muted")
                } else {
                    icons::icon("speaker")
                };
                let muted = s.muted_players.contains(&p.id);
                out.push(row(Id::Player(p.id), icon, &p.name, Control::Slider(pv, t), Some(Side::Mute(muted))));
            }
        }
        Tab::Activations => {
            if snap.activations.is_empty() {
                out.push(Item::Header("No voice server here".into()));
            }
            for a in &snap.activations {
                out.push(Item::Header(a.label.clone()));
                let mine = s.activation(&a.name);
                let icon = engine::texture::icon(&a.icon).or_else(|| icons::icon("microphone"));
                let (options, index) = if a.proximity {
                    (vec!["Push to talk".to_string(), "Voice".to_string()], usize::from(mine.mode == Mode::Voice))
                } else {
                    let index = match mine.mode {
                        Mode::Inherit => 0,
                        Mode::PushToTalk => 1,
                        Mode::Voice => 2,
                    };
                    (vec!["As proximity".to_string(), "Push to talk".to_string(), "Voice".to_string()], index)
                };
                out.push(row(Id::Mode(a.name.clone()), icon, "Activation type", Control::Choice(options, index), None));
                out.push(row(Id::Toggle(a.name.clone()), None, "Key toggles", Control::Switch(mine.toggle), None));
                let label = format!("{} \"{}\"", tr("Distance"), a.label);
                match a.distances.as_slice() {
                    [] => {}
                    [-1, max] => {
                        let v = (a.distance - 1) as f32 / (*max - 1).max(1) as f32;
                        out.push(row(Id::Distance(a.name.clone()), None, &label, Control::Slider(v, a.distance.to_string()), None));
                    }
                    list => {
                        let options: Vec<String> = list.iter().map(|d| d.to_string()).collect();
                        let index = list.iter().position(|d| *d == a.distance).unwrap_or(0);
                        out.push(row(Id::Distance(a.name.clone()), None, &label, Control::Choice(options, index), None));
                    }
                }
            }
        }
        Tab::Overlay => {
            out.push(Item::Header("Activation icon".into()));
            out.push(row(Id::Hud, None, "Show icons", Control::Switch(o.shown), None));
            out.push(Item::Header("Overlay".into()));
            let corners = CORNERS.iter().map(|c| c.to_string()).collect();
            out.push(row(Id::Corner, None, "Overlay position", Control::Choice(corners, o.corner), None));
            out.push(row(Id::Speakers, None, "Enable overlay", Control::Switch(o.speakers), None));
            out.push(Item::Header("Entity icons".into()));
            out.push(row(Id::Nametags, None, "Marks over heads", Control::Switch(o.nametags), None));
        }
        Tab::Advanced => {
            out.push(Item::Header("Microphone filters".into()));
            out.push(row(Id::NoiseGate, None, "Noise gate", Control::Switch(s.noise_gate), None));
            let g = ((s.noise_gate_db + 80.0) / 60.0).clamp(0.0, 1.0);
            out.push(row(
                Id::NoiseGateDb,
                None,
                "Noise gate level",
                Control::Slider(g, format!("{:.0} dB", s.noise_gate_db)),
                None,
            ));
            out.push(row(Id::Compressor, None, "Compressor", Control::Switch(s.compressor), None));
            out.push(row(Id::Limiter, None, "Limiter", Control::Switch(s.limiter), None));
            out.push(Item::Header("Sound".into()));
            out.push(row(Id::Exponential, None, "Exponential distance falloff", Control::Switch(s.exponential_distance), None));
            out.push(row(Id::Panning, None, "Directional sound (left/right)", Control::Switch(s.panning), None));
        }
        Tab::Keys => {
            // The labels are the ones Options > Controls shows (the lang files).
            out.push(Item::Header("General".into()));
            for (name, _) in voice::KEYS.iter().filter(|(k, _)| *k != TALK) {
                let label = key_label(name);
                out.push(Item::Row {
                    id: Id::Key(name.to_string()),
                    icon: None,
                    label,
                    control: Control::Key(voice::key_of(host, name)),
                    side: None,
                });
            }
            out.push(Item::Header("Activations".into()));
            out.push(row(
                Id::Key(TALK.into()),
                icons::icon("microphone"),
                "Proximity: push to talk",
                Control::Key(voice::key_of(host, TALK)),
                None,
            ));
            for a in snap.activations.iter().filter(|a| !a.proximity) {
                let Some(name) = voice::activation_key(&snap.activations, &a.name) else { continue };
                out.push(Item::Row {
                    id: Id::Key(name.into()),
                    icon: engine::texture::icon(&a.icon),
                    label: format!("{}: {}", a.label, tr("Talk")),
                    control: Control::Key(voice::key_of(host, name)),
                    side: None,
                });
            }
        }
    }
    out
}

/// The fixed keys' names on the Keys tab.
fn key_label(name: &str) -> String {
    tr(match name {
        voice::MENU => "Voice menu",
        voice::MUTE => "Mute microphone",
        voice::DEAFEN => "Voice chat on/off",
        voice::DISTANCE_UP => "Proximity distance up",
        voice::DISTANCE_DOWN => "Proximity distance down",
        voice::OCCLUSION => "Blocks muffle voices on/off",
        other => other,
    })
}

/// The columns' x positions on a screen `w` wide.
struct Columns {
    label: f32,
    control: f32,
    width: f32,
    side: f32,
    reset: f32,
}

fn columns(w: f32) -> Columns {
    let c = (w / 2.0).floor();
    Columns { label: c - 180.0, control: c + 5.0, width: 150.0, side: c + 135.0, reset: c + 160.0 }
}

/// Each item with its top y (scrolled), and the content's height.
fn placed(items: Vec<Item>, scroll: f32) -> (Vec<(Item, f32)>, f32) {
    let start = TOP + 6.0 - scroll;
    let mut y = start;
    let mut out = Vec::new();
    for item in items {
        let h = if matches!(item, Item::Header(_)) { HEADER } else { ROW };
        out.push((item, y));
        y += h;
    }
    (out, y - start)
}

/// A control's width: narrower when a side button sits beside it.
fn control_width(c: &Columns, side: &Option<Side>) -> f32 {
    if side.is_some() { c.width - 25.0 } else { c.width }
}

fn hovered(cursor: [f32; 2], x: f32, y: f32, w: f32, h: f32) -> bool {
    cursor[0] >= x && cursor[0] < x + w && cursor[1] >= y && cursor[1] < y + h
}

/// Where along a slider `x` falls, 0..1.
fn slider_value(x0: f32, width: f32, x: f32) -> f32 {
    ((x - x0 - 4.0) / (width - 8.0)).clamp(0.0, 1.0)
}

fn button(draw: &mut dyn DrawContext, rect: [f32; 4], text: &Text, active: bool, hover: bool) {
    let _ = draw.widget_button(rect, text, active, hover);
}

/// A slider as the game's: the track, the handle at `v`, and its text in the middle.
fn slider(draw: &mut dyn DrawContext, [x, y, w, h]: [f32; 4], text: &str, v: f32, hover: bool) {
    let track = if hover { "gui/sprites/widget/slider_highlighted" } else { "gui/sprites/widget/slider" };
    draw.gui_nine_slice(track, [x, y, w, h], WHITE);
    let handle = if hover { "gui/sprites/widget/slider_handle_highlighted" } else { "gui/sprites/widget/slider_handle" };
    draw.gui_nine_slice(handle, [x + v.clamp(0.0, 1.0) * (w - 8.0), y, 8.0, h], WHITE);
    let tw = draw.text_width(text);
    draw.text(text, [x + (w - tw) / 2.0, y + (h - 8.0) / 2.0], WHITE, true);
}

fn icon_button(draw: &mut dyn DrawContext, cursor: [f32; 2], icon: Option<&Icon>, x: f32, y: f32) {
    let hover = hovered(cursor, x, y, 20.0, 20.0);
    button(draw, [x, y, 20.0, 20.0], &Text::literal(""), true, hover);
    if let Some(i) = icon {
        voice::draw_icon(draw, i, x + 2.0, y + 2.0, 16.0);
    }
}

/// Cut `text` to fit `width`.
fn fit(draw: &dyn DrawContext, text: &str, width: f32) -> String {
    let mut out = text.to_string();
    while draw.text_width(&out) > width && out.chars().count() > 1 {
        out.pop();
    }
    out
}

/// A key's name for a key button: `key.keyboard.v` is V; unbound is "None".
fn label_short(key: &str) -> String {
    voice::label(key)
}

fn title() -> String {
    format!("Proximity Voice {VERSION}")
}

pub(crate) fn draw(host: &dyn ClientHost, draw: &mut dyn DrawContext, mouse: [f32; 2]) {
    let Some(st) = state(host) else { return };
    let [w, h] = draw.size();
    with_state(|s| s.size = [w, h]);
    // Under an open list nothing else lights up.
    let cursor = if st.choice.is_some() { [-1.0, -1.0] } else { mouse };
    let s = voice::settings(host);
    let rows = items(host, st.tab, &st.search);
    draw.draw_menu_background([0.0, 0.0, w, h], true);
    draw.fill([0.0, 0.0, w, TOP - 4.0], 0x6E00_0000);
    // The title, the tabs and the two switches.
    let title = title();
    draw.text(&title, [8.0, 12.0], WHITE, true);
    let mut x = 16.0 + draw.text_width(&title);
    for (t, label, icon) in TABS {
        let text = tr(label);
        let tw = draw.text_width(&text) + 22.0;
        let hover = hovered(cursor, x, 6.0, tw, 20.0);
        button(draw, [x, 6.0, tw, 20.0], &Text::literal(""), t != st.tab, hover);
        let disabled = if t == st.tab { icons::icon(&format!("{icon}_disabled")) } else { None };
        if let Some(i) = disabled.or_else(|| icons::icon(icon)) {
            voice::draw_icon(draw, i, x + 5.0, 12.0, 8.0);
        }
        let color = if t == st.tab { GREY } else { WHITE };
        draw.text(&text, [x + 16.0, 12.0], color, true);
        x += tw + 4.0;
    }
    let mic = if s.microphone_muted { "microphone_muted" } else { "microphone" };
    let speaker = if s.deafened { "speaker_muted" } else { "speaker" };
    icon_button(draw, cursor, icons::icon(mic), w - 50.0, 6.0);
    icon_button(draw, cursor, icons::icon(speaker), w - 26.0, 6.0);
    // The rows, scrolled and clipped to the body.
    let c = columns(w);
    let (rows, _) = placed(rows, st.scroll);
    let clipped = draw.push_clip([0.0, TOP, w, h - TOP]).is_ok();
    for (item, y) in rows {
        if y + ROW <= TOP || y >= h {
            continue;
        }
        match item {
            Item::Header(text) => {
                let text = tr(&text);
                let tw = draw.text_width(&text);
                draw.text(&text, [(w - tw) / 2.0, y + 6.0], WHITE, true);
            }
            Item::Search => {
                let [bx, bw] = [c.label, c.reset + 20.0 - c.label];
                draw.fill([bx, y, bw, 20.0], if st.searching { WHITE } else { 0xFFA0_A0A0 });
                draw.fill([bx + 1.0, y + 1.0, bw - 2.0, 18.0], 0xFF00_0000);
                if st.search.is_empty() && !st.searching {
                    draw.text(&tr("Search"), [bx + 4.0, y + 6.0], 0xFF70_7070, false);
                } else {
                    let caret = if st.searching { "_" } else { "" };
                    let shown = fit(draw, &format!("{}{caret}", st.search), bw - 8.0);
                    draw.text(&shown, [bx + 4.0, y + 6.0], 0xFFE0_E0E0, true);
                }
            }
            Item::Row { id, icon, label, control, side } => {
                let mut lx = c.label;
                if let Some(i) = icon {
                    voice::draw_icon(draw, i, lx, y + 2.0, 16.0);
                    lx += 20.0;
                }
                let label = fit(draw, &label, c.control - lx - 6.0);
                draw.text(&label, [lx, y + 6.0], WHITE, true);
                let width = control_width(&c, &side);
                let hover = hovered(cursor, c.control, y, width, 20.0);
                match &control {
                    Control::Slider(v, text) => slider(draw, [c.control, y, width, 20.0], text, *v, hover),
                    Control::Switch(b) => {
                        let v = if *b { 1.0 } else { 0.0 };
                        slider(draw, [c.control, y, width, 20.0], &tr(on_off(*b)), v, hover);
                    }
                    Control::Choice(options, i) => {
                        button(draw, [c.control, y, width, 20.0], &Text::literal(""), true, hover);
                        let shown = fit(draw, &tr(options.get(*i).map_or("", String::as_str)), width - 22.0);
                        draw.text(&shown, [c.control + 6.0, y + 6.0], WHITE, true);
                        // The list's arrow.
                        for r in 0..4 {
                            let r = r as f32;
                            draw.fill([c.control + width - 13.0 + r, y + 8.0 + r, 7.0 - 2.0 * r, 1.0], WHITE);
                        }
                    }
                    Control::Key(key) => {
                        let waiting = matches!(&id, Id::Key(n) if st.binding.as_deref() == Some(n.as_str()));
                        let text = if waiting {
                            let mut style = mod_api::text::TextStyle::default();
                            style.color = Some("yellow".into());
                            Text::literal(format!("> {} <", label_short(key))).with_style(style)
                        } else {
                            Text::literal(label_short(key))
                        };
                        button(draw, [c.control, y, width, 20.0], &text, true, hover);
                    }
                }
                if let Some(side) = side {
                    let icon = match side {
                        Side::Mute(true) => "speaker_muted",
                        Side::Mute(false) => "speaker",
                        Side::Test(true) => "microphone_menu",
                        Side::Test(false) => "microphone_menu_disabled",
                    };
                    icon_button(draw, cursor, icons::icon(icon), c.side, y);
                }
                icon_button(draw, cursor, icons::icon("reset"), c.reset, y);
            }
        }
    }
    if clipped {
        let _ = draw.pop_clip();
    }
    // An open list, over everything.
    if let Some((_, options, [x, y, lw, lh])) = st.choice {
        draw.fill([x - 1.0, y - 1.0, lw + 2.0, lh + 2.0], WHITE);
        draw.fill([x, y, lw, lh], 0xFF00_0000);
        for (i, o) in options.iter().enumerate().take(12) {
            let oy = y + i as f32 * 14.0;
            if hovered(mouse, x, oy, lw, 14.0) {
                draw.fill([x, oy, lw, 14.0], 0xFF50_5050);
            }
            let shown = fit(draw, &tr(o), lw - 8.0);
            draw.text(&shown, [x + 4.0, oy + 3.0], WHITE, true);
        }
    }
}

fn set_distance(s: &mut Settings, name: &str, d: i32) {
    let mut mine = s.activation(name);
    mine.distance = d;
    s.activations.insert(name.to_string(), mine);
    voice::queue(Action::ShowDistance(d));
}

/// The activation named `name`, as the server offers it.
fn activation(name: &str) -> Option<engine::ActivationView> {
    voice::snapshot().activations.into_iter().find(|a| a.name == name)
}

/// A slider's value at 0..1 into its setting.
fn set_slider(host: &dyn ClientHost, id: &Id, v: f32) {
    let mut s = voice::settings(host);
    let o = voice::overlay(host);
    match id {
        Id::Threshold => s.threshold_db = (v * 60.0 - 60.0).round(),
        Id::MicrophoneGain => s.microphone_gain = (v * 40.0).round() / 20.0,
        Id::Volume => s.volume = (v * 40.0).round() / 20.0,
        Id::NoiseGateDb => s.noise_gate_db = (v * 60.0 - 80.0).round(),
        Id::Line(name) => {
            s.line_volumes.insert(name.clone(), (v * 40.0).round() / 20.0);
        }
        Id::Player(p) => {
            s.player_volumes.insert(*p, (v * 40.0).round() / 20.0);
        }
        Id::Distance(name) => {
            let Some(a) = activation(name) else { return };
            if let [-1, max] = a.distances.as_slice() {
                let d = 1 + (v * (*max - 1) as f32).round() as i32;
                set_distance(&mut s, name, d);
            }
        }
        _ => return,
    }
    voice::save(host, s, o);
}

/// A switch flipped, or a list's option chosen.
fn set_choice(host: &dyn ClientHost, id: &Id, index: Option<usize>) {
    let mut s = voice::settings(host);
    let mut o = voice::overlay(host);
    match id {
        Id::InputDisabled => s.input_disabled = !s.input_disabled,
        Id::NoiseGate => s.noise_gate = !s.noise_gate,
        Id::Compressor => s.compressor = !s.compressor,
        Id::Limiter => s.limiter = !s.limiter,
        Id::Exponential => s.exponential_distance = !s.exponential_distance,
        Id::Occlusion => s.occlusion = !s.occlusion,
        Id::Panning => s.panning = !s.panning,
        Id::Hud => o.shown = !o.shown,
        Id::Speakers => o.speakers = !o.speakers,
        Id::Nametags => o.nametags = !o.nametags,
        Id::Toggle(name) => {
            let mut mine = s.activation(name);
            mine.toggle = !mine.toggle;
            s.activations.insert(name.clone(), mine);
        }
        Id::Input | Id::Output => {
            let Some(i) = index else { return };
            let input = *id == Id::Input;
            let snap = voice::snapshot();
            let names = if input { snap.inputs } else { snap.outputs };
            let d = if i == 0 { None } else { names.get(i - 1).cloned() };
            if input {
                s.input_device = d;
            } else {
                s.output_device = d;
            }
        }
        Id::Corner => o.corner = index.unwrap_or(o.corner).min(3),
        Id::Mode(name) => {
            let Some(i) = index else { return };
            let proximity = name == engine::proto::PROXIMITY;
            let mode = match (proximity, i) {
                (true, 0) | (false, 1) => Mode::PushToTalk,
                (true, _) | (false, 2) => Mode::Voice,
                _ => Mode::Inherit,
            };
            let mut mine = s.activation(name);
            mine.mode = mode;
            s.activations.insert(name.clone(), mine);
        }
        Id::Distance(name) => {
            let Some(i) = index else { return };
            let Some(a) = activation(name) else { return };
            if let Some(d) = a.distances.get(i) {
                set_distance(&mut s, name, *d);
            }
        }
        _ => return,
    }
    voice::save(host, s, o);
}

/// The reset button: the setting back to its default.
fn reset(host: &dyn ClientHost, id: &Id) {
    let d = Settings::default();
    let dov = Overlay::default();
    let mut s = voice::settings(host);
    let mut o = voice::overlay(host);
    match id {
        Id::Threshold => s.threshold_db = d.threshold_db,
        Id::Input => s.input_device = None,
        Id::MicrophoneGain => s.microphone_gain = d.microphone_gain,
        Id::InputDisabled => s.input_disabled = d.input_disabled,
        Id::Output => s.output_device = None,
        Id::Volume => s.volume = d.volume,
        Id::NoiseGate => s.noise_gate = d.noise_gate,
        Id::NoiseGateDb => s.noise_gate_db = d.noise_gate_db,
        Id::Compressor => s.compressor = d.compressor,
        Id::Limiter => s.limiter = d.limiter,
        Id::Exponential => s.exponential_distance = d.exponential_distance,
        Id::Occlusion => s.occlusion = d.occlusion,
        Id::Panning => s.panning = d.panning,
        Id::Line(name) => {
            s.line_volumes.remove(name);
        }
        Id::Player(p) => {
            s.player_volumes.remove(p);
            s.muted_players.remove(p);
        }
        Id::Mode(name) | Id::Toggle(name) | Id::Distance(name) => {
            s.activations.remove(name);
        }
        Id::Hud => o.shown = dov.shown,
        Id::Corner => o.corner = dov.corner,
        Id::Speakers => o.speakers = dov.speakers,
        Id::Nametags => o.nametags = dov.nametags,
        Id::Key(name) => {
            voice::queue(Action::Bind(name.clone(), voice::default_key(name).to_string()));
            return;
        }
    }
    voice::save(host, s, o);
}

/// The side button: a line's or player's mute, or the microphone test.
fn side_click(host: &dyn ClientHost, id: &Id) {
    let mut s = voice::settings(host);
    let o = voice::overlay(host);
    match id {
        Id::Threshold => s.monitor = !s.monitor,
        Id::Line(name) => {
            if s.line_volumes.get(name) == Some(&0.0) {
                s.line_volumes.remove(name);
            } else {
                s.line_volumes.insert(name.clone(), 0.0);
            }
        }
        Id::Player(p) => {
            if !s.muted_players.remove(p) {
                s.muted_players.insert(*p);
            }
        }
        _ => return,
    }
    voice::save(host, s, o);
}

/// A mouse press on the screen. True when it was this mod's screen.
pub(crate) fn click(host: &dyn ClientHost, size: [f32; 2], cursor: [f32; 2], button: i32) -> bool {
    let Some(st) = state(host) else { return false };
    let [w, h] = st.gui(size);
    // A key button waiting for a key takes any mouse button too (the game's names for them).
    if let Some(name) = st.binding {
        let key = match button {
            0 => "key.mouse.left".to_string(),
            1 => "key.mouse.right".to_string(),
            2 => "key.mouse.middle".to_string(),
            n => format!("key.mouse.{}", n + 1),
        };
        voice::queue(Action::Bind(name, key));
        with_state(|s| s.binding = None);
        return true;
    }
    if button != 0 {
        return true;
    }
    // An open list takes the click: an option, or anywhere else to close it.
    if let Some((id, options, [x, y, lw, _])) = st.choice {
        let i = ((cursor[1] - y) / 14.0).floor();
        if cursor[0] >= x && cursor[0] < x + lw && i >= 0.0 && (i as usize) < options.len().min(12) {
            click_sound(host);
            set_choice(host, &id, Some(i as usize));
        }
        with_state(|s| s.choice = None);
        return true;
    }
    with_state(|s| {
        s.binding = None;
        s.searching = false;
    });
    // The header: tabs, then the two switches.
    if cursor[1] < TOP {
        let mut x = 16.0 + text_width(host, &title());
        for (t, label, _) in TABS {
            let tw = text_width(host, &tr(label)) + 22.0;
            if hovered(cursor, x, 6.0, tw, 20.0) {
                click_sound(host);
                with_state(|s| {
                    s.tab = t;
                    s.scroll = 0.0;
                });
                if t == Tab::Devices {
                    // Devices plugged in while the screen was open show up.
                    voice::queue(Action::Devices);
                }
                return true;
            }
            x += tw + 4.0;
        }
        let mut s = voice::settings(host);
        if hovered(cursor, w - 50.0, 6.0, 20.0, 20.0) {
            click_sound(host);
            s.microphone_muted = !s.microphone_muted;
            voice::save_settings(host, s);
        } else if hovered(cursor, w - 26.0, 6.0, 20.0, 20.0) {
            click_sound(host);
            s.deafened = !s.deafened;
            voice::save_settings(host, s);
        }
        return true;
    }
    let c = columns(w);
    let (rows, _) = placed(items(host, st.tab, &st.search), st.scroll);
    for (item, y) in rows {
        if y + ROW <= TOP || y >= h || cursor[1] < y || cursor[1] >= y + 20.0 {
            continue;
        }
        match item {
            Item::Search => {
                if cursor[0] >= c.label && cursor[0] < c.reset + 20.0 {
                    with_state(|s| s.searching = true);
                }
            }
            Item::Row { id, control, side, .. } => {
                let width = control_width(&c, &side);
                if hovered(cursor, c.reset, y, 20.0, 20.0) {
                    click_sound(host);
                    reset(host, &id);
                } else if side.is_some() && hovered(cursor, c.side, y, 20.0, 20.0) {
                    click_sound(host);
                    side_click(host, &id);
                } else if hovered(cursor, c.control, y, width, 20.0) {
                    click_sound(host);
                    match control {
                        Control::Slider(..) => {
                            set_slider(host, &id, slider_value(c.control, width, cursor[0]));
                            with_state(|s| s.dragging = Some(id.clone()));
                        }
                        Control::Switch(_) => set_choice(host, &id, None),
                        Control::Choice(options, _) => {
                            let lh = options.len().min(12) as f32 * 14.0;
                            let below = y + 21.0;
                            let ly = if below + lh > h { (y - lh - 1.0).max(TOP) } else { below };
                            let rect = [c.control, ly, width.max(180.0), lh];
                            with_state(|s| s.choice = Some((id.clone(), options, rect)));
                        }
                        Control::Key(_) => {
                            if let Id::Key(name) = &id {
                                let name = name.clone();
                                with_state(|s| s.binding = Some(name));
                            }
                        }
                    }
                }
            }
            Item::Header(_) => {}
        }
        return true;
    }
    true
}

/// The text's width without a draw context: the host measures it.
fn text_width(host: &dyn ClientHost, text: &str) -> f32 {
    host.text_width(&Text::literal(text)).map_or(text.chars().count() as f32 * 6.0, |w| w as f32)
}

/// A drag: the slider being dragged follows the mouse.
pub(crate) fn drag(host: &dyn ClientHost, size: [f32; 2], cursor: [f32; 2]) -> bool {
    let Some(st) = state(host) else { return false };
    let [w, _] = st.gui(size);
    let Some(id) = st.dragging else { return true };
    let c = columns(w);
    let side = items(host, st.tab, &st.search)
        .into_iter()
        .find_map(|i| match i {
            Item::Row { id: r, side, .. } if r == id => Some(side),
            _ => None,
        })
        .flatten();
    let width = control_width(&c, &side);
    set_slider(host, &id, slider_value(c.control, width, cursor[0]));
    true
}

pub(crate) fn release(host: &dyn ClientHost) -> bool {
    if state(host).is_none() {
        return false;
    }
    with_state(|s| s.dragging = None);
    true
}

pub(crate) fn scroll(host: &dyn ClientHost, size: [f32; 2], delta: f32) -> bool {
    let Some(st) = state(host) else { return false };
    let [_, h] = st.gui(size);
    let (_, content) = placed(items(host, st.tab, &st.search), 0.0);
    let max = (content - (h - TOP - 8.0)).max(0.0);
    with_state(|s| {
        if s.choice.is_none() {
            s.scroll = (s.scroll - delta * 20.0).clamp(0.0, max);
        }
    });
    true
}

/// A key on the screen: a key button takes it (Escape unbinds), the player search edits with
/// it, Escape closes the list. True when the press is taken (Escape that closes the screen
/// isn't: the game closes it).
pub(crate) fn key(host: &dyn ClientHost, key: &str) -> bool {
    let Some(st) = state(host) else { return false };
    if let Some(name) = st.binding {
        let chosen = if key == "key.keyboard.escape" { voice::UNBOUND } else { key };
        voice::queue(Action::Bind(name, chosen.to_string()));
        with_state(|s| s.binding = None);
        return true;
    }
    if key == "key.keyboard.escape" {
        if st.choice.is_some() {
            with_state(|s| s.choice = None);
            return true;
        }
        return false;
    }
    if st.searching {
        if key == "key.keyboard.backspace" {
            with_state(|s| {
                s.search.pop();
            });
        }
        // Typing goes to `typed`; the search keeps the other keys (E would close the screen).
        return true;
    }
    false
}

/// A character typed: the player search takes it.
pub(crate) fn typed(host: &dyn ClientHost, c: char) -> bool {
    let Some(st) = state(host) else { return false };
    if st.searching && !c.is_control() {
        with_state(|s| s.search.push(c));
        return true;
    }
    false
}

/// A screen closed (Escape, or the world went away): a mod's own is this one (one is open at
/// a time).
pub(crate) fn closed(screen_id: &str) {
    if screen_id == "mod" {
        *screen() = None;
    }
}
