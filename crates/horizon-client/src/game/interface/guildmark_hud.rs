//! Guildmark Fusion Phase C client integration inside `PunyHorizon`:
//! - Zero-conversion 241 MB asset corpus discovery (`--guildmark-assets` / `GUILDMARK_ASSETS_DIR`)
//! - Wire handlers for `guildmark:hello`, `guildmark:registry_sync`, `guildmark:bootstrap`,
//!   `guildmark:audio_atmo`, and `guildmark:session`
//! - Dark-iron & burnished-gold minimal RPG HUD (Health / Focus / Stamina / Warden's Flask / Region pill)
//! - Calligraphic upper-center Region Entry Banner (`RegionTitle.kt` layout)

use super::Game;
use guildmark_client::ClientEvent;
use horizon_client::hud::{HudBatch, rgba};

impl Game<'_> {
    /// Discovers and attaches the zero-conversion Guildmark asset corpus once at game startup.
    pub(super) fn init_guildmark_assets(&mut self) {
        let cache_dir = self
            .options
            .game_dir
            .as_deref()
            .map(|d| d.join("guildmark_cache"));
        match self.guildmark.discover_and_attach_assets(
            self.options.guildmark_assets.as_deref(),
            cache_dir.as_deref(),
        ) {
            Ok(true) => {
                if let Some(ref assets) = self.guildmark.assets {
                    let s = assets.stats();
                    log::info!(
                        "Horizon: Guildmark zero-conversion assets ready (oggs={}, pngs={}, anims={}, data={}, fp=0x{:016x})",
                        s.sound_oggs,
                        s.textures_png,
                        s.animations,
                        s.data_files,
                        assets.fingerprint().digest,
                    );
                }
            }
            Ok(false) => {
                log::info!("Horizon: Guildmark assets corpus not found (running without music/UI overlay)");
            }
            Err(e) => {
                log::warn!("Horizon: Failed to index Guildmark assets corpus: {e}");
            }
        }
    }

    /// Advances Guildmark fog smoothing, HUD bar easing, Region Entry Banner, and music crossfade.
    pub(super) fn tick_guildmark(&mut self) {
        let now = std::time::Instant::now();
        let dt = now
            .saturating_duration_since(self.guildmark_last_tick)
            .as_secs_f32()
            .clamp(0.0, 0.25);
        self.guildmark_last_tick = now;

        if self.guildmark.hud.active
            && let Some(ref player) = self.player
            && let Ok(hp) = player.health.data.get(player.health.ids.health)
        {
            let hp = hp.max(0.0);
            let max_hp = self.guildmark.hud.health.max.max(hp).max(20.0);
            self.guildmark.hud.health.set(hp, max_hp);
        }
        self.guildmark.tick(dt);
    }

    /// Dispatches a `guildmark:*` custom payload into `GuildmarkClientState`.
    /// Returns `true` if the channel was consumed.
    pub(super) fn handle_guildmark_payload(&mut self, channel: &str, data: &[u8]) -> bool {
        match channel {
            guildmark_protocol::CHANNEL_HELLO => {
                match self.guildmark.handle_hello(data) {
                    Ok(ClientEvent::HelloAccepted {
                        protocol_version,
                        crate_rev,
                        world_seed,
                    }) => {
                        log::info!(
                            "Horizon: Guildmark hello accepted (proto=v{protocol_version}, rev={crate_rev}, seed={world_seed})"
                        );
                    }
                    Ok(ClientEvent::HelloRejected { reason }) => {
                        log::error!("Horizon: Guildmark hello rejected: {reason}");
                    }
                    Err(e) => log::warn!("Horizon: Guildmark invalid hello payload: {e}"),
                    _ => {}
                }
                true
            }
            guildmark_protocol::CHANNEL_REGISTRY_SYNC => {
                match self.guildmark.handle_registry_sync(data) {
                    Ok(ClientEvent::RegistrySynced {
                        registry_hash,
                        entries,
                        schema_version,
                    }) => {
                        log::info!(
                            "Horizon: Guildmark registry_sync complete (entries={entries}, schema=v{schema_version}, hash=0x{registry_hash:016x})"
                        );
                    }
                    Err(e) => log::warn!("Horizon: Guildmark invalid registry_sync payload: {e}"),
                    _ => {}
                }
                true
            }
            guildmark_protocol::CHANNEL_BOOTSTRAP => {
                match self.guildmark.handle_bootstrap(data) {
                    Ok(ClientEvent::Bootstrapped {
                        chronicle_id,
                        region_name,
                        region_id_str,
                    }) => {
                        log::info!(
                            "Horizon: Guildmark bootstrap complete (chronicle={chronicle_id}, region={region_id_str}, name=\"{region_name}\")"
                        );
                    }
                    Err(e) => log::warn!("Horizon: Guildmark invalid bootstrap payload: {e}"),
                    _ => {}
                }
                true
            }
            guildmark_protocol::CHANNEL_AUDIO_ATMO => {
                match self.guildmark.handle_audio_atmo(data) {
                    Ok(ClientEvent::RegionTransition {
                        region_id,
                        region_id_str,
                        name,
                        fog_color,
                        music_key,
                        first_discovery,
                    }) => {
                        log::info!(
                            "Horizon: Guildmark region_transition id={region_id} kind={region_id_str} name=\"{name}\" fog=0x{fog_color:06x} music={} first={first_discovery}",
                            music_key.as_deref().unwrap_or("none"),
                        );
                    }
                    Ok(ClientEvent::CuePlayed {
                        sound_event,
                        resolved_ogg,
                    }) => {
                        log::info!(
                            "Horizon: Guildmark audio_cue event={sound_event} ogg={}",
                            resolved_ogg.as_deref().unwrap_or("unresolved"),
                        );
                    }
                    Err(e) => log::warn!("Horizon: Guildmark invalid audio_atmo payload: {e}"),
                    _ => {}
                }
                true
            }
            guildmark_protocol::CHANNEL_SESSION => {
                if let Ok(Some(ev)) = self.guildmark.handle_session(data) {
                    match ev {
                        ClientEvent::SessionUpdated {
                            paused,
                            solo,
                            player_count,
                        } => {
                            log::info!(
                                "Horizon: Guildmark session state (paused={paused}, solo={solo}, players={player_count})"
                            );
                        }
                        ClientEvent::ShutdownWarning(reason) => {
                            log::warn!("Horizon: Guildmark host shutdown notice: {reason}");
                        }
                        _ => {}
                    }
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// Draws the dark-iron & burnished-gold minimal RPG HUD (top-left) and calligraphic
    /// Region Entry Banner (upper-center). Non-interactive overlay: preserves controller focus.
    pub(super) fn draw_guildmark_hud(&self, batch: &mut HudBatch) {
        if !self.guildmark.hud.active || self.title.is_some() {
            return;
        }
        let atlas = &self.gui.atlas;
        self.draw_guildmark_vital_bars(batch, atlas);
        self.draw_guildmark_region_banner(batch, atlas);
    }

    fn draw_guildmark_vital_bars(
        &self,
        batch: &mut HudBatch,
        atlas: &horizon_client::hud::HudAtlas,
    ) {
        let hud = &self.guildmark.hud;
        let x = 6.0f32;
        let y = 6.0f32;
        let panel_w = 114.0f32;
        let panel_h = 45.0f32;

        // Dark wrought-iron plaque with burnished-gold border & inner bevel.
        batch.fill(atlas, x - 1.0, y - 1.0, panel_w + 2.0, panel_h + 2.0, rgba(164, 130, 68, 210));
        batch.fill_gradient(
            atlas,
            (x, y, panel_w, panel_h),
            rgba(24, 20, 18, 224),
            rgba(14, 12, 11, 232),
        );
        // Subtle top gold sheen hairline.
        batch.fill(atlas, x + 2.0, y + 1.0, panel_w - 4.0, 1.0, rgba(216, 178, 98, 120));

        // 1. Health bar (crimson with golden damage trail).
        draw_bar_row(
            batch,
            atlas,
            x + 5.0,
            y + 5.0,
            104.0,
            5.0,
            hud.health.shown_frac(),
            hud.health.trail_frac(),
            rgba(166, 38, 38, 255),
            rgba(208, 62, 58, 255),
        );
        // 2. Focus bar (sapphire arcane).
        draw_bar_row(
            batch,
            atlas,
            x + 5.0,
            y + 13.0,
            88.0,
            4.0,
            hud.focus.shown_frac(),
            hud.focus.trail_frac(),
            rgba(46, 92, 150, 255),
            rgba(78, 134, 204, 255),
        );
        // 3. Stamina bar (forest emerald).
        draw_bar_row(
            batch,
            atlas,
            x + 5.0,
            y + 20.0,
            96.0,
            4.0,
            hud.stamina.shown_frac(),
            hud.stamina.trail_frac(),
            rgba(56, 124, 52, 255),
            rgba(90, 166, 78, 255),
        );

        // Divider hairline.
        batch.fill(atlas, x + 5.0, y + 27.0, panel_w - 10.0, 1.0, rgba(140, 110, 58, 130));

        // 4. Warden's Flask & Era compact footer.
        let flask_str = format!("Flask {}/{}", hud.flask_charges, hud.max_flask_charges);
        let rank_str = format!("Era {}", hud.world_era);
        let row1_start = batch.vertices.len();
        batch.text(atlas, &flask_str, x + 5.0, y + 29.5, rgba(232, 198, 122, 245), true);
        batch.scale_since(row1_start, x + 5.0, y + 29.5, 0.85, 0.85);
        let rw = HudBatch::text_width(atlas, &rank_str) * 0.85;
        let rank_start = batch.vertices.len();
        batch.text(
            atlas,
            &rank_str,
            x + panel_w - rw - 5.0,
            y + 29.5,
            rgba(188, 174, 150, 225),
            true,
        );
        batch.scale_since(rank_start, x + panel_w - rw - 5.0, y + 29.5, 0.85, 0.85);

        let region_line = if hud.current_region_name.is_empty() {
            hud.current_region_subtitle.as_str()
        } else {
            hud.current_region_name.as_str()
        };
        let label_start = batch.vertices.len();
        batch.text(
            atlas,
            region_line,
            x + 5.0,
            y + 37.5,
            rgba(238, 226, 204, 230),
            true,
        );
        let line_w = HudBatch::text_width(atlas, region_line).max(1.0);
        let s = ((panel_w - 10.0) / line_w).min(0.85).max(0.60);
        batch.scale_since(label_start, x + 5.0, y + 37.5, s, s);
    }

    fn draw_guildmark_region_banner(
        &self,
        batch: &mut HudBatch,
        atlas: &horizon_client::hud::HudAtlas,
    ) {
        let Some(banner) = self.guildmark.active_banner() else {
            return;
        };
        let alpha_u8 = (banner.alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
        if alpha_u8 < 4 {
            return;
        }
        let cx = batch.width * 0.5;
        // Sit cleanly below both the top-left vital plaque (y<=51) and top-right vanilla toasts (y<=64).
        let top = (batch.height * 0.30).max(76.0).round() + banner.rise_px;

        let title_w = HudBatch::text_width(atlas, &banner.title).max(1.0);
        let scale = 2.0f32.min((batch.width - 96.0).max(120.0) / title_w);
        let scaled_title_w = title_w * scale;
        let rule_w = (scaled_title_w + 76.0).min(batch.width - 72.0).max(150.0);

        // Soft dark atmospheric backing band behind the banner for razor readability over any sky.
        let band_h = if banner.new_region_label.is_some() { 54.0 } else { 44.0 };
        let band_y = if banner.new_region_label.is_some() {
            top - 15.0
        } else {
            top - 6.0
        };
        let band_w = (rule_w + 56.0).min(batch.width - 36.0);
        let band_alpha = ((alpha_u8 as f32) * 0.44) as u8;
        batch.fill_gradient(
            atlas,
            (cx - band_w * 0.5, band_y, band_w, band_h * 0.5),
            rgba(10, 9, 8, 0),
            rgba(10, 9, 8, band_alpha),
        );
        batch.fill_gradient(
            atlas,
            (cx - band_w * 0.5, band_y + band_h * 0.5, band_w, band_h * 0.5),
            rgba(10, 9, 8, band_alpha),
            rgba(10, 9, 8, 0),
        );

        // Optional "NEW REGION DISCOVERED" burnished-gold overline.
        if let Some(over) = banner.new_region_label {
            let ow = HudBatch::text_width(atlas, over);
            let over_start = batch.vertices.len();
            batch.text(
                atlas,
                over,
                cx - ow * 0.5,
                top - 11.0,
                rgba(229, 194, 103, alpha_u8),
                true,
            );
            batch.scale_since(over_start, cx, top - 11.0, 0.85, 0.85);
        }

        // Large calligraphic Region Title (`2.0x` scaled ivory parchment with drop shadow).
        let title_start = batch.vertices.len();
        batch.text(
            atlas,
            &banner.title,
            cx - title_w * 0.5,
            top,
            rgba(245, 235, 214, alpha_u8),
            true,
        );
        batch.scale_since(title_start, cx, top, scale, scale);

        // Gilded horizontal rule + centered diamond filigree (`RegionTitle.kt` divider).
        let rule_y = top + 9.0 * scale + 5.0;
        let half_rule = rule_w * 0.5;
        let gold_mid = rgba(208, 170, 96, alpha_u8);
        let gold_soft = rgba(176, 138, 68, (alpha_u8 as f32 * 0.45) as u8);
        // Outer tapered segments + inner bright gold core.
        batch.fill(atlas, cx - half_rule, rule_y, half_rule * 0.4, 1.0, gold_soft);
        batch.fill(atlas, cx - half_rule * 0.6, rule_y, half_rule * 0.6 - 6.0, 1.0, gold_mid);
        batch.fill(atlas, cx + 6.0, rule_y, half_rule * 0.6 - 6.0, 1.0, gold_mid);
        batch.fill(atlas, cx + half_rule * 0.6, rule_y, half_rule * 0.4, 1.0, gold_soft);

        // Centered rotated diamond ornament (`7x7` GUI px).
        let dy = rule_y + 0.5;
        batch.fill_quad(
            atlas,
            [
                [cx, dy - 3.5],
                [cx + 3.5, dy],
                [cx, dy + 3.5],
                [cx - 3.5, dy],
            ],
            rgba(235, 200, 118, alpha_u8),
        );
        batch.fill_quad(
            atlas,
            [
                [cx, dy - 1.5],
                [cx + 1.5, dy],
                [cx, dy + 1.5],
                [cx - 1.5, dy],
            ],
            rgba(255, 244, 210, alpha_u8),
        );

        // Soft parchment Region Subtitle below the rule.
        let sub_w = HudBatch::text_width(atlas, &banner.subtitle);
        batch.text(
            atlas,
            &banner.subtitle,
            cx - sub_w * 0.5,
            rule_y + 7.0,
            rgba(214, 201, 174, alpha_u8),
            true,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_bar_row(
    batch: &mut HudBatch,
    atlas: &horizon_client::hud::HudAtlas,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    shown_frac: f32,
    trail_frac: f32,
    bottom_color: u32,
    top_color: u32,
) {
    // Iron recess frame + gold rim.
    batch.fill(atlas, x - 1.0, y - 1.0, w + 2.0, h + 2.0, rgba(96, 78, 48, 200));
    batch.fill(atlas, x, y, w, h, rgba(12, 10, 9, 240));

    let shown_w = (w * shown_frac.clamp(0.0, 1.0)).round();
    let trail_w = (w * trail_frac.clamp(0.0, 1.0)).round();
    if trail_w > shown_w {
        batch.fill(atlas, x, y, trail_w, h, rgba(212, 175, 55, 215));
    }
    if shown_w > 0.0 {
        batch.fill_gradient(atlas, (x, y, shown_w, h), top_color, bottom_color);
    }
}
