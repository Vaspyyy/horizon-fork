//! Guildmark Fusion Phase C + Slices D1–D6 client integration inside `PunyHorizon`:
//! - Zero-conversion 241 MB asset corpus discovery (`--guildmark-assets` / `GUILDMARK_ASSETS_DIR`)
//! - Wire handlers for all 13 `guildmark:*` channels (`hello`, `registry_sync`, `bootstrap`,
//!   `audio_atmo`, `session`, `combat`, `quest`, `world_map`, `dialogue`, `settlement`,
//!   `story`, `sea`, `empire`)
//! - Slice D1 action-combat controls: Dodge Roll/Backstep (`V` / `Left Alt`), Warden's Flask (`R`),
//!   Weapon Skill (`X`), Heavy Attack (`C`), Lock-On (`G`), Shield Guard/Parry sync, and melee combo sync
//! - Slices D2–D6 interactive RPG overlays, panels (`M`/`L`/`O`/`K`/`F`), multi-crew Ship Helm
//!   forwarding, voiced NPC dialogue `.ogg` playback, and live Era V World-Wonder horizon LOD refresh

use super::{Game, KeyCode};
use guildmark_client::ClientEvent;
use guildmark_protocol::d2_contracts::{QuestC2S, WorldMapC2S};
use guildmark_protocol::d3_world::{DialogueC2S, SettlementC2S};
use guildmark_protocol::d4_story::StoryC2S;
use guildmark_protocol::d5_sea::SeaC2S;
use guildmark_protocol::d6_empire::EmpireC2S;
use guildmark_protocol::{
    CHANNEL_COMBAT, CHANNEL_DIALOGUE, CHANNEL_EMPIRE, CHANNEL_QUEST, CHANNEL_SEA,
    CHANNEL_SETTLEMENT, CHANNEL_STORY, CHANNEL_WORLD_MAP, CombatC2S, WeaponClass,
};
use horizon_client::hud::{HudBatch, rgba};
use horizon_protocol::packets::{configuration::CustomPayload, play::Serverbound as S};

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

    fn send_guildmark_payload(&self, channel: &str, data: Vec<u8>) {
        if self.remote.is_some() {
            self.send(S::CustomPayload(CustomPayload {
                channel: channel.into(),
                data,
            }));
        }
    }

    fn send_guildmark_combat(&self, msg: &CombatC2S) {
        self.send_guildmark_payload(CHANNEL_COMBAT, msg.encode());
    }

    pub(super) fn send_guildmark_quest(&self, msg: &QuestC2S) {
        self.send_guildmark_payload(CHANNEL_QUEST, msg.encode());
    }

    pub(super) fn send_guildmark_world_map(&self, msg: &WorldMapC2S) {
        self.send_guildmark_payload(CHANNEL_WORLD_MAP, msg.encode());
    }

    pub(super) fn send_guildmark_dialogue(&self, msg: &DialogueC2S) {
        self.send_guildmark_payload(CHANNEL_DIALOGUE, msg.encode());
    }

    pub(super) fn send_guildmark_settlement(&self, msg: &SettlementC2S) {
        self.send_guildmark_payload(CHANNEL_SETTLEMENT, msg.encode());
    }

    pub(super) fn send_guildmark_story(&self, msg: &StoryC2S) {
        self.send_guildmark_payload(CHANNEL_STORY, msg.encode());
    }

    pub(super) fn send_guildmark_sea(&self, msg: &SeaC2S) {
        self.send_guildmark_payload(CHANNEL_SEA, msg.encode());
    }

    pub(super) fn send_guildmark_empire(&self, msg: &EmpireC2S) {
        self.send_guildmark_payload(CHANNEL_EMPIRE, msg.encode());
    }

    pub(super) fn resolve_guildmark_ogg(&self, event_key: &str) -> String {
        self.guildmark
            .assets
            .as_ref()
            .and_then(|a| a.resolve_sound_ogg(event_key, 0).ok())
            .map_or_else(
                || "unresolved".to_owned(),
                |p| p.to_string_lossy().into_owned(),
            )
    }

    fn sync_guildmark_local_uuid(&mut self) {
        if self.remote.is_some() && self.guildmark.sea.local_player_uuid.is_none() {
            let uuid = horizon_protocol::crypto::uuid_string(self.own_uuid());
            self.guildmark.sea.set_local_player_uuid(&uuid);
        }
    }

    fn held_guildmark_weapon_class(&self) -> Option<WeaponClass> {
        self.inventory
            .get(self.selected)
            .and_then(Option::as_ref)
            .and_then(|stack| WeaponClass::from_item_key(&stack.item))
    }

    fn is_shield_raised(&self) -> bool {
        let Some((slot, _)) = self.using else {
            return false;
        };
        let stack = self.stack_in(slot);
        stack.is_some_and(|s| s.item.contains("shield"))
    }

    /// Handles Slice D1 action-combat key presses while playing on a Guildmark server.
    /// Returns `true` if the key was consumed.
    pub(super) fn handle_guildmark_combat_key(&mut self, key: KeyCode) -> bool {
        match key {
            KeyCode::KeyV | KeyCode::AltLeft => {
                self.guildmark_trigger_dodge();
                true
            }
            KeyCode::KeyR => {
                self.guildmark_trigger_drink_flask();
                true
            }
            KeyCode::KeyX => {
                self.guildmark_trigger_weapon_skill();
                true
            }
            KeyCode::KeyC => {
                self.guildmark_trigger_heavy_attack();
                true
            }
            KeyCode::KeyG if !self.has_quick_actions() => {
                self.guildmark_toggle_lock_on();
                true
            }
            _ => false,
        }
    }

    /// Initiates a Dodge Roll (when moving) or Backstep (when standing still), predicting velocity
    /// locally and sending authoritative `CombatC2S::StartMove` to PunyPumpkin.
    fn guildmark_trigger_dodge(&mut self) {
        let (moving, move_yaw) = if let Some(ref p) = self.player {
            let [strafe, forward] = p.move_vector;
            let mag = strafe.hypot(forward);
            if mag > 0.05 {
                let rel_deg = (-strafe).atan2(forward).to_degrees();
                (true, self.yaw + rel_deg)
            } else {
                (false, self.yaw)
            }
        } else {
            (false, self.yaw)
        };
        let stam = self.guildmark.hud.stamina.value;
        if let Some(pkt) = self.guildmark.combat.request_dodge(moving, move_yaw, stam) {
            log::info!(
                "Horizon: Guildmark combat_input action={} yaw={move_yaw:.1} stam={stam:.1}",
                if moving { "roll" } else { "backstep" },
            );
            self.send_guildmark_combat(&pkt);
            let _ = self
                .guildmark
                .music
                .play_cue("combat.roll", 0.8, self.guildmark.assets.as_ref());
        }
    }

    /// Drinks from the Warden's Flask (`[R]`).
    fn guildmark_trigger_drink_flask(&mut self) {
        let owned = self.guildmark.hud.flask_owned;
        let charges = self.guildmark.hud.flask_charges;
        if let Some(pkt) = self.guildmark.combat.request_drink_flask(owned, charges) {
            log::info!(
                "Horizon: Guildmark combat_input action=drink_flask charges={charges}/{}",
                self.guildmark.hud.max_flask_charges
            );
            self.send_guildmark_combat(&pkt);
        }
    }

    /// Triggers the held weapon's Focus-consuming Weapon Skill (`[X]`).
    fn guildmark_trigger_weapon_skill(&mut self) {
        let wc = self
            .held_guildmark_weapon_class()
            .unwrap_or(WeaponClass::StraightSword);
        let stam = self.guildmark.hud.stamina.value;
        let focus = self.guildmark.hud.focus.value;
        if let Some(pkt) = self
            .guildmark
            .combat
            .request_weapon_skill(wc, self.yaw, stam, focus)
        {
            log::info!(
                "Horizon: Guildmark combat_input action=weapon_skill class={:?} stam={stam:.1} focus={focus:.1}",
                wc
            );
            self.send_guildmark_combat(&pkt);
            self.swing_arm();
            if let Some(target_id) = self.guildmark_attack_target(4.8)
                && let Some(ref active) = self.guildmark.combat.active_move
            {
                let strike = CombatC2S::Strike {
                    seq: active.seq,
                    window: 0,
                    targets: vec![target_id],
                };
                self.send_guildmark_combat(&strike);
            }
        }
    }

    /// Triggers the held weapon's Heavy Attack (`[C]`).
    fn guildmark_trigger_heavy_attack(&mut self) {
        let wc = self
            .held_guildmark_weapon_class()
            .unwrap_or(WeaponClass::StraightSword);
        let stam = self.guildmark.hud.stamina.value;
        if let Some(pkt) = self
            .guildmark
            .combat
            .request_heavy_attack(wc, self.yaw, stam)
        {
            log::info!(
                "Horizon: Guildmark combat_input action=heavy_attack class={:?} stam={stam:.1}",
                wc
            );
            self.send_guildmark_combat(&pkt);
            self.swing_arm();
            if let Some(target_id) = self.guildmark_attack_target(4.4)
                && let Some(ref active) = self.guildmark.combat.active_move
            {
                let strike = CombatC2S::Strike {
                    seq: active.seq,
                    window: 0,
                    targets: vec![target_id],
                };
                self.send_guildmark_combat(&strike);
            }
        }
    }

    /// Toggles Lock-On (`[G]`) to the nearest living mob within 20 blocks (preferring mobs near view center).
    fn guildmark_toggle_lock_on(&mut self) {
        if self.guildmark.combat.lock_on_target.is_some() {
            let pkt = self.guildmark.combat.set_lock_on(None);
            self.send_guildmark_combat(&pkt);
            log::info!("Horizon: Guildmark combat_input action=lock_on_clear");
            return;
        }
        let target = self.guildmark_nearest_attackable_mob(20.0);
        let pkt = self.guildmark.combat.set_lock_on(target);
        self.send_guildmark_combat(&pkt);
        if target.is_some() {
            let _ = self
                .guildmark
                .music
                .play_cue("combat.lock_on", 0.75, self.guildmark.assets.as_ref());
        }
        log::info!("Horizon: Guildmark combat_input action=lock_on target={target:?}");
    }

    /// Sends a Slice D1 light combo `StartMove` alongside a remote melee left-click attack.
    pub(in crate::game) fn guildmark_on_melee_swing(&mut self, _target_id: Option<i32>) {
        let wc = self
            .held_guildmark_weapon_class()
            .unwrap_or(WeaponClass::StraightSword);
        let (airborne, sprinting) = self
            .player
            .as_ref()
            .map_or((false, false), |p| (!p.ground.on_ground, p.sprinting));
        let stam = self.guildmark.hud.stamina.value;
        if let Some(pkt) = self
            .guildmark
            .combat
            .request_light_attack(wc, airborne, sprinting, self.yaw, stam)
        {
            self.send_guildmark_combat(&pkt);
        }
    }

    fn guildmark_attack_target(&self, max_dist: f64) -> Option<i32> {
        if let (Some(locked), Some(p)) = (self.guildmark.combat.lock_on_target, self.player.as_ref())
            && let Some(mob) = self.mobs.iter().find(|m| m.id as i32 == locked && m.alive())
        {
            let dx = mob.position.x - p.position.x;
            let dy = mob.position.y - p.position.y;
            let dz = mob.position.z - p.position.z;
            if dx * dx + dy * dy + dz * dz <= max_dist * max_dist {
                return Some(locked);
            }
        }
        self.guildmark_nearest_attackable_mob(max_dist)
    }

    fn guildmark_nearest_attackable_mob(&self, max_dist: f64) -> Option<i32> {
        let p = self.player.as_ref()?;
        let max_sq = max_dist * max_dist;
        let yaw_rad = (-self.yaw).to_radians();
        let fx = f64::from(yaw_rad.sin());
        let fz = f64::from(yaw_rad.cos());
        let active_boss_entity = self
            .guildmark
            .story
            .active_boss
            .as_ref()
            .map(|b| b.entity_id);
        let mut best: Option<(f64, i32)> = None;
        for mob in &self.mobs {
            if !mob.alive()
                || matches!(
                    &*mob.kind.id,
                    "minecraft:player" | "minecraft:mannequin" | "minecraft:villager"
                )
            {
                continue;
            }
            let dx = mob.position.x - p.position.x;
            let dy = mob.position.y - p.position.y;
            let dz = mob.position.z - p.position.z;
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if dist_sq > max_sq || dist_sq < 0.01 {
                continue;
            }
            let horiz = dx.hypot(dz).max(0.001);
            let dot = ((dx * fx + dz * fz) / horiz).clamp(-1.0, 1.0);
            let is_active_boss = active_boss_entity == Some(mob.id as i32);
            let is_hostile =
                is_active_boss || mob.kind.category == "monster" || mob.kind.attack_damage > 0.0;
            // Strongly prefer the active Field Boss, then hostile monsters over passive livestock.
            let boss_bonus = if is_active_boss { -50.0 } else { 0.0 };
            let hostile_penalty = if is_hostile { 0.0 } else { 25.0 };
            let score = boss_bonus + hostile_penalty + dist_sq.sqrt() * (1.4 - 0.6 * dot);
            if best.is_none_or(|(b, _)| score < b) {
                best = Some((score, mob.id as i32));
            }
        }
        best.map(|(_, id)| id)
    }

    /// Advances Guildmark fog smoothing, HUD bar easing, Region Entry Banner, combat timers,
    /// dodge velocity impulses, shield guard edge sync, Lock-On tracking, and music crossfade.
    pub(super) fn tick_guildmark(&mut self) {
        let now = std::time::Instant::now();
        let dt = now
            .saturating_duration_since(self.guildmark_last_tick)
            .as_secs_f32()
            .clamp(0.0, 0.25);
        self.guildmark_last_tick = now;

        self.sync_guildmark_local_uuid();

        if self.guildmark.hud.active {
            if let Some(ref player) = self.player
                && let Ok(hp) = player.health.data.get(player.health.ids.health)
            {
                let hp = hp.max(0.0);
                let max_hp = self.guildmark.hud.health.max.max(hp).max(20.0);
                self.guildmark.hud.health.set(hp, max_hp);
            }

            // Sync shield guard state edges for crisp 6-tick server parry timing.
            let guarding = self.is_shield_raised();
            if let Some(pkt) = self.guildmark.combat.set_guard(guarding, self.yaw) {
                self.send_guildmark_combat(&pkt);
            }

            // Drive crisp Dodge Roll / Backstep horizontal velocity curve.
            if let Some((vx, vz)) = self.guildmark.combat.poll_dodge_velocity()
                && let Some(ref mut p) = self.player
            {
                p.velocity.x = f64::from(vx);
                p.velocity.z = f64::from(vz);
            }

            // Softly steer camera toward Lock-On target (and auto-clear if dead or >24 blocks).
            if let Some(target_id) = self.guildmark.combat.lock_on_target {
                let target_pos = self
                    .mobs
                    .iter()
                    .find(|m| m.id as i32 == target_id && m.alive())
                    .map(|m| m.position);
                if let (Some(tpos), Some(p)) = (target_pos, self.player.as_ref()) {
                    let dx = tpos.x - p.position.x;
                    let dz = tpos.z - p.position.z;
                    if dx * dx + dz * dz > 24.0 * 24.0 {
                        let pkt = self.guildmark.combat.set_lock_on(None);
                        self.send_guildmark_combat(&pkt);
                    } else if dx.hypot(dz) > 0.25 {
                        let desired_yaw = (-dx).atan2(dz).to_degrees() as f32;
                        let mut delta = (desired_yaw - self.yaw) % 360.0;
                        if delta > 180.0 {
                            delta -= 360.0;
                        } else if delta < -180.0 {
                            delta += 360.0;
                        }
                        self.yaw += delta * (dt * 10.0).min(1.0);
                    }
                } else {
                    let pkt = self.guildmark.combat.set_lock_on(None);
                    self.send_guildmark_combat(&pkt);
                }
            }

            // Forward 20 Hz Ship Helm WASD / anchor / bell controls when seated at Helm.
            self.tick_guildmark_ship_helm(dt);
        }

        let prev_dialogue_line = self
            .guildmark
            .living_world
            .dialogue
            .open
            .then_some((
                self.guildmark.living_world.dialogue.session_id,
                self.guildmark.living_world.dialogue.active_line_idx,
            ));
        self.guildmark.tick(dt);
        if self.guildmark.living_world.dialogue.open {
            let cur = (
                self.guildmark.living_world.dialogue.session_id,
                self.guildmark.living_world.dialogue.active_line_idx,
            );
            if prev_dialogue_line.is_some_and(|prev| prev != cur)
                && let Some(line) = self
                    .guildmark
                    .living_world
                    .dialogue
                    .lines
                    .get(cur.1)
                && !line.voice_key.is_empty()
            {
                let ogg = self.resolve_guildmark_ogg(&line.voice_key);
                log::info!(
                    "Horizon: Guildmark dialogue_voice session={} line={} cue={} ogg={ogg}",
                    cur.0,
                    cur.1,
                    line.voice_key,
                );
            }
        }
        if let Some((era, mask)) = self.guildmark.empire.take_lod_refresh() {
            self.refresh_continental_lod_era_and_wonders(era, mask, "empire_state");
        }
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
                self.sync_guildmark_local_uuid();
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
            guildmark_protocol::CHANNEL_COMBAT => {
                match self.guildmark.handle_combat(data) {
                    Ok(ClientEvent::CombatUpdated { summary, sfx_cue }) => {
                        log::info!(
                            "Horizon: Guildmark combat {summary} cue={}",
                            sfx_cue.as_deref().unwrap_or("none"),
                        );
                    }
                    Err(e) => log::warn!("Horizon: Guildmark invalid combat payload: {e}"),
                    _ => {}
                }
                true
            }
            guildmark_protocol::CHANNEL_QUEST => {
                match self.guildmark.handle_quest(data) {
                    Ok(ClientEvent::QuestUpdated { summary, sfx_cue }) => {
                        log::info!(
                            "Horizon: Guildmark {summary} cue={}",
                            sfx_cue.as_deref().unwrap_or("none"),
                        );
                    }
                    Err(e) => log::warn!("Horizon: Guildmark invalid quest payload: {e}"),
                    _ => {}
                }
                true
            }
            guildmark_protocol::CHANNEL_WORLD_MAP => {
                match self.guildmark.handle_world_map(data) {
                    Ok(ClientEvent::WorldMapUpdated { summary, sfx_cue }) => {
                        log::info!(
                            "Horizon: Guildmark {summary} cue={}",
                            sfx_cue.as_deref().unwrap_or("none"),
                        );
                    }
                    Err(e) => log::warn!("Horizon: Guildmark invalid world_map payload: {e}"),
                    _ => {}
                }
                true
            }
            guildmark_protocol::CHANNEL_DIALOGUE => {
                let was_open = self.guildmark.living_world.dialogue.open;
                match self.guildmark.handle_dialogue(data) {
                    Ok(ClientEvent::DialogueUpdated { summary, sfx_cue }) => {
                        let ogg = sfx_cue
                            .as_deref()
                            .map_or_else(|| "none".to_owned(), |k| self.resolve_guildmark_ogg(k));
                        log::info!(
                            "Horizon: Guildmark {summary} cue={} ogg={ogg}",
                            sfx_cue.as_deref().unwrap_or("none"),
                        );
                        if self.guildmark.living_world.dialogue.open && !was_open {
                            // Auto-open over-the-shoulder dialogue cleanly without colliding with other panels.
                            self.guildmark.contracts.map_open = false;
                            self.guildmark.contracts.ledger_open = false;
                            self.guildmark.contracts.board_open = false;
                            self.guildmark.empire.close_panel();
                            self.guildmark_ui.settlement_open = false;
                            self.capture(false);
                        } else if was_open
                            && !self.guildmark.living_world.dialogue.open
                            && !self.guildmark_any_modal_open()
                            && self.screen == super::Screen::Playing
                        {
                            self.capture(true);
                        }
                    }
                    Err(e) => log::warn!("Horizon: Guildmark invalid dialogue payload: {e}"),
                    _ => {}
                }
                true
            }
            guildmark_protocol::CHANNEL_SETTLEMENT => {
                match self.guildmark.handle_settlement(data) {
                    Ok(ClientEvent::SettlementUpdated { summary, sfx_cue }) => {
                        let ogg = sfx_cue
                            .as_deref()
                            .map_or_else(|| "none".to_owned(), |k| self.resolve_guildmark_ogg(k));
                        log::info!(
                            "Horizon: Guildmark {summary} cue={} ogg={ogg}",
                            sfx_cue.as_deref().unwrap_or("none"),
                        );
                    }
                    Err(e) => log::warn!("Horizon: Guildmark invalid settlement payload: {e}"),
                    _ => {}
                }
                true
            }
            guildmark_protocol::CHANNEL_STORY => {
                match self.guildmark.handle_story(data) {
                    Ok(ClientEvent::StoryUpdated {
                        summary,
                        sfx_cue,
                        music_key,
                    }) => {
                        let ogg = sfx_cue
                            .as_deref()
                            .map_or_else(|| "none".to_owned(), |k| self.resolve_guildmark_ogg(k));
                        log::info!(
                            "Horizon: Guildmark {summary} cue={} ogg={ogg} music={}",
                            sfx_cue.as_deref().unwrap_or("none"),
                            music_key.as_deref().unwrap_or("none"),
                        );
                    }
                    Err(e) => log::warn!("Horizon: Guildmark invalid story payload: {e}"),
                    _ => {}
                }
                true
            }
            guildmark_protocol::CHANNEL_SEA => {
                self.sync_guildmark_local_uuid();
                match self.guildmark.handle_sea(data) {
                    Ok(ClientEvent::SeaUpdated { summary, sfx_cue }) => {
                        let ogg = sfx_cue
                            .as_deref()
                            .map_or_else(|| "none".to_owned(), |k| self.resolve_guildmark_ogg(k));
                        log::info!(
                            "Horizon: Guildmark {summary} cue={} ogg={ogg}",
                            sfx_cue.as_deref().unwrap_or("none"),
                        );
                    }
                    Err(e) => log::warn!("Horizon: Guildmark invalid sea payload: {e}"),
                    _ => {}
                }
                true
            }
            guildmark_protocol::CHANNEL_EMPIRE => {
                match self.guildmark.handle_empire(data) {
                    Ok(ClientEvent::EmpireUpdated {
                        summary,
                        sfx_cue,
                        lod_refresh,
                    }) => {
                        let ogg = sfx_cue
                            .as_deref()
                            .map_or_else(|| "none".to_owned(), |k| self.resolve_guildmark_ogg(k));
                        log::info!(
                            "Horizon: Guildmark {summary} cue={} ogg={ogg} lod={lod_refresh:?}",
                            sfx_cue.as_deref().unwrap_or("none"),
                        );
                        if let Some((era, mask)) = lod_refresh {
                            self.refresh_continental_lod_era_and_wonders(
                                era,
                                mask,
                                "empire_s2c",
                            );
                        }
                    }
                    Err(e) => log::warn!("Horizon: Guildmark invalid empire payload: {e}"),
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

    /// Draws the always-on dark-iron & burnished-gold RPG HUD overlays (top-left vitals/season/meal/abyss,
    /// top-center Boss/Lock-On/Siege/War bars, top-right Contract Tracker & Boss Loot callout,
    /// bottom-center Ship Helm HUD, calligraphic Region/Story/Festival banners, and toasts).
    /// Interactive modal panels & voiced NPC dialogue are drawn later in `draw_guildmark_modals`
    /// above vanilla chat & toasts so they are never obstructed.
    pub(super) fn draw_guildmark_hud(&self, batch: &mut HudBatch) {
        if !self.guildmark.hud.active || self.title.is_some() {
            return;
        }
        let atlas = &self.gui.atlas;
        self.draw_guildmark_vital_bars(batch, atlas);
        self.draw_guildmark_purse_badge(batch, atlas);
        self.draw_guildmark_lock_on_plaque(batch, atlas);
        self.draw_guildmark_region_banner(batch, atlas);
        self.draw_guildmark_combat_toast(batch, atlas);
        self.draw_guildmark_d2_d6_hud(batch, atlas);
    }

    /// Draws interactive foreground Guildmark screens (`M` World Map, `L` Guild Ledger, `O` Voiced
    /// NPC Dialogue / Settlement / Market / Coach, `K` Living Empire) ABOVE vanilla chat & toasts.
    pub(super) fn draw_guildmark_modals(&self, batch: &mut HudBatch) {
        if !self.guildmark.hud.active || self.title.is_some() {
            return;
        }
        let atlas = &self.gui.atlas;
        self.draw_guildmark_d2_d6_modals(batch, atlas);
    }

    fn draw_guildmark_vital_bars(
        &self,
        batch: &mut HudBatch,
        atlas: &horizon_client::hud::HudAtlas,
    ) {
        let hud = &self.guildmark.hud;
        let combat = &self.guildmark.combat;
        let x = 6.0f32;
        let y = 6.0f32;
        let panel_w = 122.0f32;
        let panel_h = 50.0f32;

        // Border shifts bright burnished gold on Guard Counter or Parry Flash!
        let border_col = if combat.parry_flash_secs > 0.0 {
            rgba(255, 232, 130, 245)
        } else if combat.guard_counter_ready {
            rgba(232, 192, 92, 235)
        } else if combat.staggered {
            rgba(208, 66, 52, 235)
        } else {
            rgba(164, 130, 68, 210)
        };

        // Dark wrought-iron plaque with burnished-gold border & inner bevel.
        batch.fill(atlas, x - 1.0, y - 1.0, panel_w + 2.0, panel_h + 2.0, border_col);
        batch.fill_gradient(
            atlas,
            (x, y, panel_w, panel_h),
            rgba(24, 20, 18, 224),
            rgba(14, 12, 11, 234),
        );
        batch.fill(atlas, x + 2.0, y + 1.0, panel_w - 4.0, 1.0, rgba(216, 178, 98, 125));

        // 1. Health bar (crimson + golden damage trail + low-HP pulse below 30%).
        let hp_frac = hud.health.shown_frac();
        let low_pulse = if hp_frac < 0.30 {
            ((combat.low_hp_pulse_clock * 7.0).sin() * 0.5 + 0.5) * 45.0
        } else {
            0.0
        };
        draw_bar_row(
            batch,
            atlas,
            x + 5.0,
            y + 5.0,
            112.0,
            5.0,
            hp_frac,
            hud.health.trail_frac(),
            rgba((166.0 + low_pulse).min(255.0) as u8, 38, 38, 255),
            rgba((208.0 + low_pulse).min(255.0) as u8, 62, 58, 255),
        );

        // 2. Focus bar (sapphire arcane).
        draw_bar_row(
            batch,
            atlas,
            x + 5.0,
            y + 13.0,
            94.0,
            4.0,
            hud.focus.shown_frac(),
            hud.focus.trail_frac(),
            rgba(46, 92, 150, 255),
            rgba(78, 134, 204, 255),
        );

        // 3. Stamina bar (emerald green; flashes crimson-amber when exhausted!).
        let (stam_bot, stam_top) = if combat.exhausted_flash_secs > 0.0 {
            (rgba(182, 58, 42, 255), rgba(226, 112, 68, 255))
        } else {
            (rgba(56, 124, 52, 255), rgba(90, 166, 78, 255))
        };
        draw_bar_row(
            batch,
            atlas,
            x + 5.0,
            y + 20.0,
            104.0,
            4.0,
            hud.stamina.shown_frac(),
            hud.stamina.trail_frac(),
            stam_bot,
            stam_top,
        );

        // Divider hairline.
        batch.fill(atlas, x + 5.0, y + 27.0, panel_w - 10.0, 1.0, rgba(140, 110, 58, 130));

        // 4. Warden's Flask & Guild Marks footer row.
        let (flask_str, flask_col) = if hud.flask_owned {
            (
                format!("Flask {}/{} [R]", hud.flask_charges, hud.max_flask_charges),
                if hud.flask_charges > 0 {
                    rgba(232, 198, 122, 245)
                } else {
                    rgba(176, 112, 92, 230)
                },
            )
        } else {
            ("Flask —".to_owned(), rgba(154, 142, 124, 185))
        };
        let marks_str = format!("{}m", hud.guild_marks);
        let row1_start = batch.vertices.len();
        batch.text(atlas, &flask_str, x + 5.0, y + 29.5, flask_col, true);
        batch.scale_since(row1_start, x + 5.0, y + 29.5, 0.80, 0.80);

        let mw = HudBatch::text_width(atlas, &marks_str) * 0.80;
        let marks_start = batch.vertices.len();
        batch.text(
            atlas,
            &marks_str,
            x + panel_w - mw - 5.0,
            y + 29.5,
            rgba(235, 204, 116, 235),
            true,
        );
        batch.scale_since(marks_start, x + panel_w - mw - 5.0, y + 29.5, 0.80, 0.80);

        // 5. Region name + active combat state badge (`COUNTER!`, `GUARD`, `STAGGER`, or Era).
        let region_line = if hud.current_region_name.is_empty() {
            hud.current_region_subtitle.as_str()
        } else {
            hud.current_region_name.as_str()
        };
        let status_tag: String = if combat.parry_flash_secs > 0.0 {
            "PARRY!".into()
        } else if combat.guard_counter_ready {
            "COUNTER".into()
        } else if combat.staggered {
            "STAGGER".into()
        } else if combat.guarding {
            "GUARD".into()
        } else if let Some(mv) = combat.active_move_label() {
            mv.to_uppercase()
        } else {
            format!("Era {}", hud.world_era)
        };
        let status_col = if combat.parry_flash_secs > 0.0 || combat.guard_counter_ready {
            rgba(248, 214, 108, 250)
        } else if combat.staggered {
            rgba(230, 88, 72, 250)
        } else {
            rgba(188, 174, 150, 220)
        };
        let sw = HudBatch::text_width(atlas, &status_tag) * 0.72;
        let status_start = batch.vertices.len();
        batch.text(
            atlas,
            &status_tag,
            x + panel_w - sw - 5.0,
            y + 39.0,
            status_col,
            true,
        );
        batch.scale_since(status_start, x + panel_w - sw - 5.0, y + 39.0, 0.72, 0.72);

        let avail_w = (panel_w - sw - 14.0).max(36.0);
        let label_start = batch.vertices.len();
        batch.text(
            atlas,
            region_line,
            x + 5.0,
            y + 39.0,
            rgba(238, 226, 204, 230),
            true,
        );
        let line_w = HudBatch::text_width(atlas, region_line).max(1.0);
        let s = (avail_w / line_w).min(0.78).max(0.55);
        batch.scale_since(label_start, x + 5.0, y + 39.0, s, s);
    }

    fn draw_guildmark_purse_badge(
        &self,
        batch: &mut HudBatch,
        atlas: &horizon_client::hud::HudAtlas,
    ) {
        let Some(purse) = self.guildmark.combat.active_purse else {
            return;
        };
        let x = 6.0f32;
        let y = 59.0f32;
        let w = 122.0f32;
        let h = 13.0f32;
        let dist = self.player.as_ref().map_or(0, |p| {
            let dx = f64::from(purse.pos[0]) + 0.5 - p.position.x;
            let dy = f64::from(purse.pos[1]) - p.position.y;
            let dz = f64::from(purse.pos[2]) + 0.5 - p.position.z;
            (dx * dx + dy * dy + dz * dz).sqrt().round() as i32
        });
        batch.fill(atlas, x - 1.0, y - 1.0, w + 2.0, h + 2.0, rgba(168, 62, 52, 215));
        batch.fill(atlas, x, y, w, h, rgba(22, 14, 14, 226));
        let txt = format!("Lost Purse: {}m ({dist}b)", purse.amount);
        let tstart = batch.vertices.len();
        batch.text(atlas, &txt, x + 4.0, y + 3.0, rgba(242, 198, 128, 245), true);
        let tw = HudBatch::text_width(atlas, &txt).max(1.0);
        let s = ((w - 8.0) / tw).min(0.76).max(0.55);
        batch.scale_since(tstart, x + 4.0, y + 3.0, s, s);
    }

    fn draw_guildmark_lock_on_plaque(
        &self,
        batch: &mut HudBatch,
        atlas: &horizon_client::hud::HudAtlas,
    ) {
        let Some(target_id) = self.guildmark.combat.lock_on_target else {
            return;
        };
        // Avoid duplicating or overlapping when locked onto the active Field Boss (Boss Bar owns top-center!).
        if self
            .guildmark
            .story
            .active_boss
            .as_ref()
            .is_some_and(|b| b.entity_id == target_id)
        {
            return;
        }
        let Some(mob) = self.mobs.iter().find(|m| m.id as i32 == target_id && m.alive()) else {
            return;
        };
        let max_hp = mob.kind.max_health.max(mob.health).max(1.0);
        let frac = (mob.health / max_hp).clamp(0.0, 1.0);
        let staggered = self.guildmark.combat.is_entity_staggered(target_id);

        let w = 132.0f32;
        let h = if staggered { 27.0 } else { 18.0 };
        let x = (batch.width - w) * 0.5;
        let y = if self.guildmark.story.active_boss.is_some() {
            46.0f32
        } else {
            7.0f32
        };

        let border = if staggered {
            rgba(248, 210, 98, 240)
        } else {
            rgba(164, 130, 68, 210)
        };
        batch.fill(atlas, x - 1.0, y - 1.0, w + 2.0, h + 2.0, border);
        batch.fill(atlas, x, y, w, h, rgba(18, 15, 14, 224));

        let raw_name = mob.kind.id.rsplit(':').next().unwrap_or(&mob.kind.id);
        let title = format!("LOCKED: {}", raw_name.replace('_', " ").to_uppercase());
        let ts = batch.vertices.len();
        batch.text(atlas, &title, x + 4.0, y + 2.5, rgba(242, 232, 210, 240), true);
        batch.scale_since(ts, x + 4.0, y + 2.5, 0.72, 0.72);

        draw_bar_row(
            batch,
            atlas,
            x + 4.0,
            y + 11.0,
            w - 8.0,
            4.0,
            frac,
            frac,
            rgba(168, 38, 38, 255),
            rgba(216, 66, 58, 255),
        );

        if staggered {
            let prompt = "STANCE BROKEN — RIPOSTE";
            let pw = HudBatch::text_width(atlas, prompt) * 0.72;
            let ps = batch.vertices.len();
            batch.text(
                atlas,
                prompt,
                x + (w - pw) * 0.5,
                y + 17.5,
                rgba(250, 216, 108, 255),
                true,
            );
            batch.scale_since(ps, x + (w - pw) * 0.5, y + 17.5, 0.72, 0.72);
        }
    }

    fn draw_guildmark_combat_toast(
        &self,
        batch: &mut HudBatch,
        atlas: &horizon_client::hud::HudAtlas,
    ) {
        let Some(ref toast) = self.guildmark.combat.toast else {
            return;
        };
        let alpha_f = toast.alpha();
        let alpha_u8 = (alpha_f * 255.0).round() as u8;
        if alpha_u8 < 6 {
            return;
        }
        let cx = batch.width * 0.5;
        // Sit below any active Region Entry Banner so banners NEVER overlap!
        let top = if self.guildmark.active_banner().is_some() {
            (batch.height * 0.56).max(134.0).round()
        } else {
            (batch.height * 0.28).max(74.0).round()
        };

        let r = ((toast.accent_rgb >> 16) & 0xFF) as u8;
        let g = ((toast.accent_rgb >> 8) & 0xFF) as u8;
        let b = (toast.accent_rgb & 0xFF) as u8;

        let title_w = HudBatch::text_width(atlas, &toast.title).max(1.0);
        let sub_w = HudBatch::text_width(atlas, &toast.subtitle) * 0.82;
        let box_w = title_w.max(sub_w).max(130.0).min(batch.width - 40.0) + 24.0;
        let box_h = 26.0f32;
        let bx = cx - box_w * 0.5;

        batch.fill(
            atlas,
            bx - 1.0,
            top - 1.0,
            box_w + 2.0,
            box_h + 2.0,
            rgba(r, g, b, (f32::from(alpha_u8) * 0.85) as u8),
        );
        batch.fill(
            atlas,
            bx,
            top,
            box_w,
            box_h,
            rgba(16, 13, 12, (f32::from(alpha_u8) * 0.86) as u8),
        );
        batch.text(
            atlas,
            &toast.title,
            cx - title_w * 0.5,
            top + 4.0,
            rgba(248, 236, 208, alpha_u8),
            true,
        );
        let sub_start = batch.vertices.len();
        batch.text(
            atlas,
            &toast.subtitle,
            cx - sub_w * 0.5,
            top + 15.0,
            rgba(218, 204, 178, alpha_u8),
            true,
        );
        batch.scale_since(sub_start, cx - sub_w * 0.5, top + 15.0, 0.82, 0.82);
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
        // Sit cleanly below both the top-left vital plaque (y<=56) and top-right vanilla toasts (y<=64).
        let top = (batch.height * 0.30).max(76.0).round() + banner.rise_px;

        let title_w = HudBatch::text_width(atlas, &banner.title).max(1.0);
        let scale = 2.0f32.min((batch.width - 96.0).max(120.0) / title_w);
        let scaled_title_w = title_w * scale;
        let rule_w = (scaled_title_w + 76.0).min(batch.width - 72.0).max(150.0);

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

        let rule_y = top + 9.0 * scale + 5.0;
        let half_rule = rule_w * 0.5;
        let gold_mid = rgba(208, 170, 96, alpha_u8);
        let gold_soft = rgba(176, 138, 68, (alpha_u8 as f32 * 0.45) as u8);
        batch.fill(atlas, cx - half_rule, rule_y, half_rule * 0.4, 1.0, gold_soft);
        batch.fill(atlas, cx - half_rule * 0.6, rule_y, half_rule * 0.6 - 6.0, 1.0, gold_mid);
        batch.fill(atlas, cx + 6.0, rule_y, half_rule * 0.6 - 6.0, 1.0, gold_mid);
        batch.fill(atlas, cx + half_rule * 0.6, rule_y, half_rule * 0.4, 1.0, gold_soft);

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
pub(super) fn draw_bar_row(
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
