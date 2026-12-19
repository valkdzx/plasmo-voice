// Proximity Voice: a Plasmo Voice 2.x client for Horizon, as a native mod (.hmod). The game's
// side is `voice.rs` (the engine's glue, keys, `/vc`, the HUD and the icons over heads) and
// `screen.rs` (the settings screen); the engine (`src/engine`, the proximity-voice-engine crate)
// does the protocol, the UDP link, Opus, the filters and the audio devices.
//
// A port of Plasmo Voice's client (https://github.com/plasmoapp/plasmo-voice, LGPL-3.0-only),
// under the same licence.

mod lang;
mod screen;
mod voice;

use mod_api::*;

/// The mod's id, as `horizon-mod.toml` gives it.
pub(crate) const ID: &str = "proximity_voice";
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Default)]
struct Mod;

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn register(&self, r: &mut dyn Registrar, _cx: &RegistrationContext) {
        voice::register_keys(r);
    }

    fn client_player_logging_in(&self, host: &mut dyn ClientHost, event: &mut ClientPlayerLoggingInEvent) {
        voice::logged_in(host, event.player_id, event.uuid);
    }

    fn client_player_logging_out(&self, _host: &mut dyn ClientHost, _event: &mut ClientPlayerLoggingOutEvent) {
        voice::logged_out();
    }

    fn client_level_load(&self, _host: &mut dyn ClientHost, event: &mut ClientLevelLoadEvent<'_>) {
        voice::level(event.dimension);
    }

    fn client_packet(&self, host: &mut dyn ClientHost, event: &mut ClientPacketEvent<'_>) {
        if let Some(p) = &event.packet.custom_payload {
            voice::payload(host, &p.channel, &p.data);
        }
    }

    fn client_tick_post(&self, host: &mut dyn ClientHost, _event: &mut ClientTickPostEvent) {
        if let Some(language) = host.client_session().client_language() {
            lang::set_language(&language);
        }
        voice::tick(host);
    }

    fn gui_render_post(&self, host: &dyn ClientHost, event: &mut GuiRenderPostEvent<'_>) {
        if !event.gui_hidden {
            voice::hud(host, event.batch);
        }
    }

    fn render_name_tag(&self, _host: &dyn ClientHost, event: &mut RenderNameTagEvent<'_>) {
        voice::name_tag(event.entity_id, event.kind, event.visible);
    }

    fn render_level_stage(&self, host: &dyn ClientHost, event: &mut RenderLevelStageEvent<'_>) {
        if event.stage == RenderLevelStage::AfterTranslucentBlocks {
            voice::draw_heads(host, event.view, event.draw);
        }
    }

    fn register_client_commands(&self, _host: &mut dyn ClientHost, event: &mut RegisterClientCommandsEvent<'_>) {
        event.commands.push(Command::new("vc [args:text]"));
    }

    fn command(&self, host: &mut dyn ClientHost, event: &mut CommandEvent<'_>) -> Flow {
        if voice::command(host, event.command) { Flow::Cancel } else { Flow::Continue }
    }

    fn screen_render_post(&self, host: &dyn ClientHost, event: &mut ScreenRenderPostEvent<'_>) {
        if event.screen.id == "mod" {
            screen::draw(host, event.draw, event.screen.mouse);
        }
    }

    fn screen_mouse_button_pressed_pre(&self, host: &dyn ClientHost, event: &mut ScreenMouseButtonPressedPreEvent<'_>) -> Flow {
        taken(event.screen.id == "mod" && screen::click(host, gui_size(event.screen), event.screen.mouse, event.button))
    }

    fn screen_mouse_button_released_pre(&self, host: &dyn ClientHost, event: &mut ScreenMouseButtonReleasedPreEvent<'_>) -> Flow {
        taken(event.screen.id == "mod" && screen::release(host))
    }

    fn screen_mouse_dragged_pre(&self, host: &dyn ClientHost, event: &mut ScreenMouseDraggedPreEvent<'_>) -> Flow {
        taken(event.screen.id == "mod" && screen::drag(host, gui_size(event.screen), event.screen.mouse))
    }

    fn screen_mouse_scrolled_pre(&self, host: &dyn ClientHost, event: &mut ScreenMouseScrolledPreEvent<'_>) -> Flow {
        taken(event.screen.id == "mod" && screen::scroll(host, gui_size(event.screen), event.scroll[1] as f32))
    }

    fn screen_key_pressed_pre(&self, host: &dyn ClientHost, event: &mut ScreenKeyPressedPreEvent<'_>) -> Flow {
        taken(event.screen.id == "mod" && screen::key(host, event.key))
    }

    fn screen_char_typed_pre(&self, host: &dyn ClientHost, event: &mut ScreenCharTypedPreEvent<'_>) -> Flow {
        taken(event.screen.id == "mod" && screen::typed(host, event.c))
    }

    fn screen_closing(&self, _host: &dyn ClientHost, event: &mut ScreenClosingEvent<'_>) {
        screen::closed(event.screen.id);
    }
}

fn taken(yes: bool) -> Flow {
    if yes { Flow::Cancel } else { Flow::Continue }
}

/// The GUI's size: a mod screen's view covers the window when it has no panel of its own.
fn gui_size(screen: &ScreenView<'_>) -> [f32; 2] {
    let [x, y, w, h] = screen.rect;
    [x * 2.0 + w, y * 2.0 + h]
}
