# Proximity Voice

Voice chat for [Horizon](https://playhorizon.dev) on servers that run
[Plasmo Voice](https://github.com/plasmoapp/plasmo-voice) 2.x. The server sees an ordinary Plasmo Voice
client: you hear the players near you, quieter the farther they are, and they hear you, whether they play
Horizon or Java Edition with the Plasmo Voice mod. Add-ons that use Plasmo Voice (groups, music discs such as
CDisc Music) work too.

This is a port of Plasmo Voice's client to Horizon, following its protocol, not an official Plasmo Voice
release. Plasmo Voice is made by [plasmoapp](https://github.com/plasmoapp); the design, the protocol and the
icons are theirs.

## What it does

- Joins the server's voice chat by itself: it registers `plasmo:voice/v2`, answers the server's handshake
  (RSA key exchange, AES/CBC voice encryption) and keeps the UDP link to the voice server.
- Sends your microphone, encoded with Opus at the server's rate and bitrate, on every activation the server
  offers (proximity, and add-ons' such as groups), heaviest first as Plasmo Voice orders them: push to talk,
  voice activation or "as proximity", a key that is held or toggles, and each activation's distance.
- Plays every source from where it is: players, entities (a plugin's jukebox), fixed places. The volume
  follows the distance as Plasmo Voice's does (linear, or cubed by default), in both ears, or panned left and
  right when you turn that on. Blocks between can muffle voices. Gains glide, so turning doesn't crackle.
- A settings screen in Plasmo Voice's layout (V): devices, volumes of each source line and each player (with
  mute and search), activations, overlay, microphone filters (noise gate, compressor, limiter), and keys.
- The microphone's state over the hotbar, and Plasmo Voice's icons over players' heads: a speaker while one
  speaks, and why one is silent (muted by you, voice chat off, microphone off), over the name tag when it
  shows. A list of who speaks in a corner can be turned on in the Overlay tab. Add-ons' own icons, which servers send as pictures, are shown as theirs.
- English and Russian, after the game's language.

## Keys and commands

| | Default |
|---|---|
| Voice settings | V |
| Push to talk (proximity) | Left Alt |
| Mute microphone | M |
| Voice chat on/off, distance up/down, blocks muffle on/off, talk on activations 1–4 | not bound |

Rebind them on the settings screen's Keys tab (a key or a mouse button: click the button, then press
the key or click the mouse button) or in Options > Controls > Proximity Voice. A talk key that is down
when the window loses focus (Alt+Tab) stops talking, and counts again only once it is let go. The activations
other than proximity (groups, add-ons) get the keys "activation 1" to "activation 4" in the order the server
lists them; the Keys tab names each one.

`/vc` says how the voice is doing; `/vc menu`, `/vc mute|unmute|deafen|undeafen`, `/vc mute <player>`,
`/vc debug` (where each source heard was placed).

## What it accesses

- **Microphone**: opened only on a server whose Plasmo Voice configures voice chat, closed when you leave it
  (or never, with "Disable input device").
- **Network**: UDP to the voice server the game server names (its own address, or the one in its config), and
  plugin messages on `plasmo:voice/v2` on the game connection. Audio is sent only while an activation speaks.
  Nothing else is contacted.
- **Files**: its settings in `horizon-mod-data/proximity_voice/settings.txt` in the game folder, and its keys
  in the game's options. (Versions before 0.5 kept theirs in `horizon-mods/.horizon-mod-data/proximity_voice/`:
  copy `settings.txt` over to keep them.)

## Limits

- Made and tested on Windows. The audio goes through cpal, as Horizon's own sound does, so Linux and macOS
  should work, untested.
- Icons are drawn pixel by pixel (in the world too, as small quads turned to the camera). No skin heads in
  the overlay, no HRTF, no stereo capture; a noise gate stands in for RNNoise.
- Players are found by their entities near you (within 512 blocks, refreshed once a second), as the client
  knows them.
- A native mod made for the Horizon Nightly `horizon-mod.toml` pins (`c666da0`, 2026-12-19). It uses only
  the mod API, so the launcher also builds it on later Nightlies while the API items it uses stay unchanged;
  when one changes, `cargo horizon-mod update` moves the pin and the mod is rebuilt.

## How it is built

A native Horizon mod (`.hmod`) on the public mod API (`horizon-mod-api`, content API 0.2), with no mixins:

- `horizon-mod.toml`: the id, version and the `[native]` pins (game 26.3, the Horizon and horizon-mixins
  commits). `Cargo.toml`/`Cargo.lock`: the crate; the lock pins cpal, getrandom and png (and what they
  reach) at the versions and checksums of the pinned Horizon's own `Cargo.lock`.
- `src/lib.rs`: the hooks (`impl Hooks`): login and logout, the plugin channel's payloads, the client tick,
  the HUD, the icons over heads (`render_level_stage`), `/vc`, and the settings screen's frame and input. `src/voice.rs`: the engine's glue,
  the settings file, keys, `/vc`, the HUD and the icons over heads. `src/screen.rs`: the settings screen (a mod screen,
  drawn with the game's widget sprites). `src/lang.rs`: the Russian lines; `assets/proximity_voice/lang/`:
  the key names in Options > Controls.
- `src/engine/` is a crate of its own: the protocol (`proto.rs`), AES (`aes.rs`), RSA (`rsa.rs`, Horizon's
  own pure-Rust RSA, LGPL-3.0-or-later, vendored), the UDP link, encoders and decoders (`engine.rs`,
  `codec.rs`), the filters (`dsp.rs`), the mixer and devices (`mixer.rs`, `audio.rs`), icons (`icons.rs`,
  generated by `tools/icons.py` from Plasmo Voice's; `texture.rs` for sent ones). `src/engine/src/opus/` is
  [rusty-opus](https://crates.io/crates/rusty-opus) 1.0.2, a pure-Rust Opus codec, vendored.

Package: `cargo horizon-mod build` (from the pinned Horizon's `crates/cargo-horizon-mod`) fetches the SDK into
`.horizon/sdk/` and writes `target/horizon-mod/proximity_voice.hmod`; `cargo horizon-mod check <file>` runs the
registry's checks on it. Put the file in the game's mods and the launcher builds it. `python tools/package.py`
packs the same files without the tool (no uses table, so the launcher treats the file as made for the pinned build
only). `cargo clippy --all-targets -- -D warnings` is clean; tests: `cargo test -p proximity-voice-engine`.
`cargo horizon-mod check` in the project folder also runs `cargo check` for wasm32, which a native mod with
`cpal` can't pass: check the built file instead.

## Licence

LGPL-3.0-only, as Plasmo Voice (see `LICENSE`); the icons are Plasmo Voice's, under the same licence.
`src/engine/src/opus/` is rusty-opus, BSD-3-Clause; its notice is at the top of `src/engine/src/opus/mod.rs`.

---

## По-русски

Голосовой чат для Horizon на серверах с Plasmo Voice 2.x. Сервер видит обычный клиент Plasmo Voice: вы
слышите игроков рядом (и в Horizon, и в Java с модом Plasmo Voice), тише, чем дальше они, а они слышат вас.
Работают аддоны: группы, пластинки (CDisc Music). Меню: V, говорить: Left Alt, микрофон: M, `/vc` показывает
состояние. Это нативный мод Horizon (`.hmod`): положите `dist/proximity_voice-<версия>.hmod` в моды, лаунчер
соберёт его сам. Настройки лежат в `horizon-mod-data/proximity_voice/settings.txt`.

Это порт клиента Plasmo Voice по его протоколу, не официальный релиз; авторы Plasmo Voice — plasmoapp.
Лицензия LGPL-3.0, как у оригинала.
