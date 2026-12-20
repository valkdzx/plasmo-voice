// The game's side of Proximity Voice, on Horizon's mod API: it registers the plugin channel,
// hands the server's payloads to the engine (the proximity-voice-engine crate, `src/engine`)
// and sends its answers, tells it where the player and the other sources are and what lies
// between, and keeps what the player chooses: the settings, the keys of every activation, `/vc`,
// the HUD and the marks over heads. The settings screen is `screen.rs`.
//
// A port of Plasmo Voice's client (https://github.com/plasmoapp/plasmo-voice, LGPL-3.0-only),
// under the same licence.
//
// Threads: the engine lives on the client thread that runs the client's ticks and packets
// (`ENGINE`, `SESSION`). What the drawing and screen hooks read is a copy kept in `SHARED`
// (`Snapshot`), refreshed each tick, so they never touch the engine; what they change goes
// through `SHARED` too (settings, queued actions) and reaches the engine on the next tick.

use crate::lang::tr;
use crate::{ID, VERSION};
use mod_api::prelude::*;
use mod_api::*;
use proximity_voice_engine::{
    self as voice, ActivationView, Connection, Engine, LineView, Listener, Locator, Mode, Settings, Status, VoicePlayer,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, Once, OnceLock};

/// The game version Plasmo Voice's server is told (`PlayerInfoPacket.minecraftVersion`).
const MINECRAFT: &str = "26.3";

/// The settings file in the mod's data folder (`horizon-mod-data/proximity_voice/`).
const SETTINGS_FILE: &str = "settings.txt";

/// The mod's keys (Options > Controls, under Proximity Voice): their ids, translation keys
/// and default keys. Proximity's talk key, the menu, mute, deafen, the distance and muffle keys,
/// and one per other activation the server offers (groups and other add-ons), in its order.
pub(crate) const TALK: &str = "talk";
pub(crate) const MENU: &str = "menu";
pub(crate) const MUTE: &str = "mute";
pub(crate) const DEAFEN: &str = "deafen";
pub(crate) const DISTANCE_UP: &str = "distance_up";
pub(crate) const DISTANCE_DOWN: &str = "distance_down";
pub(crate) const OCCLUSION: &str = "occlusion";
pub(crate) const UNBOUND: &str = "key.keyboard.unknown";
/// Keys for the activations other than proximity, as the server lists them.
pub(crate) const ACTIVATION_KEYS: [&str; 4] = ["activation_1", "activation_2", "activation_3", "activation_4"];

pub(crate) const KEYS: [(&str, &str); 7] = [
    (TALK, "key.keyboard.left.alt"),
    (MENU, "key.keyboard.v"),
    (MUTE, "key.keyboard.m"),
    (DEAFEN, UNBOUND),
    (DISTANCE_UP, UNBOUND),
    (DISTANCE_DOWN, UNBOUND),
    (OCCLUSION, UNBOUND),
];

/// A key's default.
pub(crate) fn default_key(name: &str) -> &'static str {
    KEYS.iter().find(|(k, _)| *k == name).map_or(UNBOUND, |(_, d)| d)
}

/// The keys, registered once at startup.
pub(crate) fn register_keys(r: &mut dyn Registrar) {
    let all = KEYS.iter().copied().chain(ACTIVATION_KEYS.iter().map(|k| (*k, UNBOUND)));
    for (name, key) in all {
        r.register_key_mapping(
            KeyRegistration::new(name, key)
                .label(&format!("key.{ID}.{name}"))
                .context(KeyConflictContext::InGame),
        );
    }
}

/// Where the HUD box goes, and what else is drawn.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HudSettings {
    pub shown: bool,
    pub corner: usize,
    pub nametags: bool,
    pub speakers: bool,
}

impl Default for HudSettings {
    fn default() -> Self {
        Self { shown: true, corner: 0, nametags: true, speakers: false }
    }
}

/// What the drawing and screen hooks see of the engine: copied each tick.
#[derive(Clone, Debug, Default)]
pub(crate) struct Snapshot {
    /// None without a voice server (no engine).
    pub status: Option<Status>,
    pub activations: Vec<ActivationView>,
    pub lines: Vec<LineView>,
    pub players: Vec<VoicePlayer>,
    /// The distance a moment after it changed.
    pub distance: Option<i32>,
    /// This player's profile UUID.
    pub me: Option<u128>,
    /// The server muted this player.
    pub server_muted: bool,
    /// The audio devices, read when the menu opens.
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    /// The icons over players' heads: who speaks, and who is silent (muted by this player,
    /// or with their voice or microphone off), where they were last tick and this one.
    pub heads: Vec<Head>,
}

/// An icon over a player's head.
#[derive(Clone, Debug)]
pub(crate) struct Head {
    pub entity: u32,
    pub icon: &'static str,
    /// The entity's position at the last tick and this one, for the frame to go between.
    pub previous: [f64; 3],
    pub current: [f64; 3],
}

/// What a hook without the engine asks of the next tick.
#[derive(Clone, Debug)]
pub(crate) enum Action {
    /// Show this distance over the hotbar for a moment.
    ShowDistance(i32),
    /// Bind a key (`key.keyboard.v`; `key.keyboard.unknown` unbinds).
    Bind(String, String),
    /// Read the audio devices again.
    Devices,
}

#[derive(Default)]
pub(crate) struct Shared {
    /// The settings, read from their file once.
    config: Option<(Settings, HudSettings)>,
    /// The engine needs the settings again.
    dirty: bool,
    pub snapshot: Snapshot,
    pub actions: Vec<Action>,
}

static SHARED: LazyLock<Mutex<Shared>> = LazyLock::new(Default::default);

pub(crate) fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn snapshot() -> Snapshot {
    shared().snapshot.clone()
}

pub(crate) fn queue(action: Action) {
    shared().actions.push(action);
}

/// This connection: who this player is and where.
#[derive(Default)]
struct Session {
    /// The local player's entity id and profile UUID, from the login.
    player: Option<(u32, u128)>,
    /// The level the client shows.
    dimension: Option<String>,
    /// Players' entities near the listener by profile UUID, refreshed once a second.
    players: HashMap<u128, u32>,
    ticks: u64,
    refreshed: u64,
}

/// In the game with the window focused: a world, no screen, and the window in front.
fn playing(host: &dyn ClientHost) -> bool {
    host.playing() && host.window_focused()
}

thread_local! {
    // Talk keys that were down when the window lost focus: up until they are let go.
    static STUCK: RefCell<HashSet<&'static str>> = RefCell::new(HashSet::new());
    // None until the server first speaks on the channel, and after leaving it.
    static ENGINE: RefCell<Option<Engine>> = const { RefCell::new(None) };
    static SESSION: RefCell<Session> = RefCell::new(Session::default());
}

/// Run `f` on the engine, if there is one.
pub(crate) fn with<R>(f: impl FnOnce(&mut Engine) -> R) -> Option<R> {
    ENGINE.with(|e| e.borrow_mut().as_mut().map(f))
}

// The RSA key pair the server encrypts the voice key with: 2048 bits, as Plasmo Voice's own,
// made once per game on a thread of its own (a second or two).
static KEY: OnceLock<Arc<voice::rsa::RsaPrivateKey>> = OnceLock::new();
static KEY_STARTED: Once = Once::new();

fn start_key() {
    KEY_STARTED.call_once(|| {
        std::thread::spawn(|| {
            if let Ok(k) = voice::rsa::RsaPrivateKey::generate(2048) {
                let _ = KEY.set(Arc::new(k));
            }
        });
    });
}

fn give_key(e: &mut Engine) {
    if !e.has_key()
        && let Some(k) = KEY.get()
    {
        e.set_key(k.clone());
    }
}

// Settings: one file, `key=value` lines, in the mod's data folder.

fn uuid_hex(u: u128) -> String {
    format!("{u:032x}")
}

fn to_text(s: &Settings, o: &HudSettings) -> String {
    let mut lines = vec![
        format!("deafened={}", s.deafened),
        format!("muted={}", s.microphone_muted),
        format!("threshold={}", s.threshold_db),
        format!("volume={}", s.volume),
        format!("microphone={}", s.microphone_gain),
        format!("input={}", s.input_device.clone().unwrap_or_default()),
        format!("output={}", s.output_device.clone().unwrap_or_default()),
        format!("noise_gate={}", s.noise_gate),
        format!("noise_gate_db={}", s.noise_gate_db),
        format!("compressor={}", s.compressor),
        format!("limiter={}", s.limiter),
        // Stored as its opposite: earlier versions kept "exponential=false" as the default.
        format!("linear_distance={}", !s.exponential_distance),
        format!("occlusion={}", s.occlusion),
        format!("panning={}", s.panning),
        format!("input_disabled={}", s.input_disabled),
        format!("hud={}", o.shown),
        format!("corner={}", o.corner),
        format!("nametags={}", o.nametags),
        format!("speaker_list={}", o.speakers),
    ];
    for (name, a) in &s.activations {
        lines.push(format!("activation.{name}.mode={}", a.mode.name()));
        lines.push(format!("activation.{name}.toggle={}", a.toggle));
        lines.push(format!("activation.{name}.distance={}", a.distance));
    }
    for (name, v) in &s.line_volumes {
        lines.push(format!("line.{name}={v}"));
    }
    for (id, v) in &s.player_volumes {
        lines.push(format!("player.{}={v}", uuid_hex(*id)));
    }
    for id in &s.muted_players {
        lines.push(format!("silenced.{}=true", uuid_hex(*id)));
    }
    lines.sort();
    lines.join("\n") + "\n"
}

fn from_text(text: &str) -> (Settings, HudSettings) {
    let mut s = Settings::default();
    let mut o = HudSettings::default();
    for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
        let b = v == "true";
        let f = v.parse::<f32>().ok();
        let device = (!v.is_empty()).then(|| v.to_string());
        match k {
            "deafened" => s.deafened = b,
            "muted" => s.microphone_muted = b,
            "threshold" => s.threshold_db = f.unwrap_or(s.threshold_db),
            "volume" => s.volume = f.unwrap_or(1.0),
            "microphone" => s.microphone_gain = f.unwrap_or(1.0),
            "input" => s.input_device = device,
            "output" => s.output_device = device,
            "noise_gate" => s.noise_gate = b,
            "noise_gate_db" => s.noise_gate_db = f.unwrap_or(s.noise_gate_db),
            "compressor" => s.compressor = b,
            "limiter" => s.limiter = b,
            "linear_distance" => s.exponential_distance = !b,
            "occlusion" => s.occlusion = b,
            "panning" => s.panning = b,
            "input_disabled" => s.input_disabled = b,
            "hud" => o.shown = b,
            "corner" => o.corner = v.parse().unwrap_or(0).min(3),
            "nametags" => o.nametags = b,
            "speaker_list" => o.speakers = b,
            _ => {
                if let Some(rest) = k.strip_prefix("activation.")
                    && let Some((name, field)) = rest.rsplit_once('.')
                {
                    let a = s.activations.entry(name.to_string()).or_insert_with(|| voice::ActivationSettings {
                        mode: if name == voice::proto::PROXIMITY { Mode::PushToTalk } else { Mode::Inherit },
                        ..Default::default()
                    });
                    match field {
                        "mode" => a.mode = Mode::parse(v).unwrap_or(a.mode),
                        "toggle" => a.toggle = b,
                        "distance" => a.distance = v.parse().unwrap_or(0),
                        _ => {}
                    }
                } else if let Some(name) = k.strip_prefix("line.") {
                    s.line_volumes.insert(name.to_string(), f.unwrap_or(1.0));
                } else if let Some(id) = k.strip_prefix("player.").and_then(|h| u128::from_str_radix(h, 16).ok()) {
                    s.player_volumes.insert(id, f.unwrap_or(1.0));
                } else if let Some(id) = k.strip_prefix("silenced.").and_then(|h| u128::from_str_radix(h, 16).ok()) {
                    s.muted_players.insert(id);
                }
            }
        }
    }
    (s, o)
}

fn settings_path() -> Option<ConfigPath> {
    ConfigPath::new(SETTINGS_FILE).ok()
}

/// The settings and the overlay, read from their file the first time.
pub(crate) fn config(host: &dyn ClientHost) -> (Settings, HudSettings) {
    let mut shared = shared();
    if shared.config.is_none() {
        let text = settings_path()
            .and_then(|p| host.data_files().read(&p).ok())
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        shared.config = Some(from_text(&text));
    }
    shared.config.clone().unwrap_or_default()
}

pub(crate) fn settings(host: &dyn ClientHost) -> Settings {
    config(host).0
}

pub(crate) fn overlay(host: &dyn ClientHost) -> HudSettings {
    config(host).1
}

/// Keep `s` and `o`; the engine takes `s` on the next tick.
pub(crate) fn save(host: &dyn ClientHost, s: Settings, o: HudSettings) {
    // "Hear yourself" is a test: it doesn't outlast the game.
    let text = to_text(&Settings { monitor: false, ..s.clone() }, &o);
    if let Some(p) = settings_path() {
        let _ = host.data_files().write(&p, text.as_bytes());
    }
    // On the client thread the engine takes them now; elsewhere (the screen) on the next tick.
    with(|e| e.set_settings(s.clone()));
    let mut shared = shared();
    shared.config = Some((s, o));
    shared.dirty = true;
}

/// Read the audio devices again, for the menu's lists.
pub(crate) fn refresh_devices() {
    let (inputs, outputs) = (Engine::input_devices(), Engine::output_devices());
    let mut shared = shared();
    shared.snapshot.inputs = inputs;
    shared.snapshot.outputs = outputs;
}

pub(crate) fn save_settings(host: &dyn ClientHost, s: Settings) {
    let o = overlay(host);
    save(host, s, o);
}

/// The key bound to mod key `name` (`key.keyboard.v`).
pub(crate) fn key_of(host: &dyn ClientHost, name: &str) -> String {
    host.mod_key(ID, name).map_or_else(|| default_key(name).to_string(), |(k, _)| k)
}

/// A key as the player reads it: `key.keyboard.left.alt` is LEFT ALT.
pub(crate) fn label(key: &str) -> String {
    if key == UNBOUND {
        return tr("None");
    }
    if let Some(button) = key.strip_prefix("key.mouse.") {
        return format!("{} {}", tr("Mouse"), button.replace('.', " ").to_uppercase());
    }
    let name = key.strip_prefix("key.keyboard.").unwrap_or(key);
    name.replace('.', " ").to_uppercase()
}

/// The key id of an activation: proximity's is the talk key, the others' theirs in the
/// server's order (None past the fourth).
pub(crate) fn activation_key(activations: &[ActivationView], name: &str) -> Option<&'static str> {
    if name == voice::proto::PROXIMITY {
        return Some(TALK);
    }
    let i = activations.iter().filter(|a| !a.proximity).position(|a| a.name == name)?;
    ACTIVATION_KEYS.get(i).copied()
}

/// The game server's host from `host:port` (`[v6]:port` too).
fn server_host(address: &str) -> String {
    if let Some(rest) = address.strip_prefix('[') {
        return rest.split(']').next().unwrap_or(rest).to_string();
    }
    match address.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') && p.parse::<u16>().is_ok() => h.to_string(),
        _ => address.to_string(),
    }
}

/// A custom payload's packet body: the channel as a protocol string, then the bytes.
fn custom_payload(channel: &str, data: &[u8]) -> Option<ServerboundPlayPacket> {
    let mut body = Vec::with_capacity(channel.len() + data.len() + 5);
    let mut n = channel.len() as u32;
    loop {
        let byte = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            body.push(byte);
            break;
        }
        body.push(byte | 0x80);
    }
    body.extend_from_slice(channel.as_bytes());
    body.extend_from_slice(data);
    Some(ServerboundPlayPacket::new(Identifier::parse("minecraft:custom_payload").ok()?, body))
}

fn send_payload(host: &mut dyn ClientHost, channel: &str, data: &[u8]) {
    if let Some(packet) = custom_payload(channel, data) {
        let _ = host.send_packet(packet);
    }
}

fn chat(host: &mut dyn ClientHost, line: &str) {
    let _ = host.chat_line(Text::literal(line));
}

/// A login: this player, and `minecraft:register` for both channels (Paper delivers a plugin's
/// messages only on the channels a client registered, and the server asks for the player's
/// info on them).
pub(crate) fn logged_in(host: &mut dyn ClientHost, player_id: i32, uuid: u128) {
    ENGINE.with(|e| e.borrow_mut().take());
    SESSION.with(|s| {
        let mut s = s.borrow_mut();
        s.player = Some((player_id as u32, uuid));
        s.players.clear();
    });
    start_key();
    let data = [voice::proto::CHANNEL, voice::proto::FLAG_CHANNEL].join("\0").into_bytes();
    send_payload(host, "minecraft:register", &data);
}

/// Leaving the server: the engine goes, and the devices with it.
pub(crate) fn logged_out() {
    ENGINE.with(|e| e.borrow_mut().take());
    SESSION.with(|s| *s.borrow_mut() = Session::default());
    NAME_TAGS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    let mut shared = shared();
    let (inputs, outputs) = (shared.snapshot.inputs.clone(), shared.snapshot.outputs.clone());
    shared.snapshot = Snapshot { inputs, outputs, ..Default::default() };
}

pub(crate) fn level(dimension: &str) {
    SESSION.with(|s| {
        let mut s = s.borrow_mut();
        s.dimension = Some(dimension.to_string());
        s.players.clear();
        s.refreshed = 0;
    });
}

/// A custom payload from the server: Plasmo Voice's channel goes to the engine.
pub(crate) fn payload(host: &mut dyn ClientHost, channel: &str, data: &[u8]) {
    if channel != voice::proto::CHANNEL {
        return;
    }
    let made = ENGINE.with(|e| e.borrow().is_none());
    if made {
        let mut engine = Engine::new(settings(host), MINECRAFT);
        if let Some(language) = host.client_session().client_language() {
            engine.set_language(&language);
        }
        ENGINE.with(|e| *e.borrow_mut() = Some(engine));
    }
    with(|e| {
        give_key(e);
        e.receive(data)
    });
    flush(host);
}

/// Send the engine's payloads; show its messages and action bar.
fn flush(host: &mut dyn ClientHost) {
    let (out, messages, bar) =
        with(|e| (e.take_outgoing(), e.take_messages(), e.take_action_bar())).unwrap_or_default();
    for data in out {
        send_payload(host, voice::proto::CHANNEL, &data);
    }
    for m in messages {
        chat(host, &tr(&m));
    }
    if let Some(json) = bar
        && let Ok(Some(text)) = host.text_from_json(&json)
    {
        let _ = host.show_action_bar(text);
    }
}

/// Is `entity` a player's?
fn is_player(host: &dyn ClientHost, entity: EntityRef) -> bool {
    entity.kind(host).is_some_and(|k| k.id(host) == "minecraft:player")
}

/// Players' entities around `at` by profile UUID: the client knows players by entity, and
/// Plasmo Voice names them by UUID.
fn find_players(host: &dyn ClientHost, dimension: &str, at: [f64; 3]) -> HashMap<u128, u32> {
    const REACH: f64 = 512.0;
    let Some(level) = host.level(dimension) else { return HashMap::new() };
    let min = [at[0] - REACH, at[1] - REACH, at[2] - REACH];
    let max = [at[0] + REACH, at[1] + REACH, at[2] + REACH];
    level
        .entities_in(host, min, max)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| is_player(host, *e))
        .filter_map(|e| Some((e.known_uuid(host)?, e.id())))
        .collect()
}

/// Where an entity's eyes are, by its network id.
fn eyes(host: &dyn ClientHost, id: u32) -> Option<[f64; 3]> {
    let e = host.entity(id)?;
    e.eye_position(host).or_else(|| e.position(host).map(|[x, y, z]| [x, y + 1.62, z]))
}

/// Where an entity is, by its network id.
fn position(host: &dyn ClientHost, id: u32) -> Option<[f64; 3]> {
    host.entity(id)?.position(host)
}

/// A block that stops sound: one whose collision fills most of it.
fn solid(host: &dyn ClientHost, p: [i32; 3]) -> bool {
    let volume: f64 = host
        .block_collision(p)
        .iter()
        .map(|b| ((b[3] - b[0]) * (b[4] - b[1]) * (b[5] - b[2])).max(0.0))
        .sum();
    volume >= 0.75
}

/// The solid blocks a straight line from `a` to `b` passes through, up to five (the source's
/// and the listener's own blocks left out).
fn occluded(host: &dyn ClientHost, a: [f64; 3], b: [f64; 3]) -> u32 {
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let steps = (length * 2.0).ceil() as usize;
    let ends = [a, b].map(|p| p.map(|v| v.floor() as i32));
    let mut seen: Vec<[i32; 3]> = Vec::new();
    for i in 1..steps {
        let t = i as f64 / steps as f64;
        let p = [0, 1, 2].map(|k| (a[k] + d[k] * t).floor() as i32);
        if ends.contains(&p) || seen.contains(&p) {
            continue;
        }
        if solid(host, p) {
            seen.push(p);
            if seen.len() >= 5 {
                break;
            }
        }
    }
    seen.len() as u32
}

/// Once a tick: the engine follows the server, the player and the sources; the keys; the
/// copies the drawing hooks read.
pub(crate) fn tick(host: &mut dyn ClientHost) {
    // The screen's and the HUD's requests.
    let (actions, dirty) = {
        let mut shared = shared();
        (std::mem::take(&mut shared.actions), std::mem::replace(&mut shared.dirty, false))
    };
    let mut devices = false;
    for action in actions {
        match action {
            Action::ShowDistance(d) => {
                with(|e| e.show_distance(d));
            }
            Action::Bind(name, key) => {
                let _ = host.set_keybind(ID, &name, &key, 0);
            }
            Action::Devices => devices = true,
        }
    }
    if devices {
        refresh_devices();
    }
    if dirty {
        let s = settings(&*host);
        with(|e| e.set_settings(s));
    }
    let address = host.client_session().client_server().and_then(|s| s.address);
    let player = SESSION.with(|s| s.borrow().player);
    let (Some(address), Some((player_id, me))) = (address, player) else {
        // Off a server (single player has no voice server): the engine goes.
        if ENGINE.with(|e| e.borrow_mut().take()).is_some() {
            logged_out();
        }
        return;
    };
    if ENGINE.with(|e| e.borrow().is_none()) {
        return;
    }
    keys(host);
    if !playing(&*host) {
        with(|e| e.release_keys());
    }
    let language = host.client_session().client_language().unwrap_or_default();
    crate::lang::set_language(&language);
    let host_ref: &dyn ClientHost = &*host;
    let listener = eyes(host_ref, player_id).map(|position| Listener {
        position,
        yaw: host_ref.entity(player_id).and_then(|e| e.rotation(host_ref)).map_or(0.0, |[yaw, _]| yaw),
    });
    // Players' entities, once a second, or when one is missing.
    let refresh = SESSION.with(|s| {
        let mut s = s.borrow_mut();
        s.ticks += 1;
        let due = s.ticks >= s.refreshed + 20;
        if due {
            s.refreshed = s.ticks;
        }
        due.then(|| s.dimension.clone()).flatten()
    });
    if let (Some(dimension), Some(l)) = (refresh, listener) {
        let found = find_players(host_ref, &dimension, l.position);
        SESSION.with(|s| s.borrow_mut().players = found);
    }
    let players = SESSION.with(|s| s.borrow().players.clone());
    let mut locate = |l: Locator| -> Option<[f64; 3]> {
        match l {
            Locator::Player(uuid) if uuid == me => listener.map(|l| l.position),
            Locator::Player(uuid) => eyes(host_ref, *players.get(&uuid)?),
            Locator::Entity(id) if id as u32 == player_id => listener.map(|l| l.position),
            Locator::Entity(id) => position(host_ref, id as u32),
        }
    };
    let mut blocks = |a: [f64; 3], b: [f64; 3]| occluded(host_ref, a, b);
    let server = server_host(&address);
    let copied = with(|e| {
        give_key(e);
        e.set_language(&language);
        e.tick(&server, listener, &mut locate, &mut blocks);
        let s = e.settings().clone();
        let status = e.status();
        let players = e.players();
        let speaking: HashSet<u128> = status.speaking.iter().filter_map(|(_, id)| *id).collect();
        // Plasmo Voice's icons: muted by you, voice chat off, microphone off, speaking.
        let marks: HashMap<u128, &'static str> = players
            .iter()
            .filter(|p| p.id != me)
            .filter_map(|p| {
                let icon = if s.muted_players.contains(&p.id) {
                    "speaker_muted"
                } else if p.voice_disabled {
                    "headset_disabled"
                } else if p.microphone_muted || p.muted {
                    "microphone_muted"
                } else if speaking.contains(&p.id) {
                    "speaker"
                } else {
                    return None;
                };
                Some((p.id, icon))
            })
            .collect();
        let server_muted = e.player(me).is_some_and(|p| p.muted);
        (status, e.activations(), e.lines(), players, e.shown_distance(), server_muted, marks)
    });
    if let Some((status, activations, lines, players_list, distance, server_muted, marks)) = copied {
        let previous: HashMap<u32, [f64; 3]> =
            shared().snapshot.heads.iter().map(|h| (h.entity, h.current)).collect();
        let heads: Vec<Head> = marks
            .iter()
            .filter_map(|(uuid, icon)| {
                let entity = *players.get(uuid)?;
                let current = position(host_ref, entity)?;
                let previous = previous.get(&entity).copied().unwrap_or(current);
                Some(Head { entity, icon, previous, current })
            })
            .collect();
        let mut shared = shared();
        let snapshot = &mut shared.snapshot;
        snapshot.status = Some(status);
        snapshot.activations = activations;
        snapshot.lines = lines;
        snapshot.players = players_list;
        snapshot.distance = distance;
        snapshot.me = Some(me);
        snapshot.server_muted = server_muted;
        snapshot.heads = heads;
    }
    flush(host);
}

/// The keys: the menu, mute, deafen, the distance and muffle keys, and each activation's talk
/// key (held, or toggled).
fn keys(host: &mut dyn ClientHost) {
    let playing = playing(&*host);
    if !playing {
        // The window lost focus (Alt+Tab) or a screen is open: the key's release may never
        // reach the game, so a key that looks held stays released until it is let go.
        let all = std::iter::once(TALK).chain(ACTIVATION_KEYS);
        STUCK.with(|stuck| stuck.borrow_mut().extend(all.filter(|k| host.is_down(ID, k))));
    }
    STUCK.with(|stuck| stuck.borrow_mut().retain(|k| host.is_down(ID, k)));
    let activations = with(|e| e.activations()).unwrap_or_default();
    let s = settings(&*host);
    for a in &activations {
        let Some(key) = activation_key(&activations, &a.name) else { continue };
        if s.activation(&a.name).toggle {
            let mut presses = 0;
            while host.consume_click(ID, key) {
                presses += 1;
            }
            if presses % 2 == 1 && playing {
                with(|e| {
                    let on = !e.is_held(&a.name);
                    e.set_held(&a.name, on);
                });
            }
        } else {
            let down = playing && host.is_down(ID, key) && !STUCK.with(|stuck| stuck.borrow().contains(key));
            with(|e| e.set_held(&a.name, down));
        }
    }
    // Clicks on the activation keys left over (a key that holds) don't pile up.
    for key in std::iter::once(TALK).chain(ACTIVATION_KEYS) {
        while host.consume_click(ID, key) {}
    }
    let mut clicked = |name: &str| {
        let mut any = false;
        while host.consume_click(ID, name) {
            any = true;
        }
        any && playing
    };
    let (menu, up, down, muffle, mute, deafen) =
        (clicked(MENU), clicked(DISTANCE_UP), clicked(DISTANCE_DOWN), clicked(OCCLUSION), clicked(MUTE), clicked(DEAFEN));
    if menu {
        crate::screen::open(host);
    }
    if up || down {
        step_distance(&*host, up);
    }
    if muffle {
        let mut s = settings(&*host);
        s.occlusion = !s.occlusion;
        let on = s.occlusion;
        save_settings(&*host, s);
        chat(host, &tr(if on { "Blocks muffle voices: on" } else { "Blocks muffle voices: off" }));
    }
    if mute {
        let mut s = settings(&*host);
        s.microphone_muted = !s.microphone_muted;
        save_settings(&*host, s);
    }
    if deafen {
        let mut s = settings(&*host);
        s.deafened = !s.deafened;
        save_settings(&*host, s);
    }
}

/// The distance keys: proximity's next allowed distance up or down.
fn step_distance(host: &dyn ClientHost, up: bool) {
    let Some(a) = with(|e| e.activations().into_iter().find(|a| a.proximity)).flatten() else { return };
    let options: Vec<i32> = match a.distances.as_slice() {
        [] => return,
        [-1, max] => (1..=*max).collect(),
        list => list.to_vec(),
    };
    let i = options.iter().position(|d| *d == a.distance).unwrap_or(0);
    let next = if up { (i + 1).min(options.len() - 1) } else { i.saturating_sub(1) };
    let d = options[next];
    let mut s = settings(host);
    let mut mine = s.activation(&a.name);
    mine.distance = d;
    s.activations.insert(a.name.clone(), mine);
    save_settings(host, s);
    with(|e| e.show_distance(d));
}

// The HUD, as Plasmo Voice draws it: the microphone's state over the hotbar (talking on an
// activation, muted by the server or by the player, voice off, or no connection), the distance
// a moment after it changes, and who is speaking in a corner.

const WHITE: u32 = 0xFFFF_FFFF;

pub(crate) fn draw_icon(draw: &mut dyn DrawContext, icon: &voice::icons::Icon, x: f32, y: f32, size: f32) {
    let px = size / icon.size as f32;
    for (i, p) in icon.pixels.iter().enumerate() {
        if p >> 24 == 0 {
            continue;
        }
        let (cx, cy) = ((i % icon.size) as f32, (i / icon.size) as f32);
        draw.fill([x + cx * px, y + cy * px, px, px], *p);
    }
}

pub(crate) fn hud(host: &dyn ClientHost, draw: &mut dyn DrawContext) {
    if !host.playing() {
        return;
    }
    let snapshot = snapshot();
    let Some(status) = snapshot.status.as_ref() else { return };
    if status.connection == Connection::Off {
        return;
    }
    let s = settings(host);
    let o = overlay(host);
    let icons = voice::icons::icon;
    let icon = match status.connection {
        Connection::Off => None,
        Connection::Connecting | Connection::TimedOut => icons("microphone_disconnected"),
        Connection::Connected if s.deafened => icons("speaker_disabled"),
        Connection::Connected if snapshot.server_muted => icons("microphone_muted"),
        Connection::Connected if s.microphone_muted => icons("microphone_disabled"),
        Connection::Connected => snapshot
            .activations
            .iter()
            .find(|a| status.transmitting.contains(&a.name))
            .and_then(|a| voice::texture::icon(&a.icon).or_else(|| icons("microphone"))),
    };
    let [w, h] = draw.size();
    // Over the hotbar, above the hearts and food.
    let (cx, top) = ((w / 2.0).floor(), h - 59.0);
    if o.shown
        && let Some(icon) = icon
    {
        draw_icon(draw, icon, cx - 8.0, top, 16.0);
    }
    if let Some(d) = snapshot.distance {
        let text = format!("{}: {d}", tr("Distance"));
        let tw = draw.text_width(&text);
        draw.text(&text, [cx - tw / 2.0, top - 11.0], WHITE, true);
    }
    // The overlay: each player speaking, on their own strip.
    if !o.speakers || status.speaking.is_empty() {
        return;
    }
    let corner = [Corner::TopLeft, Corner::TopRight, Corner::BottomLeft, Corner::BottomRight][o.corner.min(3)];
    if !host.native_corner_shown(corner) {
        return;
    }
    let rows: Vec<&String> = status.speaking.iter().take(8).map(|(name, _)| name).collect();
    let bw = rows.iter().map(|n| draw.text_width(n)).fold(0.0, f32::max) + 16.0;
    let bh = rows.len() as f32 * 12.0;
    let x = if o.corner.is_multiple_of(2) { 2.0 } else { w - bw - 2.0 };
    let y = if o.corner < 2 { 2.0 } else { h - bh - 2.0 };
    for (i, name) in rows.iter().enumerate() {
        let ry = y + i as f32 * 12.0;
        draw.fill([x, ry, bw, 11.0], 0x7800_0000);
        if let Some(i) = icons("speaker") {
            draw_icon(draw, i, x + 1.0, ry + 1.0, 9.0);
        }
        draw.text(name, [x + 13.0, ry + 2.0], WHITE, true);
    }
}

/// Players whose name tag the game shows, as `render_name_tag` last said.
static NAME_TAGS: LazyLock<Mutex<HashSet<u32>>> = LazyLock::new(Default::default);

/// A name tag the game is about to draw (or not): the icon goes over it when it shows.
pub(crate) fn name_tag(entity_id: u32, kind: &str, visible: bool) {
    if kind != "minecraft:player" {
        return;
    }
    let mut tags = NAME_TAGS.lock().unwrap_or_else(|e| e.into_inner());
    if visible {
        tags.insert(entity_id);
    } else {
        tags.remove(&entity_id);
    }
}

/// The icons over players' heads, as Plasmo Voice draws them: a speaker while a player speaks,
/// and why one is silent (muted by you, voice chat off, microphone off). Drawn in the world,
/// above the name tag, turned to the camera, one quad per run of same-coloured pixels.
pub(crate) fn draw_heads(host: &dyn ClientHost, view: &WorldRenderView, draw: &mut dyn WorldDrawContext) {
    /// How far above the feet the icon's centre is: just over the head, or over the name tag
    /// when the player's name tag shows.
    const OVER_HEAD: f64 = 2.15;
    const OVER_TAG: f64 = 2.6;
    /// The icon's side, in blocks.
    const SIZE: f64 = 0.4;
    /// Name tags show up to 64 blocks away; so do these.
    const REACH: f64 = 64.0;
    if !host.playing() || !overlay(host).nametags {
        return;
    }
    let heads = shared().snapshot.heads.clone();
    if heads.is_empty() {
        return;
    }
    let tags = NAME_TAGS.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let t = f64::from(view.partial_tick.clamp(0.0, 1.0));
    let camera = view.camera;
    let mut quads = Vec::new();
    for head in &heads {
        let Some(icon) = voice::icons::icon(head.icon) else { continue };
        let at = [0, 1, 2].map(|k| head.previous[k] + (head.current[k] - head.previous[k]) * t);
        let height = if tags.contains(&head.entity) { OVER_TAG } else { OVER_HEAD };
        let centre = [at[0], at[1] + height, at[2]];
        let to_camera = [camera[0] - centre[0], camera[2] - centre[2]];
        let flat = (to_camera[0] * to_camera[0] + to_camera[1] * to_camera[1]).sqrt();
        let dy = camera[1] - centre[1];
        if flat * flat + dy * dy > REACH * REACH || flat < 1e-3 {
            continue;
        }
        // The viewer's right, level with the ground: the icon faces the camera as a name tag.
        let right = [to_camera[1] / flat, -to_camera[0] / flat];
        let px = SIZE / icon.size as f64;
        let corner = |x: f64, y: f64| {
            let (x, y) = (x * px - SIZE / 2.0, SIZE / 2.0 - y * px);
            [centre[0] + right[0] * x, centre[1] + y, centre[2] + right[1] * x]
        };
        for row in 0..icon.size {
            let mut column = 0;
            while column < icon.size {
                let colour = icon.pixels[row * icon.size + column];
                let start = column;
                while column < icon.size && icon.pixels[row * icon.size + column] == colour {
                    column += 1;
                }
                if colour >> 24 == 0 {
                    continue;
                }
                let (x0, x1, y0, y1) = (start as f64, column as f64, row as f64, row as f64 + 1.0);
                quads.push(WorldQuad::new(
                    [corner(x0, y0), corner(x1, y0), corner(x1, y1), corner(x0, y1)],
                    colour,
                    WorldDepth::Tested,
                ));
            }
        }
    }
    let _ = draw.quads(&quads);
}

/// `/vc`: the state; `/vc menu`; and the settings by name. True when it was this mod's.
pub(crate) fn command(host: &mut dyn ClientHost, command: &str) -> bool {
    let Some(args) = command.trim().strip_prefix("vc") else { return false };
    if !(args.is_empty() || args.starts_with(' ')) {
        return false;
    }
    let words: Vec<&str> = args.split_whitespace().collect();
    let mut s = settings(&*host);
    let reply = match words.as_slice() {
        [] => status_line(&*host),
        ["menu"] => {
            crate::screen::open(host);
            return true;
        }
        ["debug"] => {
            debug(host);
            return true;
        }
        ["mute"] => {
            s.microphone_muted = true;
            tr("Microphone muted")
        }
        ["unmute"] => {
            s.microphone_muted = false;
            tr("Microphone on")
        }
        ["deafen"] => {
            s.deafened = true;
            tr("Voice chat off: you hear nobody and send nothing")
        }
        ["undeafen"] => {
            s.deafened = false;
            tr("Voice chat on")
        }
        ["mute", name] | ["unmute", name] => {
            let found = with(|e| e.players().into_iter().find(|p| p.name.eq_ignore_ascii_case(name))).flatten();
            match found {
                Some(p) => {
                    if words[0] == "mute" {
                        s.muted_players.insert(p.id);
                        format!("{} {}", p.name, tr("muted for you"))
                    } else {
                        s.muted_players.remove(&p.id);
                        format!("{} {}", p.name, tr("unmuted"))
                    }
                }
                None => format!("{} {name}", tr("No player with voice chat:")),
            }
        }
        _ => "/vc [menu|mute|unmute|deafen|undeafen|mute <player>|unmute <player>|debug]".into(),
    };
    save_settings(&*host, s);
    chat(host, &reply);
    true
}

/// `/vc debug`: where each voice heard was placed, and how each player with voice chat is
/// found in the world.
fn debug(host: &mut dyn ClientHost) {
    let Some((ticks, placed, players)) = with(|e| {
        let (ticks, placed) = e.debug();
        (ticks, placed, e.players())
    }) else {
        chat(host, &tr("Voice debug: no voice server here"));
        return;
    };
    let (player, known) = SESSION.with(|s| {
        let s = s.borrow();
        (s.player, s.players.clone())
    });
    let me = player.map(|(_, uuid)| uuid);
    let listener = player
        .and_then(|(id, _)| eyes(&*host, id))
        .map(|[x, y, z]| format!("{x:.1} {y:.1} {z:.1}"));
    let mut lines = vec![format!(
        "Voice debug: {ticks} ticks, you {} at {}",
        me.map(uuid_hex).unwrap_or_else(|| "?".into()),
        listener.unwrap_or_else(|| "nowhere".into())
    )];
    if placed.is_empty() {
        lines.push("Nobody heard in the last 2 s".into());
    }
    lines.extend(placed);
    for p in players.iter().filter(|p| Some(p.id) != me) {
        let entity = known.get(&p.id).copied();
        let at = entity.and_then(|id| position(&*host, id));
        lines.push(format!(
            "{} {}: entity {}, {}",
            p.name,
            uuid_hex(p.id),
            entity.map_or("none".into(), |e| e.to_string()),
            at.map_or("not in sight".into(), |[x, y, z]| format!("at {x:.1} {y:.1} {z:.1}")),
        ));
    }
    for l in lines {
        chat(host, &l);
    }
}

fn status_line(host: &dyn ClientHost) -> String {
    let none = || tr("Voice chat: this server has no Plasmo Voice");
    let Some(status) = with(|e| e.status()) else { return none() };
    let state = match status.connection {
        Connection::Off => return none(),
        Connection::Connecting => tr("connecting"),
        Connection::TimedOut => tr("no connection"),
        Connection::Connected => tr("connected"),
    };
    let s = settings(host);
    format!(
        "{} {VERSION}: {state}; {} {} ({:.0} dB); {} {}{}{}. {}: {}",
        tr("Voice chat"),
        tr("mic"),
        status.microphone.as_deref().unwrap_or("-"),
        status.microphone_db,
        tr("speakers"),
        status.speakers.as_deref().unwrap_or("-"),
        if s.microphone_muted { format!("; {}", tr("Microphone muted")) } else { String::new() },
        if s.deafened { format!("; {}", tr("Voice chat off")) } else { String::new() },
        tr("Menu"),
        label(&key_of(host, MENU)),
    )
}
