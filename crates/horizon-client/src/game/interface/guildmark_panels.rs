//! Guildmark Fusion Slices D2–D6 interactive dark-iron & burnished-gold RPG panels, overlays,
//! keybinds, mouse interactions, and 20 Hz Ship Helm input forwarding inside `PunyHorizon`.
//!
//! Zero-overlap HUD & modal screen layout:
//! - Top-Left (`x=6`): Slice D1 Vital Plaque & Purse -> D5 Season/Meal -> D4 Companion/Party/Story -> D5 Abyss
//! - Top-Center (`y=6`): D4 Field Boss HP/Posture/Phase/Co-Op Bar -> D3 Siege / D6 War Front strip
//! - Top-Right (`x=w-134`): D2 Compact Pinned Contract Tracker + Keybind Strip + D4 `[F]` Instanced Boss Loot Claim
//! - Bottom-Center above Hotbar (`y=h-96`): D5 Multi-Crew Ship Helm Compass, Wind Vane, Sail Trim, Knots & Crew
//! - Center Calligraphic Band: Region Entry Banner / D4 Story Banner / D3 Festival Banner / Priority Toast (never colliding)
//! - Interactive Modal Screens (mutually exclusive):
//!   - `M` — Watercolour Parchment World Map (`D2`)
//!   - `L` — Guild Ledger, Quest Board Offers, Relics & Tales (`D2`)
//!   - `O` — Over-the-Shoulder Voiced NPC Dialogue & Settlement/Market/Coach/Homestead (`D3`)
//!   - `K` — 5-Era Living Empire, Vassals, Dynasty/Council, War Fronts & World-Wonders (`D6`)

use std::cell::RefCell;

use super::guildmark_hud::draw_bar_row;
use super::{Game, KeyCode, MouseButton, Screen};
use guildmark_client::d2_contracts::ContractsAndMapClientState;
use guildmark_client::d3_world::HomesteadStatusUi;
use guildmark_client::d4_story::StoryAndBossClientState;
use guildmark_client::d5_sea::SeaAndSeasonClientState;
use guildmark_client::d6_empire::{EmpireClientState, EmpirePanelTab};
use guildmark_protocol::d2_contracts::{
    ContractStatus, FOG_TILE_BLOCKS, PinKind, QuestC2S, RelicRarity, WorldMapC2S,
};
use guildmark_protocol::d3_world::{DialogueC2S, SettlementC2S};
use guildmark_protocol::d5_sea::{CookStation, CrewSeat, SeaC2S};
use guildmark_protocol::d6_empire::{
    CharterPath, CivicEdict, CouncilDecreeKind, CouncilOffice, EmpireC2S, EmpireEra, FealtyTier,
    RegimentKind, RivalPower, WonderKind,
};
use horizon_client::hud::{HudAtlas, HudBatch, rgba};

// ── Shared Dark-Iron & Burnished-Gold Palette ────────────────────────────────────────────────────

const IRON_TOP: u32 = rgba(26, 22, 20, 240);
const IRON_BOT: u32 = rgba(14, 12, 11, 246);
const IRON_SUB: u32 = rgba(20, 17, 15, 228);
const GOLD_BORDER: u32 = rgba(182, 144, 74, 232);
const GOLD_BRIGHT: u32 = rgba(242, 208, 112, 250);
const GOLD_SOFT: u32 = rgba(212, 174, 96, 120);
const INK_IVORY: u32 = rgba(244, 234, 212, 248);
const INK_MUTED: u32 = rgba(190, 178, 154, 226);
const INK_DIM: u32 = rgba(144, 132, 114, 200);
const INK_READY: u32 = rgba(108, 224, 116, 250);
const INK_CRIMSON: u32 = rgba(232, 92, 78, 250);

// ── Local UI State ───────────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum LedgerTab {
    #[default]
    Contracts,
    Relics,
    Tales,
}

impl LedgerTab {
    const ALL: [Self; 3] = [Self::Contracts, Self::Relics, Self::Tales];

    const fn label(self) -> &'static str {
        match self {
            Self::Contracts => "Contracts",
            Self::Relics => "Relics",
            Self::Tales => "Tales",
        }
    }

    const fn next(self) -> Self {
        match self {
            Self::Contracts => Self::Relics,
            Self::Relics => Self::Tales,
            Self::Tales => Self::Contracts,
        }
    }

    const fn prev(self) -> Self {
        match self {
            Self::Contracts => Self::Tales,
            Self::Relics => Self::Contracts,
            Self::Tales => Self::Relics,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SettlementTab {
    #[default]
    Village,
    Market,
    Coach,
    Homestead,
}

impl SettlementTab {
    const ALL: [Self; 4] = [Self::Village, Self::Market, Self::Coach, Self::Homestead];

    const fn label(self) -> &'static str {
        match self {
            Self::Village => "Townsfolk",
            Self::Market => "Market",
            Self::Coach => "Coach",
            Self::Homestead => "Homestead",
        }
    }

    const fn next(self) -> Self {
        match self {
            Self::Village => Self::Market,
            Self::Market => Self::Coach,
            Self::Coach => Self::Homestead,
            Self::Homestead => Self::Village,
        }
    }

    const fn prev(self) -> Self {
        match self {
            Self::Village => Self::Homestead,
            Self::Market => Self::Village,
            Self::Coach => Self::Market,
            Self::Homestead => Self::Coach,
        }
    }
}

const EMPIRE_TABS: [EmpirePanelTab; 5] = [
    EmpirePanelTab::Overview,
    EmpirePanelTab::VassalsAndTreasury,
    EmpirePanelTab::DynastyAndCouncil,
    EmpirePanelTab::WarFronts,
    EmpirePanelTab::WorldWonders,
];

const fn empire_tab_label(tab: EmpirePanelTab) -> &'static str {
    match tab {
        EmpirePanelTab::Overview => "Realm",
        EmpirePanelTab::VassalsAndTreasury => "Vassals",
        EmpirePanelTab::DynastyAndCouncil => "Court",
        EmpirePanelTab::WarFronts => "Wars",
        EmpirePanelTab::WorldWonders => "Wonders",
    }
}

#[derive(Clone, Copy, Debug)]
enum PanelAction {
    CloseModal,
    // Map
    MapZoomIn,
    MapZoomOut,
    MapPlacePin,
    MapCenterPlayer,
    MapToggleLegend,
    // Ledger
    LedgerTab(LedgerTab),
    AcceptOffer(usize),
    SelectContract(u64),
    TurnInContract(i64, u64),
    TogglePinContract(u64),
    RefreshBoard,
    OpenRelicCache,
    // Dialogue
    PickDialogueChoice(usize),
    // Settlement
    SettlementTab(SettlementTab),
    TalkTownsperson(i32, i64),
    SelectMarketGood(usize),
    MarketBuy,
    MarketSell,
    RideCoachStop(usize),
    FollowPartyCoach,
    ClaimHomestead,
    UpgradeHomestead,
    // Empire
    EmpireTab(EmpirePanelTab),
    FoundRealm,
    AdvanceEra,
    ToggleEdict(CivicEdict),
    AnnexVassal,
    EnactDecree(CouncilOffice, CouncilDecreeKind),
    DeclareWar(RivalPower),
    RaiseRegiment(RegimentKind),
    LaunchBattle(i64, bool),
    CommissionWonder,
    ContributeWonder(i64),
    SelectWonder(usize),
}

#[derive(Clone, Copy, Debug)]
struct HitRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    action: PanelAction,
}

/// Lightweight per-client UI state for Slices D2–D6 panels & 20 Hz Ship Helm controls.
#[derive(Default)]
pub(crate) struct GuildmarkPanelsUi {
    pub(super) ledger_tab: LedgerTab,
    pub(super) settlement_open: bool,
    pub(super) settlement_tab: SettlementTab,
    pub(super) selected_wonder_idx: usize,
    pub(super) helm_accum_secs: f32,
    pub(super) last_helm_input: (i8, i8),
    pub(super) pending_helm_anchor: bool,
    pub(super) pending_helm_bell: bool,
    pub(super) custom_pin_seq: u32,
    hit_rects: RefCell<Vec<HitRect>>,
}

impl GuildmarkPanelsUi {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    fn clear_hits(&self) {
        self.hit_rects.borrow_mut().clear();
    }

    fn push_hit(&self, x: f32, y: f32, w: f32, h: f32, action: PanelAction) {
        self.hit_rects.borrow_mut().push(HitRect {
            x,
            y,
            w,
            h,
            action,
        });
    }

    fn hit_at(&self, cx: f32, cy: f32) -> Option<PanelAction> {
        let rects = self.hit_rects.borrow();
        rects
            .iter()
            .rev()
            .find(|r| cx >= r.x && cx <= r.x + r.w && cy >= r.y && cy <= r.y + r.h)
            .map(|r| r.action)
    }
}

// ── Game Integration: Input, Ship Helm, Actions & Rendering ──────────────────────────────────────

impl Game<'_> {
    /// Returns `true` when any interactive Guildmark modal panel or voiced NPC dialogue is open.
    pub(super) fn guildmark_any_modal_open(&self) -> bool {
        self.guildmark.living_world.dialogue.open
            || self.guildmark.contracts.map_open
            || self.guildmark.contracts.ledger_open
            || self.guildmark.contracts.board_open
            || self.guildmark_ui.settlement_open
            || self.guildmark.empire.open_panel.is_some()
    }

    fn guildmark_close_all_modals(&mut self) {
        if self.guildmark.living_world.dialogue.open
            && let Some(pkt) = self.guildmark.living_world.dialogue.close_panel()
        {
            self.send_guildmark_dialogue(&pkt);
        }
        if self.guildmark.contracts.map_open {
            let (pkt, _) = self.guildmark.contracts.toggle_map();
            self.send_guildmark_world_map(&pkt);
        }
        self.guildmark.contracts.ledger_open = false;
        self.guildmark.contracts.board_open = false;
        self.guildmark_ui.settlement_open = false;
        self.guildmark.empire.close_panel();
    }

    fn guildmark_player_block_pos(&self) -> [i32; 3] {
        self.player.as_ref().map_or([0, 72, 0], |p| {
            [
                p.position.x.floor() as i32,
                p.position.y.floor() as i32,
                p.position.z.floor() as i32,
            ]
        })
    }

    fn guildmark_nearest_ship(&self, max_dist: f64) -> Option<u64> {
        let p = self.player.as_ref()?;
        let max_sq = max_dist * max_dist;
        let mut best: Option<(f64, u64)> = None;
        for (&ship_id, ship) in &self.guildmark.sea.tracked_ships {
            let dx = ship.auth.pos[0] - p.position.x;
            let dy = ship.auth.pos[1] - p.position.y;
            let dz = ship.auth.pos[2] - p.position.z;
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if dist_sq <= max_sq && best.is_none_or(|(b, _)| dist_sq < b) {
                best = Some((dist_sq, ship_id));
            }
        }
        best.map(|(_, id)| id)
    }

    fn guildmark_play_ui_sfx(&self, key: &str) {
        let _ = self
            .guildmark
            .music
            .play_cue(key, 0.75, self.guildmark.assets.as_ref());
    }

    /// Top-level Guildmark keyboard dispatcher called from `play_keys.rs` while `Screen::Playing`.
    pub(super) fn handle_guildmark_key(&mut self, key: KeyCode) -> bool {
        // 1. Global modal panel toggles (`M`, `L`, `O`, `K`).
        match key {
            KeyCode::KeyM => {
                self.toggle_guildmark_world_map();
                return true;
            }
            KeyCode::KeyL => {
                self.toggle_guildmark_ledger();
                return true;
            }
            KeyCode::KeyO => {
                self.toggle_guildmark_settlement_or_dialogue();
                return true;
            }
            KeyCode::KeyK => {
                self.toggle_guildmark_empire();
                return true;
            }
            _ => {}
        }

        // 2. Active modal screen input handling (consumes Esc/digits/arrows/Enter/Tab cleanly).
        if self.guildmark.living_world.dialogue.open {
            return self.handle_guildmark_dialogue_key(key);
        }
        if self.guildmark.contracts.map_open {
            return self.handle_guildmark_map_key(key);
        }
        if self.guildmark.contracts.ledger_open || self.guildmark.contracts.board_open {
            return self.handle_guildmark_ledger_key(key);
        }
        if self.guildmark_ui.settlement_open {
            return self.handle_guildmark_settlement_key(key);
        }
        if self.guildmark.empire.open_panel.is_some() {
            return self.handle_guildmark_empire_key(key);
        }

        // 3. In-world HUD contextual hotkeys:
        //    - `F` claims pending instanced boss loot (passes through to vanilla swap-offhand if none).
        if key == KeyCode::KeyF
            && let Some(drop) = self.guildmark.story.pending_boss_loot.first()
        {
            let drop_id = drop.drop_id;
            let pkt = StoryAndBossClientState::request_claim_boss_loot(drop_id);
            self.send_guildmark_story(&pkt);
            log::info!("Horizon: Guildmark story_input action=claim_boss_loot drop_id={drop_id}");
            return true;
        }

        //    - `F` also accepts an active Co-Op Party Follow-Coach offer when no boss loot is waiting.
        if key == KeyCode::KeyF
            && self.guildmark.living_world.coach.party_follow_offer.is_some()
        {
            let marks = self.guildmark.hud.guild_marks;
            if let Some(pkt) = self
                .guildmark
                .living_world
                .coach
                .accept_party_follow(marks)
            {
                self.send_guildmark_settlement(&pkt);
                log::info!("Horizon: Guildmark settlement_input action=follow_party_coach");
                return true;
            }
        }

        //    - D5 Ship Board / Disembark (`J`): disembark if aboard, else board nearest vessel within 48 blocks.
        if key == KeyCode::KeyJ {
            if let Some(ship_id) = self.guildmark.sea.boarded_ship_id {
                self.send_guildmark_sea(&SeaC2S::DisembarkShip { ship_id });
                log::info!("Horizon: Guildmark sea_input action=disembark ship={ship_id}");
                return true;
            }
            if let Some(ship_id) = self.guildmark_nearest_ship(48.0) {
                self.send_guildmark_sea(&SeaC2S::BoardShip {
                    ship_id,
                    preferred_seat: None,
                });
                log::info!("Horizon: Guildmark sea_input action=board ship={ship_id}");
                return true;
            }
        }

        //    - D5 Campfire Cook (`U`): cook a hearty trail meal at/near player position.
        if key == KeyCode::KeyU {
            let pos = self.guildmark_player_block_pos();
            let pkt = SeaAndSeasonClientState::build_cook_request(
                CookStation::Campfire,
                pos,
                vec![
                    ("minecraft:beef".to_owned(), 3),
                    ("minecraft:carrot".to_owned(), 2),
                    ("minecraft:potato".to_owned(), 1),
                    ("minecraft:wheat".to_owned(), 1),
                    ("minecraft:brown_mushroom".to_owned(), 1),
                ],
                0.92,
                0.90,
                0.90,
            );
            self.send_guildmark_sea(&pkt);
            log::info!("Horizon: Guildmark sea_input action=cook_campfire pos={pos:?}");
            return true;
        }

        //    - Ship Helm one-shot actions (`Space` = anchor toggle, `B` = ring ship bell) when at Helm.
        if self
            .guildmark
            .sea
            .active_helm_hud()
            .is_some_and(|h| h.local_seat == Some(CrewSeat::Helm))
        {
            match key {
                KeyCode::Space => {
                    self.guildmark_ui.pending_helm_anchor = true;
                    return true;
                }
                KeyCode::KeyB => {
                    self.guildmark_ui.pending_helm_bell = true;
                    return true;
                }
                _ => {}
            }
        }

        // 4. Fall through to Slice D1 action-combat keys (`V`/`AltLeft`, `R`, `X`, `C`, `G`).
        self.handle_guildmark_combat_key(key)
    }

    /// Handles mouse clicks when a Guildmark modal panel or dialogue plate is open.
    pub(super) fn guildmark_panel_mouse(&mut self, button: MouseButton, pressed: bool) -> bool {
        if !self.guildmark_any_modal_open() {
            return false;
        }
        if pressed && button == MouseButton::Left {
            let (cx, cy) = self.cursor;
            if let Some(action) = self.guildmark_ui.hit_at(cx, cy) {
                self.execute_guildmark_panel_action(action);
            }
        }
        true
    }

    /// Handles mouse-wheel zoom while the Watercolour Parchment World Map (`M`) is open.
    pub(super) fn guildmark_panel_wheel(&mut self, delta_y: f32) -> bool {
        if !self.guildmark.contracts.map_open {
            return false;
        }
        if delta_y > 0.0 {
            let _ = self.guildmark.contracts.zoom_in();
        } else if delta_y < 0.0 {
            let _ = self.guildmark.contracts.zoom_out();
        }
        true
    }

    // ── Modal Toggle Helpers ─────────────────────────────────────────────────────────────────────

    fn toggle_guildmark_world_map(&mut self) {
        let opening = !self.guildmark.contracts.map_open;
        if opening {
            self.guildmark_close_all_modals();
            if let Some(ref p) = self.player {
                self.guildmark
                    .contracts
                    .center_on(p.position.x, p.position.z);
            }
            let (pkt, sfx) = self.guildmark.contracts.toggle_map();
            self.send_guildmark_world_map(&pkt);
            self.send_guildmark_world_map(&WorldMapC2S::RequestFullSync);
            self.guildmark_play_ui_sfx(sfx);
            self.capture(false);
            log::info!(
                "Horizon: Guildmark ui_open panel=world_map tiles={} regions={} pins={}",
                self.guildmark.contracts.fog_tiles.len(),
                self.guildmark.contracts.discovered_regions.len(),
                self.guildmark.contracts.pins.len(),
            );
        } else {
            let (pkt, sfx) = self.guildmark.contracts.toggle_map();
            self.send_guildmark_world_map(&pkt);
            self.guildmark_play_ui_sfx(sfx);
            self.capture(true);
            log::info!("Horizon: Guildmark ui_close panel=world_map");
        }
    }

    fn toggle_guildmark_ledger(&mut self) {
        let opening =
            !(self.guildmark.contracts.ledger_open || self.guildmark.contracts.board_open);
        if opening {
            self.guildmark_close_all_modals();
            let sfx = self.guildmark.contracts.toggle_ledger();
            let [px, _, pz] = self.guildmark_player_block_pos();
            let board_id = self.guildmark.contracts.current_board_id.unwrap_or(1);
            self.send_guildmark_quest(&QuestC2S::RequestLedgerSync);
            self.send_guildmark_quest(&ContractsAndMapClientState::request_board(
                board_id, px, pz,
            ));
            self.guildmark_play_ui_sfx(sfx);
            self.capture(false);
            log::info!(
                "Horizon: Guildmark ui_open panel=ledger rank={:?} active={} offers={}",
                self.guildmark.contracts.rank_progress.rank,
                self.guildmark.contracts.active_contracts.len(),
                self.guildmark.contracts.board_offers.len(),
            );
        } else {
            self.guildmark.contracts.ledger_open = false;
            let sfx = self.guildmark.contracts.close_board();
            self.guildmark_play_ui_sfx(sfx);
            self.capture(true);
            log::info!("Horizon: Guildmark ui_close panel=ledger");
        }
    }

    fn toggle_guildmark_settlement_or_dialogue(&mut self) {
        if self.guildmark.living_world.dialogue.open {
            if let Some(pkt) = self.guildmark.living_world.dialogue.close_panel() {
                self.send_guildmark_dialogue(&pkt);
            }
            self.guildmark_play_ui_sfx("ui.close");
            self.capture(true);
            log::info!("Horizon: Guildmark ui_close panel=dialogue");
            return;
        }
        let opening = !self.guildmark_ui.settlement_open;
        if opening {
            self.guildmark_close_all_modals();
            self.guildmark_ui.settlement_open = true;
            let vid = self
                .guildmark
                .living_world
                .current_village
                .as_ref()
                .map_or(1, |v| v.village_id);
            self.send_guildmark_settlement(&SettlementC2S::RequestVillageSummary {
                village_id: vid,
            });
            self.send_guildmark_settlement(&SettlementC2S::RequestMarket { village_id: vid });
            self.send_guildmark_settlement(&SettlementC2S::RequestCoachStops { village_id: vid });
            self.guildmark_play_ui_sfx("ui.open");
            self.capture(false);
            log::info!(
                "Horizon: Guildmark ui_open panel=settlement village_id={} townsfolk={} quotes={} stops={}",
                vid,
                self.guildmark.living_world.nearby_townsfolk.len(),
                self.guildmark.living_world.market.quotes.len(),
                self.guildmark.living_world.coach.stops.len(),
            );
        } else {
            self.guildmark_ui.settlement_open = false;
            self.guildmark_play_ui_sfx("ui.close");
            self.capture(true);
            log::info!("Horizon: Guildmark ui_close panel=settlement");
        }
    }

    fn toggle_guildmark_empire(&mut self) {
        let opening = self.guildmark.empire.open_panel.is_none();
        if opening {
            self.guildmark_close_all_modals();
            self.guildmark.empire.toggle_panel(EmpirePanelTab::Overview);
            self.send_guildmark_empire(&EmpireC2S::RequestOverview { realm_id: None });
            self.guildmark_play_ui_sfx("ui.open");
            self.capture(false);
            log::info!(
                "Horizon: Guildmark ui_open panel=empire era={} mask=0x{:x} wonders={}",
                self.guildmark.empire.world_era,
                self.guildmark.empire.built_wonders_mask,
                self.guildmark.empire.wonders.len(),
            );
        } else {
            self.guildmark.empire.close_panel();
            self.guildmark_play_ui_sfx("ui.close");
            self.capture(true);
            log::info!("Horizon: Guildmark ui_close panel=empire");
        }
    }

    // ── Per-Panel Key Handlers ───────────────────────────────────────────────────────────────────

    fn handle_guildmark_map_key(&mut self, key: KeyCode) -> bool {
        match key {
            KeyCode::Escape => {
                self.toggle_guildmark_world_map();
            }
            KeyCode::Equal | KeyCode::NumpadAdd | KeyCode::PageUp => {
                if self.guildmark.contracts.zoom_in() {
                    self.guildmark_play_ui_sfx("ui.select");
                }
            }
            KeyCode::Minus | KeyCode::NumpadSubtract | KeyCode::PageDown => {
                if self.guildmark.contracts.zoom_out() {
                    self.guildmark_play_ui_sfx("ui.select");
                }
            }
            KeyCode::ArrowLeft | KeyCode::KeyA => self.guildmark.contracts.pan_map(32.0, 0.0),
            KeyCode::ArrowRight | KeyCode::KeyD => self.guildmark.contracts.pan_map(-32.0, 0.0),
            KeyCode::ArrowUp | KeyCode::KeyW => self.guildmark.contracts.pan_map(0.0, 32.0),
            KeyCode::ArrowDown | KeyCode::KeyS => self.guildmark.contracts.pan_map(0.0, -32.0),
            KeyCode::KeyP => self.execute_guildmark_panel_action(PanelAction::MapPlacePin),
            KeyCode::KeyC => self.execute_guildmark_panel_action(PanelAction::MapCenterPlayer),
            KeyCode::KeyG => self.execute_guildmark_panel_action(PanelAction::MapToggleLegend),
            _ => {}
        }
        true
    }

    fn handle_guildmark_ledger_key(&mut self, key: KeyCode) -> bool {
        match key {
            KeyCode::Escape => self.toggle_guildmark_ledger(),
            KeyCode::Tab | KeyCode::ArrowRight => {
                self.guildmark_ui.ledger_tab = self.guildmark_ui.ledger_tab.next();
                self.guildmark_play_ui_sfx("ui.page");
            }
            KeyCode::ArrowLeft => {
                self.guildmark_ui.ledger_tab = self.guildmark_ui.ledger_tab.prev();
                self.guildmark_play_ui_sfx("ui.page");
            }
            KeyCode::Digit1 => self.execute_guildmark_panel_action(PanelAction::AcceptOffer(0)),
            KeyCode::Digit2 => self.execute_guildmark_panel_action(PanelAction::AcceptOffer(1)),
            KeyCode::Digit3 => self.execute_guildmark_panel_action(PanelAction::AcceptOffer(2)),
            KeyCode::ArrowUp => self.cycle_selected_contract(false),
            KeyCode::ArrowDown => self.cycle_selected_contract(true),
            KeyCode::Enter => {
                if let Some(c) = self.guildmark_selected_or_ready_contract() {
                    let (bid, cid) = (c.board_id, c.contract_id);
                    self.execute_guildmark_panel_action(PanelAction::TurnInContract(bid, cid));
                }
            }
            KeyCode::KeyP => {
                if let Some(cid) = self.guildmark.contracts.selected_contract_id {
                    self.execute_guildmark_panel_action(PanelAction::TogglePinContract(cid));
                }
            }
            KeyCode::KeyR => self.execute_guildmark_panel_action(PanelAction::RefreshBoard),
            KeyCode::Backspace => {
                if let Some(cid) = self.guildmark.contracts.selected_contract_id {
                    let pkt = ContractsAndMapClientState::abandon_contract(cid);
                    self.send_guildmark_quest(&pkt);
                    log::info!("Horizon: Guildmark quest_input action=abandon id={cid}");
                }
            }
            KeyCode::KeyU => self.execute_guildmark_panel_action(PanelAction::OpenRelicCache),
            _ => {}
        }
        true
    }

    fn handle_guildmark_dialogue_key(&mut self, key: KeyCode) -> bool {
        match key {
            KeyCode::Escape => {
                if let Some(pkt) = self.guildmark.living_world.dialogue.close_panel() {
                    self.send_guildmark_dialogue(&pkt);
                }
                self.guildmark_play_ui_sfx("ui.close");
                self.capture(true);
                log::info!("Horizon: Guildmark ui_close panel=dialogue");
            }
            KeyCode::ArrowUp => {
                self.guildmark.living_world.dialogue.select_prev_choice();
                self.guildmark_play_ui_sfx("ui.select");
            }
            KeyCode::ArrowDown => {
                self.guildmark.living_world.dialogue.select_next_choice();
                self.guildmark_play_ui_sfx("ui.select");
            }
            KeyCode::Enter => {
                let idx = self.guildmark.living_world.dialogue.selected_choice_idx;
                self.execute_guildmark_panel_action(PanelAction::PickDialogueChoice(idx));
            }
            KeyCode::Digit1 => {
                self.execute_guildmark_panel_action(PanelAction::PickDialogueChoice(0));
            }
            KeyCode::Digit2 => {
                self.execute_guildmark_panel_action(PanelAction::PickDialogueChoice(1));
            }
            KeyCode::Digit3 => {
                self.execute_guildmark_panel_action(PanelAction::PickDialogueChoice(2));
            }
            KeyCode::Digit4 => {
                self.execute_guildmark_panel_action(PanelAction::PickDialogueChoice(3));
            }
            _ => {}
        }
        true
    }

    fn handle_guildmark_settlement_key(&mut self, key: KeyCode) -> bool {
        match key {
            KeyCode::Escape => self.toggle_guildmark_settlement_or_dialogue(),
            KeyCode::Tab | KeyCode::ArrowRight => {
                self.guildmark_ui.settlement_tab = self.guildmark_ui.settlement_tab.next();
                self.guildmark_play_ui_sfx("ui.page");
            }
            KeyCode::ArrowLeft => {
                self.guildmark_ui.settlement_tab = self.guildmark_ui.settlement_tab.prev();
                self.guildmark_play_ui_sfx("ui.page");
            }
            KeyCode::ArrowUp => match self.guildmark_ui.settlement_tab {
                SettlementTab::Market => {
                    let len = self.guildmark.living_world.market.quotes.len();
                    if len > 0 {
                        let cur = self.guildmark.living_world.market.selected_good_idx;
                        self.guildmark.living_world.market.selected_good_idx =
                            (cur + len - 1) % len;
                    }
                }
                SettlementTab::Coach => {
                    let len = self.guildmark.living_world.coach.stops.len();
                    if len > 0 {
                        let cur = self.guildmark.living_world.coach.selected_stop_idx;
                        self.guildmark.living_world.coach.selected_stop_idx = (cur + len - 1) % len;
                    }
                }
                _ => {}
            },
            KeyCode::ArrowDown => match self.guildmark_ui.settlement_tab {
                SettlementTab::Market => {
                    let len = self.guildmark.living_world.market.quotes.len();
                    if len > 0 {
                        self.guildmark.living_world.market.selected_good_idx =
                            (self.guildmark.living_world.market.selected_good_idx + 1) % len;
                    }
                }
                SettlementTab::Coach => self.guildmark.living_world.coach.select_next(),
                _ => {}
            },
            KeyCode::Digit1 | KeyCode::Digit2 | KeyCode::Digit3 | KeyCode::Digit4 => {
                let idx = match key {
                    KeyCode::Digit1 => 0,
                    KeyCode::Digit2 => 1,
                    KeyCode::Digit3 => 2,
                    _ => 3,
                };
                match self.guildmark_ui.settlement_tab {
                    SettlementTab::Village => {
                        if let Some(npc) = self.guildmark.living_world.nearby_townsfolk.get(idx) {
                            let vid = self
                                .guildmark
                                .living_world
                                .current_village
                                .as_ref()
                                .map_or(1, |v| v.village_id);
                            self.execute_guildmark_panel_action(PanelAction::TalkTownsperson(
                                npc.entity_id,
                                vid,
                            ));
                        }
                    }
                    SettlementTab::Market => {
                        if idx == 0 {
                            self.execute_guildmark_panel_action(PanelAction::MarketBuy);
                        } else if idx == 1 {
                            self.execute_guildmark_panel_action(PanelAction::MarketSell);
                        }
                    }
                    SettlementTab::Coach => {
                        self.execute_guildmark_panel_action(PanelAction::RideCoachStop(idx));
                    }
                    SettlementTab::Homestead => {
                        if idx == 0 {
                            self.execute_guildmark_panel_action(PanelAction::ClaimHomestead);
                        } else if idx == 1 {
                            self.execute_guildmark_panel_action(PanelAction::UpgradeHomestead);
                        }
                    }
                }
            }
            KeyCode::KeyB => self.execute_guildmark_panel_action(PanelAction::MarketBuy),
            KeyCode::KeyS => self.execute_guildmark_panel_action(PanelAction::MarketSell),
            KeyCode::Equal | KeyCode::NumpadAdd => {
                let next = self.guildmark.living_world.market.lot_quantity + 1;
                self.guildmark.living_world.market.set_lot_quantity(next);
            }
            KeyCode::Minus | KeyCode::NumpadSubtract => {
                let next = self
                    .guildmark
                    .living_world
                    .market
                    .lot_quantity
                    .saturating_sub(1);
                self.guildmark.living_world.market.set_lot_quantity(next);
            }
            KeyCode::Enter => match self.guildmark_ui.settlement_tab {
                SettlementTab::Coach => {
                    let idx = self.guildmark.living_world.coach.selected_stop_idx;
                    self.execute_guildmark_panel_action(PanelAction::RideCoachStop(idx));
                }
                SettlementTab::Market => {
                    self.execute_guildmark_panel_action(PanelAction::MarketBuy);
                }
                SettlementTab::Village => {
                    if let Some(npc) = self.guildmark.living_world.nearby_townsfolk.first() {
                        let vid = self
                            .guildmark
                            .living_world
                            .current_village
                            .as_ref()
                            .map_or(1, |v| v.village_id);
                        self.execute_guildmark_panel_action(PanelAction::TalkTownsperson(
                            npc.entity_id,
                            vid,
                        ));
                    }
                }
                SettlementTab::Homestead => {
                    self.execute_guildmark_panel_action(PanelAction::UpgradeHomestead);
                }
            },
            KeyCode::KeyF => self.execute_guildmark_panel_action(PanelAction::FollowPartyCoach),
            KeyCode::KeyC => self.execute_guildmark_panel_action(PanelAction::ClaimHomestead),
            KeyCode::KeyU => self.execute_guildmark_panel_action(PanelAction::UpgradeHomestead),
            _ => {}
        }
        true
    }

    fn handle_guildmark_empire_key(&mut self, key: KeyCode) -> bool {
        let Some(cur_tab) = self.guildmark.empire.open_panel else {
            return false;
        };
        let cur_idx = EMPIRE_TABS
            .iter()
            .position(|&t| t == cur_tab)
            .unwrap_or(0);
        match key {
            KeyCode::Escape => self.toggle_guildmark_empire(),
            KeyCode::Tab | KeyCode::ArrowRight => {
                let next = EMPIRE_TABS[(cur_idx + 1) % EMPIRE_TABS.len()];
                self.guildmark.empire.open_panel = Some(next);
                self.guildmark_play_ui_sfx("ui.page");
            }
            KeyCode::ArrowLeft => {
                let prev = EMPIRE_TABS[(cur_idx + EMPIRE_TABS.len() - 1) % EMPIRE_TABS.len()];
                self.guildmark.empire.open_panel = Some(prev);
                self.guildmark_play_ui_sfx("ui.page");
            }
            KeyCode::ArrowUp => {
                let len = self.guildmark.empire.wonders.len();
                if len > 0 {
                    self.guildmark_ui.selected_wonder_idx =
                        (self.guildmark_ui.selected_wonder_idx + len - 1) % len;
                }
            }
            KeyCode::ArrowDown => {
                let len = self.guildmark.empire.wonders.len();
                if len > 0 {
                    self.guildmark_ui.selected_wonder_idx =
                        (self.guildmark_ui.selected_wonder_idx + 1) % len;
                }
            }
            KeyCode::KeyF => self.execute_guildmark_panel_action(PanelAction::FoundRealm),
            KeyCode::KeyA => self.execute_guildmark_panel_action(PanelAction::AdvanceEra),
            KeyCode::KeyV => self.execute_guildmark_panel_action(PanelAction::AnnexVassal),
            KeyCode::KeyN => self.execute_guildmark_panel_action(PanelAction::CommissionWonder),
            KeyCode::KeyR => {
                self.execute_guildmark_panel_action(PanelAction::RaiseRegiment(
                    RegimentKind::Infantry,
                ));
            }
            KeyCode::KeyC | KeyCode::Enter => match cur_tab {
                EmpirePanelTab::WorldWonders => {
                    if let Some(w) = self
                        .guildmark
                        .empire
                        .wonders
                        .get(self.guildmark_ui.selected_wonder_idx)
                        .or_else(|| self.guildmark.empire.wonders.first())
                    {
                        let wid = w.wonder_id;
                        self.execute_guildmark_panel_action(PanelAction::ContributeWonder(wid));
                    } else {
                        self.execute_guildmark_panel_action(PanelAction::CommissionWonder);
                    }
                }
                EmpirePanelTab::WarFronts => {
                    if let Some(w) = self.guildmark.empire.primary_active_war() {
                        let wid = w.war_id;
                        self.execute_guildmark_panel_action(PanelAction::LaunchBattle(wid, true));
                    }
                }
                EmpirePanelTab::Overview => {
                    if self.guildmark.empire.realm.is_none() {
                        self.execute_guildmark_panel_action(PanelAction::FoundRealm);
                    } else {
                        self.execute_guildmark_panel_action(PanelAction::AdvanceEra);
                    }
                }
                _ => {}
            },
            KeyCode::Digit1 | KeyCode::Digit2 | KeyCode::Digit3 | KeyCode::Digit4 => {
                let idx = match key {
                    KeyCode::Digit1 => 0,
                    KeyCode::Digit2 => 1,
                    KeyCode::Digit3 => 2,
                    _ => 3,
                };
                match cur_tab {
                    EmpirePanelTab::Overview => {
                        const EDICTS: [CivicEdict; 4] = [
                            CivicEdict::OpenMarkets,
                            CivicEdict::NightWatch,
                            CivicEdict::WardLighting,
                            CivicEdict::WonderCorvee,
                        ];
                        self.execute_guildmark_panel_action(PanelAction::ToggleEdict(EDICTS[idx]));
                    }
                    EmpirePanelTab::DynastyAndCouncil => {
                        const DECREES: [(CouncilOffice, CouncilDecreeKind); 4] = [
                            (CouncilOffice::Steward, CouncilDecreeKind::ProsperityCharter),
                            (CouncilOffice::Marshal, CouncilDecreeKind::MartialMuster),
                            (CouncilOffice::Treasurer, CouncilDecreeKind::ImperialAudit),
                            (CouncilOffice::ChiefEngineer, CouncilDecreeKind::GrandMasonry),
                        ];
                        let (off, dec) = DECREES[idx];
                        self.execute_guildmark_panel_action(PanelAction::EnactDecree(off, dec));
                    }
                    EmpirePanelTab::WarFronts => {
                        const RIVALS: [RivalPower; 4] = [
                            RivalPower::IronHounds,
                            RivalPower::ScarletLedger,
                            RivalPower::GildedStag,
                            RivalPower::AshenCrows,
                        ];
                        self.execute_guildmark_panel_action(PanelAction::DeclareWar(RIVALS[idx]));
                    }
                    EmpirePanelTab::WorldWonders => {
                        if let Some(w) = self.guildmark.empire.wonders.get(idx) {
                            let wid = w.wonder_id;
                            self.guildmark_ui.selected_wonder_idx = idx;
                            self.execute_guildmark_panel_action(PanelAction::ContributeWonder(wid));
                        }
                    }
                    EmpirePanelTab::VassalsAndTreasury => {
                        if idx == 0 {
                            self.execute_guildmark_panel_action(PanelAction::AnnexVassal);
                        }
                    }
                }
            }
            _ => {}
        }
        true
    }

    fn cycle_selected_contract(&mut self, forward: bool) {
        let list = &self.guildmark.contracts.active_contracts;
        if list.is_empty() {
            return;
        }
        let cur = self
            .guildmark
            .contracts
            .selected_contract_id
            .and_then(|id| list.iter().position(|c| c.contract_id == id))
            .unwrap_or(0);
        let next = if forward {
            (cur + 1) % list.len()
        } else {
            (cur + list.len() - 1) % list.len()
        };
        self.guildmark.contracts.selected_contract_id = Some(list[next].contract_id);
        self.guildmark_play_ui_sfx("ui.select");
    }

    fn guildmark_selected_or_ready_contract(
        &self,
    ) -> Option<&guildmark_protocol::d2_contracts::ActiveContractSummary> {
        self.guildmark
            .contracts
            .selected_contract_id
            .and_then(|id| {
                self.guildmark
                    .contracts
                    .active_contracts
                    .iter()
                    .find(|c| c.contract_id == id)
            })
            .or_else(|| {
                self.guildmark
                    .contracts
                    .active_contracts
                    .iter()
                    .find(|c| c.status == ContractStatus::ReadyToTurnIn)
            })
            .or_else(|| self.guildmark.contracts.active_contracts.first())
    }

    #[allow(clippy::too_many_lines)]
    fn execute_guildmark_panel_action(&mut self, action: PanelAction) {
        match action {
            PanelAction::CloseModal => {
                self.guildmark_close_all_modals();
                self.guildmark_play_ui_sfx("ui.close");
                self.capture(true);
            }
            PanelAction::MapZoomIn => {
                let _ = self.guildmark.contracts.zoom_in();
                self.guildmark_play_ui_sfx("ui.select");
            }
            PanelAction::MapZoomOut => {
                let _ = self.guildmark.contracts.zoom_out();
                self.guildmark_play_ui_sfx("ui.select");
            }
            PanelAction::MapCenterPlayer => {
                if let Some(ref p) = self.player {
                    self.guildmark
                        .contracts
                        .center_on(p.position.x, p.position.z);
                }
                self.guildmark_play_ui_sfx("ui.select");
            }
            PanelAction::MapToggleLegend => {
                let sfx = self.guildmark.contracts.toggle_legend();
                self.guildmark_play_ui_sfx(sfx);
            }
            PanelAction::MapPlacePin => {
                self.guildmark_ui.custom_pin_seq =
                    self.guildmark_ui.custom_pin_seq.wrapping_add(1);
                let x = self.guildmark.contracts.map_center_x.round() as i32;
                let z = self.guildmark.contracts.map_center_z.round() as i32;
                let label = format!("Waypoint #{}", self.guildmark_ui.custom_pin_seq);
                let pkt = ContractsAndMapClientState::place_custom_pin(
                    x,
                    z,
                    self.guildmark_ui.custom_pin_seq as usize,
                    label,
                    true,
                );
                self.send_guildmark_world_map(&pkt);
                self.guildmark_play_ui_sfx("ui.select");
                log::info!("Horizon: Guildmark world_map_input action=place_pin pos=({x},{z})");
            }
            PanelAction::LedgerTab(tab) => {
                self.guildmark_ui.ledger_tab = tab;
                self.guildmark_play_ui_sfx("ui.page");
            }
            PanelAction::AcceptOffer(idx) => {
                if let Some(offer) = self.guildmark.contracts.board_offers.get(idx) {
                    let (bid, oid) = (offer.board_id, offer.offer_id);
                    let pkt = ContractsAndMapClientState::accept_offer(bid, oid, true);
                    self.send_guildmark_quest(&pkt);
                    self.guildmark_play_ui_sfx("ui.select");
                    log::info!(
                        "Horizon: Guildmark quest_input action=accept board={bid} offer={oid} shared=true"
                    );
                }
            }
            PanelAction::SelectContract(cid) => {
                self.guildmark.contracts.selected_contract_id = Some(cid);
                self.guildmark_play_ui_sfx("ui.select");
            }
            PanelAction::TurnInContract(bid, cid) => {
                let pkt = ContractsAndMapClientState::turn_in_contract(bid, cid);
                self.send_guildmark_quest(&pkt);
                self.guildmark_play_ui_sfx("ui.select");
                log::info!("Horizon: Guildmark quest_input action=turn_in board={bid} id={cid}");
            }
            PanelAction::TogglePinContract(cid) => {
                if let Some(pkt) = self.guildmark.contracts.toggle_pin_contract(cid) {
                    self.send_guildmark_quest(&pkt);
                    self.guildmark_play_ui_sfx("ui.select");
                }
            }
            PanelAction::RefreshBoard => {
                let [px, _, pz] = self.guildmark_player_block_pos();
                let bid = self.guildmark.contracts.current_board_id.unwrap_or(1);
                let pkt = ContractsAndMapClientState::request_board(bid, px, pz);
                self.send_guildmark_quest(&pkt);
                self.guildmark_play_ui_sfx("ui.page");
            }
            PanelAction::OpenRelicCache => {
                let pkt = ContractsAndMapClientState::open_relic_cache(RelicRarity::Uncommon);
                self.send_guildmark_quest(&pkt);
                log::info!("Horizon: Guildmark quest_input action=open_relic_cache");
            }
            PanelAction::PickDialogueChoice(idx) => {
                if idx < self.guildmark.living_world.dialogue.choices.len() {
                    self.guildmark.living_world.dialogue.selected_choice_idx = idx;
                    let choice_id = self.guildmark.living_world.dialogue.choices[idx].id.clone();
                    let voting = self.guildmark.living_world.dialogue.party_vote_active;
                    if let Some(pkt) = self
                        .guildmark
                        .living_world
                        .dialogue
                        .confirm_selected_choice()
                    {
                        self.send_guildmark_dialogue(&pkt);
                        self.guildmark_play_ui_sfx("ui.select");
                        log::info!(
                            "Horizon: Guildmark dialogue_input action={} choice=\"{choice_id}\"",
                            if voting { "vote" } else { "pick" },
                        );
                    }
                }
            }
            PanelAction::SettlementTab(tab) => {
                self.guildmark_ui.settlement_tab = tab;
                self.guildmark_play_ui_sfx("ui.page");
            }
            PanelAction::TalkTownsperson(entity_id, village_id) => {
                self.guildmark_ui.settlement_open = false;
                self.send_guildmark_dialogue(&DialogueC2S::Open {
                    entity_id,
                    village_id,
                });
                self.guildmark_play_ui_sfx("ui.select");
                log::info!(
                    "Horizon: Guildmark dialogue_input action=open entity={entity_id} village={village_id}"
                );
            }
            PanelAction::SelectMarketGood(idx) => {
                if idx < self.guildmark.living_world.market.quotes.len() {
                    self.guildmark.living_world.market.selected_good_idx = idx;
                    self.guildmark_play_ui_sfx("ui.select");
                }
            }
            PanelAction::MarketBuy => {
                self.guildmark.living_world.market.open = true;
                if let Some(pkt) = self.guildmark.living_world.market.request_buy_selected() {
                    self.send_guildmark_settlement(&pkt);
                    self.guildmark_play_ui_sfx("ui.select");
                    log::info!("Horizon: Guildmark settlement_input action=trade_buy");
                }
            }
            PanelAction::MarketSell => {
                self.guildmark.living_world.market.open = true;
                if let Some(pkt) = self.guildmark.living_world.market.request_sell_selected() {
                    self.send_guildmark_settlement(&pkt);
                    self.guildmark_play_ui_sfx("ui.select");
                    log::info!("Horizon: Guildmark settlement_input action=trade_sell");
                }
            }
            PanelAction::RideCoachStop(idx) => {
                self.guildmark.living_world.coach.open = true;
                if idx < self.guildmark.living_world.coach.stops.len() {
                    self.guildmark.living_world.coach.selected_stop_idx = idx;
                    let marks = self.guildmark.hud.guild_marks;
                    if let Some(pkt) = self
                        .guildmark
                        .living_world
                        .coach
                        .request_ride_selected(marks)
                    {
                        self.send_guildmark_settlement(&pkt);
                        self.guildmark_play_ui_sfx("ui.select");
                        log::info!(
                            "Horizon: Guildmark settlement_input action=ride_coach idx={idx}"
                        );
                    }
                }
            }
            PanelAction::FollowPartyCoach => {
                let marks = self.guildmark.hud.guild_marks;
                if let Some(pkt) = self
                    .guildmark
                    .living_world
                    .coach
                    .accept_party_follow(marks)
                {
                    self.send_guildmark_settlement(&pkt);
                    log::info!("Horizon: Guildmark settlement_input action=follow_party_coach");
                }
            }
            PanelAction::ClaimHomestead => {
                let [x, y, z] = self.guildmark_player_block_pos();
                let vid = self
                    .guildmark
                    .living_world
                    .current_village
                    .as_ref()
                    .map(|v| v.village_id);
                let pkt = HomesteadStatusUi::request_claim(vid, x, y, z, 0);
                self.send_guildmark_settlement(&pkt);
                log::info!("Horizon: Guildmark settlement_input action=claim_homestead");
            }
            PanelAction::UpgradeHomestead => {
                if let Some(pkt) = self.guildmark.living_world.homesteads.request_next_upgrade() {
                    self.send_guildmark_settlement(&pkt);
                    log::info!("Horizon: Guildmark settlement_input action=upgrade_homestead");
                }
            }
            PanelAction::EmpireTab(tab) => {
                self.guildmark.empire.open_panel = Some(tab);
                self.guildmark_play_ui_sfx("ui.page");
            }
            PanelAction::FoundRealm => {
                let pos = self.guildmark_player_block_pos();
                let pkt = EmpireClientState::request_found_realm(
                    "Sovereign Reach",
                    CharterPath::Agrarian,
                    pos,
                );
                self.send_guildmark_empire(&pkt);
                log::info!("Horizon: Guildmark empire_input action=found_realm pos={pos:?}");
            }
            PanelAction::AdvanceEra => {
                if let Some(pkt) = self.guildmark.empire.request_advance_era() {
                    self.send_guildmark_empire(&pkt);
                    log::info!("Horizon: Guildmark empire_input action=advance_era");
                }
            }
            PanelAction::ToggleEdict(edict) => {
                if let Some(pkt) = self.guildmark.empire.request_toggle_edict(edict) {
                    self.send_guildmark_empire(&pkt);
                    log::info!("Horizon: Guildmark empire_input action=toggle_edict edict={edict:?}");
                }
            }
            PanelAction::AnnexVassal => {
                let pos = self.guildmark_player_block_pos();
                let name = self
                    .guildmark
                    .living_world
                    .current_village
                    .as_ref()
                    .map_or("Border Hamlet", |v| v.name.as_str());
                if let Some(pkt) =
                    self.guildmark
                        .empire
                        .request_annex_vassal(name, FealtyTier::Vassal, pos)
                {
                    self.send_guildmark_empire(&pkt);
                    log::info!("Horizon: Guildmark empire_input action=annex_vassal name=\"{name}\"");
                }
            }
            PanelAction::EnactDecree(office, decree) => {
                if let Some(realm) = self.guildmark.empire.realm.as_ref() {
                    let pkt = EmpireC2S::EnactCouncilDecree {
                        realm_id: realm.realm_id,
                        office,
                        decree,
                    };
                    self.send_guildmark_empire(&pkt);
                    log::info!(
                        "Horizon: Guildmark empire_input action=enact_decree office={office:?} decree={decree:?}"
                    );
                }
            }
            PanelAction::DeclareWar(rival) => {
                if let Some(pkt) = self.guildmark.empire.request_declare_war(rival) {
                    self.send_guildmark_empire(&pkt);
                    log::info!("Horizon: Guildmark empire_input action=declare_war rival={rival:?}");
                }
            }
            PanelAction::RaiseRegiment(kind) => {
                if let Some(pkt) = self.guildmark.empire.request_raise_regiment(kind) {
                    self.send_guildmark_empire(&pkt);
                    log::info!("Horizon: Guildmark empire_input action=raise_regiment kind={kind:?}");
                }
            }
            PanelAction::LaunchBattle(war_id, grand_siege) => {
                self.send_guildmark_empire(&EmpireC2S::LaunchBattleOrSiege {
                    war_id,
                    grand_siege,
                });
                log::info!(
                    "Horizon: Guildmark empire_input action=battle war={war_id} siege={grand_siege}"
                );
            }
            PanelAction::CommissionWonder => {
                let pos = self.guildmark_player_block_pos();
                let next_bit = self.guildmark.empire.wonders.len() as u8;
                if let Some(pkt) = self.guildmark.empire.request_commission_wonder(
                    WonderKind::SovereignBeaconSpire,
                    "Sovereign Spire of Dawn",
                    next_bit,
                    pos,
                ) {
                    self.send_guildmark_empire(&pkt);
                    log::info!(
                        "Horizon: Guildmark empire_input action=commission_wonder bit={next_bit}"
                    );
                }
            }
            PanelAction::ContributeWonder(wonder_id) => {
                let pkt = EmpireClientState::request_contribute_wonder(wonder_id, 250, 200);
                self.send_guildmark_empire(&pkt);
                log::info!(
                    "Horizon: Guildmark empire_input action=contribute_wonder id={wonder_id}"
                );
            }
            PanelAction::SelectWonder(idx) => {
                self.guildmark_ui.selected_wonder_idx = idx;
                self.guildmark_play_ui_sfx("ui.select");
            }
        }
    }

    // ── Slice D5: 20 Hz Ship Helm Control Forwarding ─────────────────────────────────────────────

    pub(super) fn tick_guildmark_ship_helm(&mut self, dt: f32) {
        if self.screen != Screen::Playing || self.guildmark_any_modal_open() {
            return;
        }
        let Some(helm) = self.guildmark.sea.active_helm_hud() else {
            self.guildmark_ui.helm_accum_secs = 0.0;
            self.guildmark_ui.last_helm_input = (0, 0);
            self.guildmark_ui.pending_helm_anchor = false;
            self.guildmark_ui.pending_helm_bell = false;
            return;
        };
        if helm.local_seat != Some(CrewSeat::Helm) {
            return;
        }

        self.guildmark_ui.helm_accum_secs += dt;
        let anchor = std::mem::take(&mut self.guildmark_ui.pending_helm_anchor);
        let bell = std::mem::take(&mut self.guildmark_ui.pending_helm_bell);
        if self.guildmark_ui.helm_accum_secs < 0.05 && !anchor && !bell {
            return;
        }
        self.guildmark_ui.helm_accum_secs = (self.guildmark_ui.helm_accum_secs - 0.05).max(0.0);

        let sail_delta = i8::from(self.keys.raw(&KeyCode::KeyW))
            - i8::from(self.keys.raw(&KeyCode::KeyS));
        let rudder_input = i8::from(self.keys.raw(&KeyCode::KeyD))
            - i8::from(self.keys.raw(&KeyCode::KeyA));

        let changed = (sail_delta, rudder_input) != self.guildmark_ui.last_helm_input;
        let active = sail_delta != 0 || rudder_input != 0 || anchor || bell;
        if !active && !changed {
            return;
        }
        self.guildmark_ui.last_helm_input = (sail_delta, rudder_input);

        if let Some(pkt) = self.guildmark.sea.predict_helm_input(
            helm.ship_id,
            sail_delta,
            rudder_input,
            anchor,
            bell,
        ) {
            self.send_guildmark_sea(&pkt);
            if changed || anchor || bell {
                log::info!(
                    "Horizon: Guildmark sea_input ship={} sail={sail_delta} rudder={rudder_input} anchor={anchor} bell={bell}",
                    helm.ship_id,
                );
            }
        }
    }

    // ── Master HUD & Foreground Modal Panel Render Entry Points ──────────────────────────────────

    /// Always-on Slices D2–D6 HUD strips (drawn during the HUD pass before vanilla chat/toasts).
    pub(super) fn draw_guildmark_d2_d6_hud(&self, batch: &mut HudBatch, atlas: &HudAtlas) {
        let full_modal = self.guildmark.contracts.map_open
            || self.guildmark.contracts.ledger_open
            || self.guildmark.contracts.board_open
            || self.guildmark_ui.settlement_open
            || self.guildmark.empire.open_panel.is_some();

        if !full_modal {
            self.draw_left_column_status_badges(batch, atlas);
            self.draw_top_center_boss_and_war(batch, atlas);
            self.draw_top_right_contract_tracker_and_loot(batch, atlas);
            self.draw_center_story_festival_and_toasts(batch, atlas);
            if !self.guildmark.living_world.dialogue.open {
                self.draw_bottom_ship_helm_hud(batch, atlas);
            }
        }
    }

    /// Foreground interactive Guildmark panels & voiced NPC dialogue (drawn AFTER vanilla chat
    /// and toasts so modals are 100% crisp and unobstructed).
    pub(super) fn draw_guildmark_d2_d6_modals(&self, batch: &mut HudBatch, atlas: &HudAtlas) {
        self.guildmark_ui.clear_hits();

        if self.guildmark.living_world.dialogue.open {
            self.draw_dialogue_plate(batch, atlas);
        } else if self.guildmark.contracts.map_open {
            self.draw_world_map_panel(batch, atlas);
        } else if self.guildmark.contracts.ledger_open || self.guildmark.contracts.board_open {
            self.draw_ledger_panel(batch, atlas);
        } else if self.guildmark_ui.settlement_open {
            self.draw_settlement_panel(batch, atlas);
        } else if let Some(tab) = self.guildmark.empire.open_panel {
            self.draw_empire_panel(batch, atlas, tab);
        }
    }

    // ── Left Column Badges (Season, Meal Buff, Companion/Party/Story, Abyss) ─────────────────────

    fn draw_left_column_status_badges(&self, batch: &mut HudBatch, atlas: &HudAtlas) {
        let x = 6.0f32;
        let w = 122.0f32;
        let mut y = if self.guildmark.combat.active_purse.is_some() {
            75.0f32
        } else {
            59.0f32
        };

        // D5: World Season badge (compact dark-iron pill with seasonal colour pip).
        let season = self.guildmark.sea.season_hud();
        let sh = 12.0f32;
        draw_frame(batch, atlas, x, y, w, sh, rgb_a(season.accent_rgb, 210));
        batch.fill(
            atlas,
            x + 3.0,
            y + 3.0,
            5.0,
            6.0,
            rgb_a(season.accent_rgb, 250),
        );
        let s_txt = format!(
            "{} · D{}/{} Y{}",
            season.season_title, season.day_in_season, season.season_length_days, season.year
        );
        draw_fitted_text(
            batch,
            atlas,
            &s_txt,
            x + 11.0,
            y + 2.5,
            w - 14.0,
            0.74,
            INK_IVORY,
        );
        y += sh + 3.0;

        // D5: Active Campfire Meal Buff or Winter Chill warning.
        if let Some(meal) = self.guildmark.sea.active_meal_hud() {
            let mh = 15.0f32;
            draw_frame(batch, atlas, x, y, w, mh, rgb_a(meal.accent_rgb, 220));
            let mins = (meal.remaining_secs / 60.0).floor() as u32;
            let secs = (meal.remaining_secs % 60.0).floor() as u32;
            let label = format!("{} ({mins}:{secs:02})", meal.dish_name);
            draw_fitted_text(
                batch,
                atlas,
                &label,
                x + 4.0,
                y + 2.0,
                w - 8.0,
                0.72,
                INK_IVORY,
            );
            draw_bar_row(
                batch,
                atlas,
                x + 4.0,
                y + 10.0,
                w - 8.0,
                2.5,
                meal.remaining_frac,
                meal.remaining_frac,
                rgb_a(meal.accent_rgb, 230),
                rgb_a(meal.accent_rgb, 255),
            );
            y += mh + 3.0;
        } else if self.guildmark.sea.winter_chilled {
            let mh = 12.0f32;
            draw_frame(batch, atlas, x, y, w, mh, rgba(138, 192, 232, 230));
            draw_fitted_text(
                batch,
                atlas,
                "WINTER CHILL — Eat Warmth",
                x + 4.0,
                y + 2.5,
                w - 8.0,
                0.70,
                rgba(196, 232, 255, 250),
            );
            y += mh + 3.0;
        }

        // D4: Compact Companion / Party / Faction / Hollow Crown status strip.
        let story = &self.guildmark.story;
        let has_party = story.party.as_ref().is_some_and(|p| p.members.len() > 1);
        let has_comp = story.active_companion_summary().is_some();
        let has_hc = story.hollow_crown.shards_found > 0
            || story.hollow_crown.chapter
                != guildmark_protocol::d4_story::HollowCrownChapter::NotStarted;
        let has_fac = !story.factions.is_empty();
        if has_party || has_comp || has_hc || has_fac {
            let mut parts: Vec<String> = Vec::new();
            if let Some(comp) = story.active_companion_summary() {
                parts.push(format!(
                    "{} ({})",
                    comp.kind.display_name(),
                    comp.order.id_str()
                ));
            }
            if let Some(ref p) = story.party
                && p.members.len() > 1
            {
                parts.push(format!("Party {}", p.members.len()));
            }
            if has_hc {
                parts.push(format!(
                    "Crown {}/{}",
                    story.hollow_crown.shards_found, story.hollow_crown.total_shards
                ));
            } else if let Some(f) = story.factions.first() {
                parts.push(format!("{} R{}", f.faction.display_name(), f.rank));
            }
            let sh = 12.0f32;
            draw_frame(batch, atlas, x, y, w, sh, GOLD_BORDER);
            draw_fitted_text(
                batch,
                atlas,
                &parts.join(" · "),
                x + 4.0,
                y + 2.5,
                w - 8.0,
                0.70,
                INK_IVORY,
            );
            y += sh + 3.0;
        }

        // D3: Homestead status badge when owned (compact, non-intrusive).
        if let Some(home) = self.guildmark.living_world.homesteads.active_homestead() {
            let hh = 12.0f32;
            draw_frame(batch, atlas, x, y, w, hh, rgba(164, 134, 88, 200));
            let htxt = format!("Homestead: {}", home.tier.display_name());
            draw_fitted_text(
                batch,
                atlas,
                &htxt,
                x + 4.0,
                y + 2.5,
                w - 8.0,
                0.70,
                INK_MUTED,
            );
            y += hh + 3.0;
        }

        // D5: Deep Abyss Depth & Aether-Strain Meter (only when inside Abyss or strained).
        let abyss = self.guildmark.sea.abyss_hud();
        if abyss.current_layer > 0
            || abyss.aether_strain_frac > 0.02
            || abyss.rift_storm_active
            || abyss.warden_active
        {
            let ah = 21.0f32;
            draw_frame(
                batch,
                atlas,
                x,
                y,
                w,
                ah,
                rgb_a(abyss.aether_accent_rgb, 235),
            );
            let top_lbl = if abyss.rift_storm_active {
                format!("RIFT STORM · L{}", abyss.current_layer)
            } else {
                format!(
                    "Abyss L{} · {}",
                    abyss.current_layer, abyss.aether_tier_label
                )
            };
            draw_fitted_text(
                batch,
                atlas,
                &top_lbl,
                x + 4.0,
                y + 2.0,
                w - 8.0,
                0.70,
                INK_IVORY,
            );
            draw_bar_row(
                batch,
                atlas,
                x + 4.0,
                y + 11.0,
                w - 8.0,
                3.5,
                abyss.aether_strain_frac.max(abyss.corruption_frac),
                abyss.aether_strain_frac.max(abyss.corruption_frac),
                rgb_a(abyss.aether_accent_rgb, 220),
                rgb_a(abyss.aether_accent_rgb, 255),
            );
            let _ = y;
        }
    }

    // ── Top-Center: D4 Field Boss Bar + D3 Siege / D6 Active War Front Banner ────────────────────

    fn draw_top_center_boss_and_war(&self, batch: &mut HudBatch, atlas: &HudAtlas) {
        let mut y = 6.0f32;
        let max_w = (batch.width - 278.0).clamp(142.0, 228.0);

        if let Some(ref boss) = self.guildmark.story.active_boss {
            let h = if boss.telegraph_warning().is_some() {
                37.0f32
            } else {
                29.0f32
            };
            let x = (batch.width - max_w) * 0.5;
            draw_frame(
                batch,
                atlas,
                x,
                y,
                max_w,
                h,
                rgb_a(boss.frame_border_rgb, 245),
            );
            batch.fill(atlas, x + 3.0, y + 1.0, max_w - 6.0, 1.0, GOLD_SOFT);

            // Boss title + Phase badge + Co-Op scaling badge
            let phase_txt = format!("P{}/{}", boss.phase, boss.max_phases);
            let right_badge = boss
                .coop_badge()
                .map_or(phase_txt.clone(), |c| format!("{phase_txt} · {c}"));
            let rw = HudBatch::text_width(atlas, &right_badge) * 0.68;
            draw_scaled_text(
                batch,
                atlas,
                &right_badge,
                x + max_w - rw - 5.0,
                y + 3.0,
                0.68,
                GOLD_BRIGHT,
            );
            draw_fitted_text(
                batch,
                atlas,
                &boss.name,
                x + 5.0,
                y + 3.0,
                (max_w - rw - 14.0).max(56.0),
                0.76,
                INK_IVORY,
            );

            // Crimson Boss HP bar with delayed golden damage trail
            draw_bar_row(
                batch,
                atlas,
                x + 5.0,
                y + 12.5,
                max_w - 10.0,
                5.5,
                boss.hp_meter.shown_frac(),
                boss.hp_meter.trail_frac(),
                rgba(148, 28, 30, 255),
                rgba(206, 52, 48, 255),
            );
            // Posture / Stance bar right underneath
            draw_bar_row(
                batch,
                atlas,
                x + 5.0,
                y + 20.5,
                max_w - 10.0,
                3.5,
                boss.posture_meter.shown_frac(),
                boss.posture_meter.trail_frac(),
                rgb_a(boss.posture_fill_rgb, 220),
                rgb_a(boss.posture_fill_rgb, 255),
            );

            if let Some(warn) = boss.telegraph_warning() {
                let col = if boss.staggered {
                    GOLD_BRIGHT
                } else {
                    INK_CRIMSON
                };
                draw_centered_text(
                    batch,
                    atlas,
                    warn,
                    x + max_w * 0.5,
                    y + 26.5,
                    max_w - 10.0,
                    0.72,
                    col,
                );
            }
            y += h + 4.0;
        }

        // D3 Active Village Siege Banner OR D6 Active Territorial War Front Banner.
        if let Some(ref siege) = self.guildmark.living_world.siege_banner {
            let sw = max_w.min(200.0);
            let sh = 18.0f32;
            let sx = (batch.width - sw) * 0.5;
            draw_frame(batch, atlas, sx, y, sw, sh, rgba(208, 62, 52, 235));
            draw_centered_text(
                batch,
                atlas,
                &siege.banner_message,
                sx + sw * 0.5,
                y + 2.5,
                sw - 8.0,
                0.70,
                INK_IVORY,
            );
            draw_bar_row(
                batch,
                atlas,
                sx + 5.0,
                y + 11.5,
                sw - 10.0,
                3.0,
                siege.wave_progress(),
                siege.wave_progress(),
                rgba(168, 42, 38, 255),
                rgba(226, 86, 62, 255),
            );
            y += sh + 4.0;
        }

        if let Some(ref war) = self.guildmark.empire.active_war_banner {
            let ww = max_w.min(206.0);
            let wh = 18.0f32;
            let wx = (batch.width - ww) * 0.5;
            let pulse = ((war.pulse_secs * 4.5).sin() * 0.5 + 0.5) * 32.0;
            let border = rgba((196.0 + pulse).min(255.0) as u8, 56, 52, 240);
            draw_frame(batch, atlas, wx, y, ww, wh, border);
            let txt = format!(
                "WAR: {} ({:+}) · Siege {}%",
                war.rival_name, war.war_score, war.siege_progress
            );
            draw_centered_text(
                batch,
                atlas,
                &txt,
                wx + ww * 0.5,
                y + 2.5,
                ww - 8.0,
                0.70,
                INK_IVORY,
            );
            let frac = ((war.war_score + 100) as f32 / 200.0).clamp(0.0, 1.0);
            draw_bar_row(
                batch,
                atlas,
                wx + 5.0,
                y + 11.5,
                ww - 10.0,
                3.0,
                frac,
                frac,
                rgba(176, 46, 44, 255),
                rgba(232, 168, 72, 255),
            );
        }
    }

    // ── Top-Right: D2 Compact Pinned Contract Tracker + Keybind Strip + D4 Boss Loot Callout ─────

    fn draw_top_right_contract_tracker_and_loot(&self, batch: &mut HudBatch, atlas: &HudAtlas) {
        let w = 128.0f32;
        let x = batch.width - w - 6.0;
        let mut y = 6.0f32;

        // D2 Pinned Contract Tracker
        let rows = self.guildmark.contracts.pinned_tracker_rows();
        let rank = self.guildmark.contracts.rank_progress.rank;
        let header_h = 14.0f32;
        let body_h = if rows.is_empty() {
            11.0f32
        } else {
            rows.len() as f32 * 19.0 + 3.0
        };
        let total_h = header_h + body_h;
        draw_frame(batch, atlas, x, y, w, total_h, GOLD_BORDER);
        batch.fill(atlas, x + 2.0, y + 1.0, w - 4.0, 1.0, GOLD_SOFT);

        let rank_badge = format!("RANK {}", rank.letter());
        let rw = HudBatch::text_width(atlas, &rank_badge) * 0.72;
        draw_scaled_text(
            batch,
            atlas,
            &rank_badge,
            x + w - rw - 5.0,
            y + 3.0,
            0.72,
            rgb_a(rank.color_rgb(), 250),
        );
        draw_fitted_text(
            batch,
            atlas,
            "CONTRACTS",
            x + 5.0,
            y + 3.0,
            w - rw - 14.0,
            0.72,
            GOLD_BRIGHT,
        );
        batch.fill(
            atlas,
            x + 4.0,
            y + 12.5,
            w - 8.0,
            1.0,
            rgba(140, 110, 58, 120),
        );

        if rows.is_empty() {
            draw_fitted_text(
                batch,
                atlas,
                "Press [L] for Guild Board",
                x + 5.0,
                y + 15.0,
                w - 10.0,
                0.68,
                INK_DIM,
            );
        } else {
            let mut ry = y + 15.0;
            for row in &rows {
                let tag = if row.shared_party { "[Co-Op] " } else { "" };
                let line = format!("{tag}{}", row.title);
                draw_fitted_text(batch, atlas, &line, x + 5.0, ry, w - 44.0, 0.68, INK_IVORY);
                let sw = HudBatch::text_width(atlas, &row.status_text) * 0.64;
                draw_scaled_text(
                    batch,
                    atlas,
                    &row.status_text,
                    x + w - sw - 4.0,
                    ry + 0.5,
                    0.64,
                    rgb_a(row.color_rgb, 245),
                );
                draw_bar_row(
                    batch,
                    atlas,
                    x + 5.0,
                    ry + 9.5,
                    w - 10.0,
                    3.0,
                    row.progress_frac,
                    row.progress_frac,
                    rgb_a(row.color_rgb, 200),
                    rgb_a(row.color_rgb, 255),
                );
                ry += 19.0;
            }
        }
        y += total_h + 3.0;

        // Compact RPG Keybind Strip (`[M]Map [L]Ledger [O]Talk [K]Empire`)
        let kh = 11.0f32;
        draw_frame(batch, atlas, x, y, w, kh, rgba(126, 98, 54, 175));
        draw_centered_text(
            batch,
            atlas,
            "[M]Map [L]Ledger [O]Town [K]Empire",
            x + w * 0.5,
            y + 2.2,
            w - 6.0,
            0.62,
            INK_MUTED,
        );
        y += kh + 3.0;

        // D4 Pending Instanced Boss Loot Callout (`[F] CLAIM`)
        if let Some(drop) = self.guildmark.story.pending_boss_loot.first() {
            let lh = 22.0f32;
            draw_frame(batch, atlas, x, y, w, lh, GOLD_BRIGHT);
            draw_fitted_text(
                batch,
                atlas,
                "BOSS SPOILS READY [F]",
                x + 5.0,
                y + 3.0,
                w - 10.0,
                0.72,
                GOLD_BRIGHT,
            );
            let sub = format!(
                "+{}m · {} item(s)",
                drop.guild_marks,
                drop.items.len()
            );
            draw_fitted_text(
                batch,
                atlas,
                &sub,
                x + 5.0,
                y + 12.0,
                w - 10.0,
                0.66,
                INK_IVORY,
            );
            y += lh + 3.0;
        }

        // D3 Co-Op Follow-Coach offer prompt
        if let Some(ref offer) = self.guildmark.living_world.coach.party_follow_offer {
            let ch = 22.0f32;
            draw_frame(batch, atlas, x, y, w, ch, rgba(132, 188, 232, 235));
            let line1 = format!("COACH TO {} [F]", offer.dest_name);
            draw_fitted_text(batch, atlas, &line1, x + 5.0, y + 3.0, w - 10.0, 0.68, GOLD_BRIGHT);
            let line2 = format!(
                "{} · {}m ({:.0}s)",
                offer.leader_name, offer.fare_marks, offer.remaining_secs
            );
            draw_fitted_text(batch, atlas, &line2, x + 5.0, y + 12.0, w - 10.0, 0.64, INK_IVORY);
        }
    }

    // ── Center Band: Story Banner, Festival Banner, Priority Toasts (Zero Overlap) ───────────────

    fn draw_center_story_festival_and_toasts(&self, batch: &mut HudBatch, atlas: &HudAtlas) {
        let region_banner_up = self.guildmark.active_banner().is_some();
        let combat_toast_up = self
            .guildmark
            .combat
            .toast
            .as_ref()
            .is_some_and(|t| t.alpha() > 0.03);
        let cx = batch.width * 0.5;

        // 1. D4 Hollow Crown / Boss Vanquished Calligraphic Banner (if no Region Banner occupying band)
        let mut story_banner_up = false;
        if !region_banner_up
            && let Some(ref banner) = self.guildmark.story.story_banner
        {
            let alpha_u8 = (banner.alpha() * 255.0).round() as u8;
            if alpha_u8 >= 6 {
                story_banner_up = true;
                let top = (batch.height * 0.30).max(74.0).round() + banner.rise_px();
                let title_w = HudBatch::text_width(atlas, &banner.title).max(1.0);
                let scale = 1.65f32.min((batch.width - 96.0).max(120.0) / title_w);
                let bw = (title_w * scale + 64.0).min(batch.width - 44.0).max(168.0);
                let bx = cx - bw * 0.5;
                batch.fill_gradient(
                    atlas,
                    (bx, top - 6.0, bw, 40.0),
                    rgba(12, 10, 14, (f32::from(alpha_u8) * 0.65) as u8),
                    rgba(12, 10, 14, 0),
                );
                batch.fill(
                    atlas,
                    bx + 12.0,
                    top + 9.0 * scale + 4.0,
                    bw - 24.0,
                    1.0,
                    rgb_a(banner.accent_rgb, alpha_u8),
                );
                let ts = batch.vertices.len();
                batch.text(
                    atlas,
                    &banner.title,
                    cx - title_w * 0.5,
                    top,
                    rgb_a(banner.accent_rgb, alpha_u8),
                    true,
                );
                batch.scale_since(ts, cx, top, scale, scale);
                draw_centered_text(
                    batch,
                    atlas,
                    &banner.subtitle,
                    cx,
                    top + 9.0 * scale + 8.0,
                    bw - 16.0,
                    0.82,
                    rgba(232, 222, 200, alpha_u8),
                );
            }
        }

        // 2. Single highest-priority timed RPG Toast below banners (never stacks on top of combat toast!).
        let toast_candidate: Option<(&str, &str, u32, f32)> =
            if let Some(ref t) = self.guildmark.empire.active_toast {
                Some((&t.title, &t.subtitle, t.accent_rgb, t.alpha()))
            } else if let Some(ref t) = self.guildmark.story.loot_toast {
                Some((&t.title, &t.subtitle, t.accent_rgb, t.alpha()))
            } else if let Some(ref f) = self.guildmark.living_world.festival_banner {
                Some((&f.village_name, &f.banner_message, f.accent_rgb, f.alpha()))
            } else if let Some(ref t) = self.guildmark.contracts.active_toast {
                Some((&t.title, &t.subtitle, t.accent_rgb, t.alpha()))
            } else if let Some(ref t) = self.guildmark.sea.toast {
                Some((&t.title, &t.subtitle, t.accent_rgb, t.alpha()))
            } else {
                None
            };

        if let Some((title, subtitle, accent_rgb, alpha)) = toast_candidate {
            let alpha_u8 = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
            if alpha_u8 >= 6 {
                let mut top = if region_banner_up || story_banner_up {
                    (batch.height * 0.56).max(134.0).round()
                } else {
                    (batch.height * 0.28).max(74.0).round()
                };
                if combat_toast_up {
                    top += 30.0;
                }
                let tw = HudBatch::text_width(atlas, title).max(1.0);
                let sw = HudBatch::text_width(atlas, subtitle) * 0.78;
                let bw = tw.max(sw).max(136.0).min(batch.width - 36.0) + 22.0;
                let bh = 25.0f32;
                let bx = cx - bw * 0.5;
                batch.fill(
                    atlas,
                    bx - 1.0,
                    top - 1.0,
                    bw + 2.0,
                    bh + 2.0,
                    rgb_a(accent_rgb, (f32::from(alpha_u8) * 0.88) as u8),
                );
                batch.fill(
                    atlas,
                    bx,
                    top,
                    bw,
                    bh,
                    rgba(16, 13, 12, (f32::from(alpha_u8) * 0.88) as u8),
                );
                draw_centered_text(
                    batch,
                    atlas,
                    title,
                    cx,
                    top + 3.5,
                    bw - 12.0,
                    0.84,
                    rgba(248, 236, 208, alpha_u8),
                );
                draw_centered_text(
                    batch,
                    atlas,
                    subtitle,
                    cx,
                    top + 14.0,
                    bw - 12.0,
                    0.74,
                    rgba(218, 204, 178, alpha_u8),
                );
            }
        }
    }

    // ── Bottom-Center Above Hotbar: D5 Multi-Crew Ship Helm HUD ──────────────────────────────────

    fn draw_bottom_ship_helm_hud(&self, batch: &mut HudBatch, atlas: &HudAtlas) {
        let Some(helm) = self.guildmark.sea.active_helm_hud() else {
            return;
        };
        let w = (batch.width - 36.0).clamp(210.0, 268.0);
        let h = 36.0f32;
        let x = (batch.width - w) * 0.5;
        let y = (batch.height - 96.0).max(114.0);

        let border = if helm.in_no_go_zone {
            INK_CRIMSON
        } else if helm.anchored {
            rgba(136, 172, 208, 235)
        } else {
            GOLD_BORDER
        };
        draw_frame(batch, atlas, x, y, w, h, border);
        batch.fill(atlas, x + 3.0, y + 1.0, w - 6.0, 1.0, GOLD_SOFT);

        // Row 1: Ship Name + Heading Compass + Wind Vane + Knots
        let seat_lbl = helm.local_seat.map_or("Deck", CrewSeat::display_name);
        let left_hdr = format!(
            "{} ({}) · {}",
            helm.ship_name,
            helm.ship_class.spec().display_name,
            seat_lbl
        );
        let right_hdr = format!(
            "{} {:.0}° · {:.1} kn · Wind {:.0}°{}",
            helm.compass_cardinal,
            helm.heading_deg.rem_euclid(360.0),
            helm.speed_knots,
            helm.wind_heading_deg.rem_euclid(360.0),
            if helm.in_no_go_zone { " [IN IRONS]" } else { "" },
        );
        let rw = HudBatch::text_width(atlas, &right_hdr) * 0.66;
        draw_scaled_text(
            batch,
            atlas,
            &right_hdr,
            x + w - rw - 5.0,
            y + 3.0,
            0.66,
            if helm.in_no_go_zone {
                INK_CRIMSON
            } else {
                GOLD_BRIGHT
            },
        );
        draw_fitted_text(
            batch,
            atlas,
            &left_hdr,
            x + 5.0,
            y + 3.0,
            (w - rw - 14.0).max(60.0),
            0.70,
            INK_IVORY,
        );

        // Row 2: Sail Trim bar + Hull bar
        let half_w = (w - 16.0) * 0.5;
        let sail_lbl = if helm.anchored {
            "ANCHORED".to_owned()
        } else {
            format!("Sail {}%", (helm.sail_trim * 100.0).round() as u32)
        };
        draw_scaled_text(batch, atlas, &sail_lbl, x + 5.0, y + 12.5, 0.62, INK_MUTED);
        draw_bar_row(
            batch,
            atlas,
            x + 42.0,
            y + 13.5,
            (half_w - 40.0).max(26.0),
            4.0,
            helm.sail_trim,
            helm.sail_order,
            rgba(86, 146, 184, 240),
            rgba(138, 206, 238, 255),
        );

        let hull_x = x + half_w + 10.0;
        draw_scaled_text(batch, atlas, "Hull", hull_x, y + 12.5, 0.62, INK_MUTED);
        draw_bar_row(
            batch,
            atlas,
            hull_x + 20.0,
            y + 13.5,
            (half_w - 24.0).max(26.0),
            4.0,
            helm.hull_frac,
            helm.hull_frac,
            rgba(162, 118, 56, 240),
            rgba(222, 178, 86, 255),
        );

        // Row 3: Co-Op Crew Manifest + Helm Controls
        let crew_names: Vec<String> = helm
            .crew_roster
            .iter()
            .map(|m| format!("{}({})", m.username, m.seat.display_name()))
            .collect();
        let footer = if helm.local_seat == Some(CrewSeat::Helm) {
            format!(
                "Crew: {}  |  [W/S]Sail [A/D]Helm [Space]Anchor [J]Leave",
                crew_names.join(", ")
            )
        } else {
            format!("Crew: {}  |  [J] Disembark", crew_names.join(", "))
        };
        draw_fitted_text(
            batch,
            atlas,
            &footer,
            x + 5.0,
            y + 24.0,
            w - 10.0,
            0.64,
            INK_MUTED,
        );
    }

    // ── Modal Screen 1: Watercolour Parchment World Map (`M`, D2) ────────────────────────────────

    fn draw_world_map_panel(&self, batch: &mut HudBatch, atlas: &HudAtlas) {
        batch.fill(atlas, 0.0, 0.0, batch.width, batch.height, rgba(8, 7, 6, 138));

        let pw = (batch.width - 36.0).clamp(264.0, 398.0);
        let ph = (batch.height - 22.0).clamp(174.0, 224.0);
        let px = ((batch.width - pw) * 0.5).round();
        let py = ((batch.height - ph) * 0.5).round();

        draw_frame(batch, atlas, px, py, pw, ph, GOLD_BORDER);
        batch.fill(atlas, px + 3.0, py + 1.0, pw - 6.0, 1.0, GOLD_SOFT);

        let vm = self.guildmark.contracts.world_map_view();
        draw_scaled_text(
            batch,
            atlas,
            "CHRONICLE ATLAS",
            px + 8.0,
            py + 4.5,
            0.84,
            GOLD_BRIGHT,
        );
        let stats = format!(
            "Regions: {} · Patches: {} · Pins: {} · Zoom {:.2}x",
            vm.discovered_regions.len(),
            vm.revealed_patches,
            vm.pins.len(),
            vm.scale
        );
        draw_fitted_text(
            batch,
            atlas,
            &stats,
            px + 94.0,
            py + 5.5,
            pw - 130.0,
            0.66,
            INK_MUTED,
        );
        self.draw_button(
            batch,
            atlas,
            px + pw - 22.0,
            py + 3.0,
            16.0,
            11.0,
            "X",
            false,
            PanelAction::CloseModal,
        );

        // Inner aged watercolour parchment viewport
        let vx = px + 7.0;
        let vy = py + 17.0;
        let legend_w = if vm.legend_open { 74.0 } else { 0.0 };
        let vw = pw - 14.0 - legend_w;
        let vh = ph - 36.0;

        batch.fill(atlas, vx - 1.0, vy - 1.0, vw + 2.0, vh + 2.0, rgba(114, 88, 52, 235));
        batch.fill_gradient(
            atlas,
            (vx, vy, vw, vh),
            rgba(226, 210, 178, 250),
            rgba(206, 186, 148, 250),
        );

        let mid_x = f64::from(vx + vw * 0.5);
        let mid_y = f64::from(vy + vh * 0.5);
        let clip_start = batch.vertices.len();

        // Subtle cartographic parchment gridlines
        let step_px = (64.0 * vm.scale).clamp(16.0, 64.0) as f32;
        let mut gx = vx + step_px;
        while gx < vx + vw {
            batch.fill(atlas, gx, vy, 0.75, vh, rgba(154, 130, 96, 55));
            gx += step_px;
        }
        let mut gy = vy + step_px;
        while gy < vy + vh {
            batch.fill(atlas, vx, gy, vw, 0.75, rgba(154, 130, 96, 55));
            gy += step_px;
        }

        // Draw every revealed 32x32 exploration cell tinted with RegionKind watercolour map_ink!
        let cell_blocks = FOG_TILE_BLOCKS / 8; // 32 blocks per bit
        let cell_px = (f64::from(cell_blocks) * vm.scale).max(2.0) as f32;
        for tile in self.guildmark.contracts.fog_tiles.values() {
            if tile.reveal_mask == 0 {
                continue;
            }
            let base_wx = tile.tile_x * FOG_TILE_BLOCKS;
            let base_wz = tile.tile_z * FOG_TILE_BLOCKS;
            let ink = tile.dominant_kind.map_ink();
            let wash = rgb_a(ink, 178);
            let edge = rgb_a(ink, 215);
            for bit in 0..64u32 {
                if !tile.is_bit_revealed(bit) {
                    continue;
                }
                let cx_i = (bit & 7) as i32;
                let cz_i = (bit >> 3) as i32;
                let wx = f64::from(base_wx + cx_i * cell_blocks);
                let wz = f64::from(base_wz + cz_i * cell_blocks);
                let (sx, sy) = self
                    .guildmark
                    .contracts
                    .world_to_screen(wx, wz, mid_x, mid_y);
                let sx = sx as f32;
                let sy = sy as f32;
                if sx + cell_px < vx || sx > vx + vw || sy + cell_px < vy || sy > vy + vh {
                    continue;
                }
                batch.fill(atlas, sx, sy, cell_px + 0.5, cell_px + 0.5, wash);
                if cell_px >= 6.0 {
                    batch.fill(atlas, sx, sy, cell_px, 0.75, edge);
                }
            }
        }

        // Discovered Region carved labels
        for reg in &vm.discovered_regions {
            let (sx, sy) = self.guildmark.contracts.world_to_screen(
                f64::from(reg.label_x),
                f64::from(reg.label_z),
                mid_x,
                mid_y,
            );
            let sx = sx as f32;
            let sy = sy as f32;
            if sx < vx - 40.0 || sx > vx + vw + 40.0 || sy < vy - 12.0 || sy > vy + vh + 12.0 {
                continue;
            }
            draw_centered_text(
                batch,
                atlas,
                &reg.name,
                sx,
                sy - 4.0,
                110.0,
                0.70,
                rgba(48, 34, 22, 238),
            );
        }

        // Static & custom map pins (Wardfire, Capital, Village, Contract, Purse, Custom)
        for pin in &vm.pins {
            let (sx, sy) = self.guildmark.contracts.world_to_screen(
                f64::from(pin.x),
                f64::from(pin.z),
                mid_x,
                mid_y,
            );
            let sx = sx as f32;
            let sy = sy as f32;
            if sx < vx - 10.0 || sx > vx + vw + 10.0 || sy < vy - 10.0 || sy > vy + vh + 10.0 {
                continue;
            }
            let col = rgb_a(pin.color_rgb, 250);
            draw_pin_marker(batch, atlas, sx, sy, pin.kind, col);
            if !pin.label.is_empty() {
                draw_centered_text(
                    batch,
                    atlas,
                    &pin.label,
                    sx,
                    sy + 4.5,
                    72.0,
                    0.58,
                    rgba(34, 24, 16, 245),
                );
            }
        }

        // Live Co-Op party player pins
        for pp in &vm.player_pins {
            let (sx, sy) = self.guildmark.contracts.world_to_screen(
                f64::from(pp.x),
                f64::from(pp.z),
                mid_x,
                mid_y,
            );
            let sx = sx as f32;
            let sy = sy as f32;
            draw_pin_marker(batch, atlas, sx, sy, PinKind::Player, rgba(52, 128, 228, 255));
            draw_centered_text(
                batch,
                atlas,
                &pp.label,
                sx,
                sy - 9.0,
                64.0,
                0.56,
                rgba(24, 48, 92, 245),
            );
        }

        // Local player diamond marker
        if let Some(ref p) = self.player {
            let (sx, sy) = self
                .guildmark
                .contracts
                .world_to_screen(p.position.x, p.position.z, mid_x, mid_y);
            let sx = sx as f32;
            let sy = sy as f32;
            batch.fill_quad(
                atlas,
                [
                    [sx, sy - 4.0],
                    [sx + 4.0, sy],
                    [sx, sy + 4.0],
                    [sx - 4.0, sy],
                ],
                rgba(28, 22, 18, 250),
            );
            batch.fill_quad(
                atlas,
                [
                    [sx, sy - 2.6],
                    [sx + 2.6, sy],
                    [sx, sy + 2.6],
                    [sx - 2.6, sy],
                ],
                GOLD_BRIGHT,
            );
        }

        // Subtle crosshair at map center (pin placement target)
        let cx_m = vx + vw * 0.5;
        let cy_m = vy + vh * 0.5;
        batch.fill(atlas, cx_m - 4.0, cy_m, 8.0, 0.75, rgba(72, 52, 34, 130));
        batch.fill(atlas, cx_m, cy_m - 4.0, 0.75, 8.0, rgba(72, 52, 34, 130));

        // Compass rose in top-right of parchment
        draw_scaled_text(
            batch,
            atlas,
            "N",
            vx + vw - 11.0,
            vy + 4.0,
            0.72,
            rgba(74, 48, 28, 230),
        );

        batch.clip_since(clip_start, vx, vy, vw, vh);

        // Optional Legend sidebar
        if vm.legend_open {
            let lx = vx + vw + 4.0;
            draw_frame(batch, atlas, lx, vy, legend_w - 4.0, vh, GOLD_BORDER);
            draw_scaled_text(batch, atlas, "LEGEND", lx + 5.0, vy + 4.0, 0.68, GOLD_BRIGHT);
            let entries: [(PinKind, &str, u32); 6] = [
                (PinKind::Capital, "Capital", 0x00D8_B458),
                (PinKind::Village, "Village", 0x00A4_7444),
                (PinKind::Wardfire, "Wardfire", 0x00F2_9E38),
                (PinKind::Contract, "Contract", 0x00C8_4838),
                (PinKind::Purse, "Purse", 0x00D8_3A3A),
                (PinKind::Custom, "Custom", 0x0058_9CD8),
            ];
            let mut ly = vy + 18.0;
            for (kind, name, rgb) in entries {
                draw_pin_marker(batch, atlas, lx + 9.0, ly + 3.0, kind, rgb_a(rgb, 250));
                draw_scaled_text(batch, atlas, name, lx + 16.0, ly, 0.62, INK_IVORY);
                ly += 13.0;
            }
        }

        // Bottom controls bar
        let by = py + ph - 15.0;
        self.draw_button(batch, atlas, px + 7.0, by, 18.0, 11.0, "+", false, PanelAction::MapZoomIn);
        self.draw_button(batch, atlas, px + 27.0, by, 18.0, 11.0, "-", false, PanelAction::MapZoomOut);
        self.draw_button(
            batch,
            atlas,
            px + 48.0,
            by,
            46.0,
            11.0,
            "[P] Pin",
            false,
            PanelAction::MapPlacePin,
        );
        self.draw_button(
            batch,
            atlas,
            px + 97.0,
            by,
            52.0,
            11.0,
            "[C] Center",
            false,
            PanelAction::MapCenterPlayer,
        );
        self.draw_button(
            batch,
            atlas,
            px + 152.0,
            by,
            52.0,
            11.0,
            "[G] Legend",
            vm.legend_open,
            PanelAction::MapToggleLegend,
        );
        let coords = format!(
            "({:.0}, {:.0}) · [WASD/Arrows] Pan · [M/Esc] Close",
            vm.center_x, vm.center_z
        );
        draw_fitted_text(
            batch,
            atlas,
            &coords,
            px + 208.0,
            by + 2.0,
            (pw - 216.0).max(40.0),
            0.60,
            INK_MUTED,
        );
    }

    // ── Modal Screen 2: Guild Ledger, Quest Board, Relics & Tales (`L`, D2) ──────────────────────

    #[allow(clippy::too_many_lines)]
    fn draw_ledger_panel(&self, batch: &mut HudBatch, atlas: &HudAtlas) {
        batch.fill(atlas, 0.0, 0.0, batch.width, batch.height, rgba(8, 7, 6, 138));

        let pw = (batch.width - 36.0).clamp(264.0, 398.0);
        let ph = (batch.height - 22.0).clamp(174.0, 224.0);
        let px = ((batch.width - pw) * 0.5).round();
        let py = ((batch.height - ph) * 0.5).round();

        draw_frame(batch, atlas, px, py, pw, ph, GOLD_BORDER);
        batch.fill(atlas, px + 3.0, py + 1.0, pw - 6.0, 1.0, GOLD_SOFT);

        let vm = self.guildmark.contracts.ledger_view();

        // Header: Guild Rank Insignia + XP bar + Guild Marks
        let rank_str = format!(
            "GUILD LEDGER · RANK {} (Lv.{})",
            vm.rank.rank.letter(),
            vm.rank.level
        );
        draw_scaled_text(
            batch,
            atlas,
            &rank_str,
            px + 8.0,
            py + 4.5,
            0.80,
            rgb_a(vm.rank.rank.color_rgb(), 255),
        );
        let marks_txt = format!("{} Marks · {} Done", vm.rank.guild_marks, vm.rank.completed_contracts);
        let mw = HudBatch::text_width(atlas, &marks_txt) * 0.66;
        draw_scaled_text(
            batch,
            atlas,
            &marks_txt,
            px + pw - mw - 28.0,
            py + 5.0,
            0.66,
            GOLD_BRIGHT,
        );
        self.draw_button(
            batch,
            atlas,
            px + pw - 22.0,
            py + 3.0,
            16.0,
            11.0,
            "X",
            false,
            PanelAction::CloseModal,
        );

        // XP bar
        draw_bar_row(
            batch,
            atlas,
            px + 8.0,
            py + 15.0,
            pw - 16.0,
            4.0,
            vm.xp_fraction,
            vm.xp_fraction,
            rgba(154, 118, 46, 255),
            GOLD_BRIGHT,
        );

        // Tabs row
        let ty = py + 22.0;
        let mut tx = px + 8.0;
        for tab in LedgerTab::ALL {
            let active = self.guildmark_ui.ledger_tab == tab;
            self.draw_button(batch, atlas, tx, ty, 66.0, 12.0, tab.label(), active, PanelAction::LedgerTab(tab));
            tx += 70.0;
        }
        if let Some(trial) = vm.trial_ready {
            let t_txt = format!("Trial Ready: Rank {}", trial.letter());
            draw_fitted_text(batch, atlas, &t_txt, tx + 4.0, ty + 2.5, pw - (tx - px) - 12.0, 0.66, INK_READY);
        }

        let body_y = py + 38.0;
        let body_h = ph - 56.0;
        match self.guildmark_ui.ledger_tab {
            LedgerTab::Contracts => {
                let col_w = (pw - 22.0) * 0.5;
                // Left column: Quest Board Offers
                let lx = px + 8.0;
                draw_sub_box(batch, atlas, lx, body_y, col_w, body_h, "QUEST BOARD OFFERS");
                let offers = &self.guildmark.contracts.board_offers;
                if offers.is_empty() {
                    draw_fitted_text(
                        batch,
                        atlas,
                        "No offers loaded — press [R] to refresh",
                        lx + 6.0,
                        body_y + 18.0,
                        col_w - 12.0,
                        0.66,
                        INK_DIM,
                    );
                } else {
                    let mut oy = body_y + 15.0;
                    for (idx, offer) in offers.iter().take(4).enumerate() {
                        if oy + 28.0 > body_y + body_h {
                            break;
                        }
                        let row_h = 26.0f32;
                        batch.fill(atlas, lx + 4.0, oy, col_w - 8.0, row_h, rgba(30, 25, 22, 220));
                        batch.fill(
                            atlas,
                            lx + 4.0,
                            oy,
                            2.5,
                            row_h,
                            rgb_a(offer.rank.color_rgb(), 245),
                        );
                        let hdr = format!("[{}] {}", idx + 1, offer.title);
                        draw_fitted_text(batch, atlas, &hdr, lx + 9.0, oy + 3.0, col_w - 18.0, 0.70, INK_IVORY);
                        let sub = format!(
                            "Rank {} · x{} · +{}m +{}xp",
                            offer.rank.letter(),
                            offer.required_count,
                            offer.reward_marks,
                            offer.reward_xp
                        );
                        draw_fitted_text(batch, atlas, &sub, lx + 9.0, oy + 13.5, col_w - 50.0, 0.62, INK_MUTED);
                        self.draw_button(
                            batch,
                            atlas,
                            lx + col_w - 42.0,
                            oy + 12.0,
                            35.0,
                            11.0,
                            "Accept",
                            false,
                            PanelAction::AcceptOffer(idx),
                        );
                        oy += row_h + 3.0;
                    }
                }

                // Right column: Active Contracts
                let rx = lx + col_w + 6.0;
                draw_sub_box(batch, atlas, rx, body_y, col_w, body_h, "ACTIVE CONTRACTS");
                if vm.active_contracts.is_empty() {
                    draw_fitted_text(
                        batch,
                        atlas,
                        "Accept a contract [1]-[3] to begin",
                        rx + 6.0,
                        body_y + 18.0,
                        col_w - 12.0,
                        0.66,
                        INK_DIM,
                    );
                } else {
                    let mut cy = body_y + 15.0;
                    for c in vm.active_contracts.iter().take(4) {
                        if cy + 28.0 > body_y + body_h {
                            break;
                        }
                        let selected =
                            self.guildmark.contracts.selected_contract_id == Some(c.contract_id);
                        let ready = c.status == ContractStatus::ReadyToTurnIn
                            || c.progress >= c.required_count.max(1);
                        let row_h = 26.0f32;
                        batch.fill(
                            atlas,
                            rx + 4.0,
                            cy,
                            col_w - 8.0,
                            row_h,
                            if selected {
                                rgba(44, 36, 26, 235)
                            } else {
                                rgba(28, 24, 21, 215)
                            },
                        );
                        self.guildmark_ui.push_hit(
                            rx + 4.0,
                            cy,
                            col_w - 48.0,
                            row_h,
                            PanelAction::SelectContract(c.contract_id),
                        );
                        let prefix = if c.pinned { "* " } else { "" };
                        let title = format!("{prefix}{}", c.title);
                        draw_fitted_text(
                            batch,
                            atlas,
                            &title,
                            rx + 8.0,
                            cy + 2.5,
                            col_w - 50.0,
                            0.68,
                            if ready { INK_READY } else { INK_IVORY },
                        );
                        let prog_str = if c.shared_party {
                            format!("{}/{} (Co-Op)", c.progress, c.required_count)
                        } else {
                            format!("{}/{}", c.progress, c.required_count)
                        };
                        draw_fitted_text(batch, atlas, &prog_str, rx + 8.0, cy + 11.5, col_w - 54.0, 0.60, INK_MUTED);
                        let frac = (c.progress as f32 / c.required_count.max(1) as f32).clamp(0.0, 1.0);
                        draw_bar_row(
                            batch,
                            atlas,
                            rx + 8.0,
                            cy + 20.0,
                            col_w - 54.0,
                            3.0,
                            frac,
                            frac,
                            if ready { rgba(58, 152, 66, 255) } else { rgba(164, 130, 58, 255) },
                            if ready { INK_READY } else { GOLD_BRIGHT },
                        );
                        if ready {
                            self.draw_button(
                                batch,
                                atlas,
                                rx + col_w - 42.0,
                                cy + 7.0,
                                36.0,
                                12.0,
                                "Turn In",
                                true,
                                PanelAction::TurnInContract(c.board_id, c.contract_id),
                            );
                        } else {
                            self.draw_button(
                                batch,
                                atlas,
                                rx + col_w - 42.0,
                                cy + 7.0,
                                36.0,
                                12.0,
                                if c.pinned { "Unpin" } else { "Pin" },
                                c.pinned,
                                PanelAction::TogglePinContract(c.contract_id),
                            );
                        }
                        cy += row_h + 3.0;
                    }
                }
            }
            LedgerTab::Relics => {
                draw_sub_box(batch, atlas, px + 8.0, body_y, pw - 16.0, body_h, "COLLECTED RELICS");
                if vm.relics.is_empty() {
                    draw_fitted_text(
                        batch,
                        atlas,
                        "Complete contracts or bosses to earn Relics (or press [U] to open a Cache)",
                        px + 14.0,
                        body_y + 18.0,
                        pw - 28.0,
                        0.68,
                        INK_DIM,
                    );
                } else {
                    let mut ry = body_y + 15.0;
                    for relic in vm.relics.iter().take(6) {
                        if ry + 18.0 > body_y + body_h {
                            break;
                        }
                        batch.fill(atlas, px + 12.0, ry, pw - 24.0, 16.0, rgba(28, 24, 21, 220));
                        batch.fill(atlas, px + 12.0, ry, 3.0, 16.0, rgb_a(relic.rarity.color_rgb(), 255));
                        let affs: Vec<&str> = relic.affixes.iter().map(|a| a.id()).collect();
                        let txt = format!(
                            "{} [{}] — {}",
                            relic.display_name,
                            relic.rarity.id().to_uppercase(),
                            if affs.is_empty() {
                                relic.base_item_key.as_str().to_owned()
                            } else {
                                affs.join(", ")
                            }
                        );
                        draw_fitted_text(
                            batch,
                            atlas,
                            &txt,
                            px + 18.0,
                            ry + 4.0,
                            pw - 36.0,
                            0.68,
                            rgb_a(relic.rarity.color_rgb(), 250),
                        );
                        ry += 18.0;
                    }
                }
            }
            LedgerTab::Tales => {
                draw_sub_box(batch, atlas, px + 8.0, body_y, pw - 16.0, body_h, "TALES & HOLLOW CROWN CODEX");
                let hc = &self.guildmark.story.hollow_crown;
                let hc_line = format!(
                    "Hollow Crown: {} ({}/{} Shards) — {}",
                    hc.chapter_title(),
                    hc.shards_found,
                    hc.total_shards,
                    hc.objective_text()
                );
                draw_fitted_text(
                    batch,
                    atlas,
                    &hc_line,
                    px + 14.0,
                    body_y + 15.0,
                    pw - 28.0,
                    0.68,
                    rgba(198, 152, 255, 250),
                );
                let mut ty_row = body_y + 29.0;
                for tale in vm.tales.iter().take(5) {
                    if ty_row + 18.0 > body_y + body_h {
                        break;
                    }
                    let line = format!("{} ({}) — {}", tale.title, tale.region_name, tale.summary);
                    draw_fitted_text(batch, atlas, &line, px + 14.0, ty_row, pw - 28.0, 0.66, INK_IVORY);
                    ty_row += 16.0;
                }
            }
        }

        let fy = py + ph - 14.0;
        self.draw_button(batch, atlas, px + 8.0, fy, 52.0, 10.5, "[R] Board", false, PanelAction::RefreshBoard);
        self.draw_button(batch, atlas, px + 64.0, fy, 52.0, 10.5, "[U] Cache", false, PanelAction::OpenRelicCache);
        draw_fitted_text(
            batch,
            atlas,
            "[1-3] Accept · [Enter] Turn In · [P] Pin · [Tab] Switch · [L/Esc] Close",
            px + 120.0,
            fy + 1.8,
            pw - 128.0,
            0.58,
            INK_MUTED,
        );
    }

    // ── Modal Screen 3A: Over-the-Shoulder Voiced NPC Dialogue (`D3`) ────────────────────────────

    fn draw_dialogue_plate(&self, batch: &mut HudBatch, atlas: &HudAtlas) {
        let dlg = &self.guildmark.living_world.dialogue;
        let pw = (batch.width - 36.0).clamp(264.0, 404.0);
        let choices_h = if dlg.choices.is_empty() {
            0.0
        } else {
            dlg.choices.len().min(4) as f32 * 15.0 + 4.0
        };
        let ph = (58.0 + choices_h).min(batch.height * 0.52);
        let px = ((batch.width - pw) * 0.5).round();
        let py = (batch.height - ph - 8.0).round();

        draw_frame(batch, atlas, px, py, pw, ph, GOLD_BRIGHT);
        batch.fill(atlas, px + 4.0, py + 1.0, pw - 8.0, 1.0, GOLD_SOFT);

        // Speaker header + Role badge + Co-Op Observe / Party Vote countdown
        let speaker = format!(
            "{}  [{}]",
            dlg.speaker_name,
            dlg.speaker_role.display_name()
        );
        draw_fitted_text(batch, atlas, &speaker, px + 9.0, py + 5.0, pw - 110.0, 0.84, GOLD_BRIGHT);

        let right_status = if dlg.party_vote_active {
            format!(
                "CO-OP VOTE ({:.0}s){}",
                dlg.vote_remaining_secs,
                if dlg.observer_mode { " · OBSERVER" } else { "" }
            )
        } else if dlg.observer_mode {
            "CO-OP OBSERVER".to_owned()
        } else {
            dlg.speaker_epithet.clone()
        };
        let rw = HudBatch::text_width(atlas, &right_status) * 0.66;
        draw_scaled_text(
            batch,
            atlas,
            &right_status,
            px + pw - rw - 26.0,
            py + 6.0,
            0.66,
            if dlg.party_vote_active {
                rgba(134, 212, 255, 250)
            } else {
                INK_MUTED
            },
        );
        self.draw_button(
            batch,
            atlas,
            px + pw - 21.0,
            py + 4.0,
            15.0,
            10.5,
            "X",
            false,
            PanelAction::CloseModal,
        );
        batch.fill(atlas, px + 8.0, py + 16.5, pw - 16.0, 1.0, rgba(164, 130, 68, 140));

        // Active voiced subtitle line + optional detail
        if let Some((text, detail)) = dlg.active_subtitle() {
            let line_progress = if dlg.lines.len() > 1 {
                format!("[{}/{}] ", dlg.active_line_idx + 1, dlg.lines.len())
            } else {
                String::new()
            };
            let full = format!("{line_progress}\"{text}\"");
            draw_fitted_text(batch, atlas, &full, px + 10.0, py + 21.0, pw - 20.0, 0.80, INK_IVORY);
            if let Some(det) = detail {
                draw_fitted_text(batch, atlas, det, px + 10.0, py + 33.0, pw - 20.0, 0.68, INK_MUTED);
            }
        }

        // Branching choices `[1]`..`[4]` with live Co-Op party vote counts
        let mut cy = py + 45.0;
        for (idx, choice) in dlg.choices.iter().take(4).enumerate() {
            let selected = idx == dlg.selected_choice_idx;
            let votes = dlg.votes_for_choice(&choice.id);
            let is_winner = dlg.winning_choice_id.as_deref() == Some(choice.id.as_str());
            let voted_local = dlg.local_voted_choice_id.as_deref() == Some(choice.id.as_str());

            let bg = if is_winner {
                rgba(52, 74, 46, 235)
            } else if selected {
                rgba(56, 44, 28, 235)
            } else {
                rgba(24, 20, 18, 220)
            };
            let border = if selected || voted_local {
                GOLD_BRIGHT
            } else {
                rgba(116, 94, 56, 175)
            };
            batch.fill(atlas, px + 9.0, cy, pw - 18.0, 13.0, border);
            batch.fill(atlas, px + 10.0, cy + 1.0, pw - 20.0, 11.0, bg);
            self.guildmark_ui.push_hit(
                px + 9.0,
                cy,
                pw - 18.0,
                13.0,
                PanelAction::PickDialogueChoice(idx),
            );

            let mut lbl = format!("[{}] {}", idx + 1, choice.label);
            if let Some(ref d) = choice.detail {
                lbl.push_str(&format!(" ({d})"));
            }
            let text_col = if choice.disabled {
                INK_DIM
            } else if selected {
                GOLD_BRIGHT
            } else {
                INK_IVORY
            };
            draw_fitted_text(batch, atlas, &lbl, px + 14.0, cy + 2.5, pw - 86.0, 0.70, text_col);

            if dlg.party_vote_active || votes > 0 {
                let vtxt = if voted_local {
                    format!("{votes}v [YOU]")
                } else {
                    format!("{votes}v")
                };
                let vw = HudBatch::text_width(atlas, &vtxt) * 0.66;
                draw_scaled_text(
                    batch,
                    atlas,
                    &vtxt,
                    px + pw - vw - 14.0,
                    cy + 2.5,
                    0.66,
                    rgba(148, 218, 255, 250),
                );
            }
            cy += 15.0;
        }

        draw_centered_text(
            batch,
            atlas,
            "[1-4] Choose / Vote · [Up/Down + Enter] Confirm · [Esc/O] Leave",
            px + pw * 0.5,
            py + ph - 10.5,
            pw - 16.0,
            0.58,
            INK_DIM,
        );
    }

    // ── Modal Screen 3B: Settlement / Market / Coach / Homestead (`O`, D3) ───────────────────────

    #[allow(clippy::too_many_lines)]
    fn draw_settlement_panel(&self, batch: &mut HudBatch, atlas: &HudAtlas) {
        batch.fill(atlas, 0.0, 0.0, batch.width, batch.height, rgba(8, 7, 6, 138));

        let pw = (batch.width - 36.0).clamp(264.0, 398.0);
        let ph = (batch.height - 22.0).clamp(174.0, 224.0);
        let px = ((batch.width - pw) * 0.5).round();
        let py = ((batch.height - ph) * 0.5).round();

        draw_frame(batch, atlas, px, py, pw, ph, GOLD_BORDER);
        batch.fill(atlas, px + 3.0, py + 1.0, pw - 6.0, 1.0, GOLD_SOFT);

        let lw = &self.guildmark.living_world;
        let vtitle = lw.current_village.as_ref().map_or_else(
            || "LIVING SETTLEMENT".to_owned(),
            |v| format!("{} · Pop {} · Prosp {:.0}", v.name, v.population, v.prosperity),
        );
        draw_fitted_text(batch, atlas, &vtitle, px + 8.0, py + 4.5, pw - 90.0, 0.78, GOLD_BRIGHT);
        let mtxt = format!("{} Marks", self.guildmark.hud.guild_marks);
        let mw = HudBatch::text_width(atlas, &mtxt) * 0.68;
        draw_scaled_text(batch, atlas, &mtxt, px + pw - mw - 26.0, py + 5.0, 0.68, INK_IVORY);
        self.draw_button(
            batch,
            atlas,
            px + pw - 21.0,
            py + 3.0,
            15.0,
            11.0,
            "X",
            false,
            PanelAction::CloseModal,
        );

        let mut tx = px + 8.0;
        let ty = py + 18.0;
        for tab in SettlementTab::ALL {
            let active = self.guildmark_ui.settlement_tab == tab;
            self.draw_button(
                batch,
                atlas,
                tx,
                ty,
                64.0,
                12.0,
                tab.label(),
                active,
                PanelAction::SettlementTab(tab),
            );
            tx += 68.0;
        }

        let by = py + 34.0;
        let bh = ph - 50.0;
        match self.guildmark_ui.settlement_tab {
            SettlementTab::Village => {
                draw_sub_box(batch, atlas, px + 8.0, by, pw - 16.0, bh, "NEARBY TOWNSFOLK (VOICED DIALOGUE)");
                if lw.nearby_townsfolk.is_empty() {
                    draw_fitted_text(
                        batch,
                        atlas,
                        "Approach a settlement square to meet its Townsfolk",
                        px + 14.0,
                        by + 18.0,
                        pw - 28.0,
                        0.68,
                        INK_DIM,
                    );
                } else {
                    let vid = lw.current_village.as_ref().map_or(1, |v| v.village_id);
                    let mut ry = by + 15.0;
                    for (idx, npc) in lw.nearby_townsfolk.iter().take(5).enumerate() {
                        if ry + 19.0 > by + bh {
                            break;
                        }
                        batch.fill(atlas, px + 12.0, ry, pw - 24.0, 17.0, rgba(28, 24, 21, 220));
                        let lbl = format!(
                            "[{}] {} — {} ({})",
                            idx + 1,
                            npc.name,
                            npc.role.display_name(),
                            npc.timbre.id()
                        );
                        draw_fitted_text(batch, atlas, &lbl, px + 16.0, ry + 4.5, pw - 78.0, 0.68, INK_IVORY);
                        self.draw_button(
                            batch,
                            atlas,
                            px + pw - 56.0,
                            ry + 3.0,
                            40.0,
                            11.0,
                            "Talk",
                            false,
                            PanelAction::TalkTownsperson(npc.entity_id, vid),
                        );
                        ry += 20.0;
                    }
                }
            }
            SettlementTab::Market => {
                draw_sub_box(batch, atlas, px + 8.0, by, pw - 16.0, bh, "SETTLEMENT MARKET LEDGER");
                let m = &lw.market;
                if m.quotes.is_empty() {
                    draw_fitted_text(
                        batch,
                        atlas,
                        "No local market quotes loaded yet",
                        px + 14.0,
                        by + 18.0,
                        pw - 28.0,
                        0.68,
                        INK_DIM,
                    );
                } else {
                    let mut ry = by + 15.0;
                    for (idx, q) in m.quotes.iter().take(6).enumerate() {
                        if ry + 16.0 > by + bh - 16.0 {
                            break;
                        }
                        let sel = idx == m.selected_good_idx;
                        batch.fill(
                            atlas,
                            px + 12.0,
                            ry,
                            pw - 24.0,
                            14.5,
                            if sel {
                                rgba(48, 38, 24, 235)
                            } else {
                                rgba(26, 22, 19, 215)
                            },
                        );
                        self.guildmark_ui.push_hit(
                            px + 12.0,
                            ry,
                            pw - 24.0,
                            14.5,
                            PanelAction::SelectMarketGood(idx),
                        );
                        let trend = if q.trend > 0 {
                            "^"
                        } else if q.trend < 0 {
                            "v"
                        } else {
                            "="
                        };
                        let row = format!(
                            "{}  Stock:{}  Buy:{}m (x{})  Sell:{}m (x{})  [{trend}]",
                            q.good.display_name(),
                            q.stock,
                            q.buy_lot_marks,
                            q.buy_lot_count,
                            q.sell_lot_marks,
                            q.sell_lot_count
                        );
                        draw_fitted_text(
                            batch,
                            atlas,
                            &row,
                            px + 16.0,
                            ry + 3.5,
                            pw - 32.0,
                            0.64,
                            if sel { GOLD_BRIGHT } else { INK_IVORY },
                        );
                        ry += 16.0;
                    }
                    self.draw_button(
                        batch,
                        atlas,
                        px + 14.0,
                        by + bh - 15.0,
                        68.0,
                        11.5,
                        "[B] Buy Lot",
                        true,
                        PanelAction::MarketBuy,
                    );
                    self.draw_button(
                        batch,
                        atlas,
                        px + 86.0,
                        by + bh - 15.0,
                        68.0,
                        11.5,
                        "[S] Sell Lot",
                        false,
                        PanelAction::MarketSell,
                    );
                    if let Some(ref notice) = m.last_trade_notice {
                        draw_fitted_text(
                            batch,
                            atlas,
                            notice,
                            px + 160.0,
                            by + bh - 13.0,
                            pw - 174.0,
                            0.64,
                            if m.last_trade_accepted {
                                INK_READY
                            } else {
                                INK_CRIMSON
                            },
                        );
                    }
                }
            }
            SettlementTab::Coach => {
                draw_sub_box(batch, atlas, px + 8.0, by, pw - 16.0, bh, "ROAD-COACH FAST TRAVEL");
                if lw.coach.stops.is_empty() {
                    draw_fitted_text(
                        batch,
                        atlas,
                        "No finished Trade Road stops connected to this village",
                        px + 14.0,
                        by + 18.0,
                        pw - 28.0,
                        0.68,
                        INK_DIM,
                    );
                } else {
                    let mut ry = by + 15.0;
                    for (idx, stop) in lw.coach.stops.iter().take(5).enumerate() {
                        if ry + 19.0 > by + bh {
                            break;
                        }
                        let sel = idx == lw.coach.selected_stop_idx;
                        batch.fill(
                            atlas,
                            px + 12.0,
                            ry,
                            pw - 24.0,
                            17.0,
                            if sel {
                                rgba(48, 38, 24, 235)
                            } else {
                                rgba(26, 22, 19, 215)
                            },
                        );
                        let lbl = format!(
                            "[{}] {} — {}b · Fare {}m",
                            idx + 1,
                            stop.dest_name,
                            stop.distance_blocks,
                            stop.fare_marks
                        );
                        draw_fitted_text(batch, atlas, &lbl, px + 16.0, ry + 4.5, pw - 78.0, 0.68, INK_IVORY);
                        self.draw_button(
                            batch,
                            atlas,
                            px + pw - 56.0,
                            ry + 3.0,
                            40.0,
                            11.0,
                            "Ride",
                            sel,
                            PanelAction::RideCoachStop(idx),
                        );
                        ry += 20.0;
                    }
                }
            }
            SettlementTab::Homestead => {
                draw_sub_box(batch, atlas, px + 8.0, by, pw - 16.0, bh, "PLAYER HOMESTEAD");
                if let Some(h) = lw.homesteads.active_homestead() {
                    let line1 = format!(
                        "Tier: {} -> {} ({}% Built)",
                        h.tier.display_name(),
                        h.target_tier.display_name(),
                        h.build_progress_pct
                    );
                    let line2 = format!(
                        "Anchor: ({}, {}, {}) · Upkeep: {}m/day · Supplies: {}",
                        h.x, h.y, h.z, h.upkeep_marks_per_day, h.supply_units
                    );
                    draw_fitted_text(batch, atlas, &line1, px + 14.0, by + 18.0, pw - 28.0, 0.74, GOLD_BRIGHT);
                    draw_fitted_text(batch, atlas, &line2, px + 14.0, by + 32.0, pw - 28.0, 0.68, INK_IVORY);
                    self.draw_button(
                        batch,
                        atlas,
                        px + 14.0,
                        by + 50.0,
                        94.0,
                        13.0,
                        "[U] Upgrade Tier",
                        true,
                        PanelAction::UpgradeHomestead,
                    );
                } else {
                    draw_fitted_text(
                        batch,
                        atlas,
                        "No Homestead claimed yet (Charter cost: 120 Guild Marks)",
                        px + 14.0,
                        by + 18.0,
                        pw - 28.0,
                        0.70,
                        INK_MUTED,
                    );
                    self.draw_button(
                        batch,
                        atlas,
                        px + 14.0,
                        by + 36.0,
                        108.0,
                        13.0,
                        "[C] Claim Homestead",
                        true,
                        PanelAction::ClaimHomestead,
                    );
                }
            }
        }

        draw_centered_text(
            batch,
            atlas,
            "[Tab] Switch · [1-4] Action · [B/S] Trade · [Enter] Confirm · [O/Esc] Close",
            px + pw * 0.5,
            py + ph - 11.0,
            pw - 16.0,
            0.58,
            INK_MUTED,
        );
    }

    // ── Modal Screen 4: 5-Era Living Empire & World-Wonders (`K`, D6) ────────────────────────────

    #[allow(clippy::too_many_lines)]
    fn draw_empire_panel(&self, batch: &mut HudBatch, atlas: &HudAtlas, tab: EmpirePanelTab) {
        batch.fill(atlas, 0.0, 0.0, batch.width, batch.height, rgba(8, 7, 6, 138));

        let pw = (batch.width - 36.0).clamp(268.0, 404.0);
        let ph = (batch.height - 22.0).clamp(176.0, 224.0);
        let px = ((batch.width - pw) * 0.5).round();
        let py = ((batch.height - ph) * 0.5).round();

        draw_frame(batch, atlas, px, py, pw, ph, GOLD_BRIGHT);
        batch.fill(atlas, px + 3.0, py + 1.0, pw - 6.0, 1.0, GOLD_SOFT);

        let emp = &self.guildmark.empire;
        let era_name = EmpireEra::from_u8(emp.world_era).map_or("Era I", EmpireEra::display_name);
        let header = format!(
            "LIVING EMPIRE · ERA {} ({}) · WONDERS {}",
            emp.world_era,
            era_name,
            emp.built_wonders_mask.count_ones()
        );
        draw_fitted_text(batch, atlas, &header, px + 8.0, py + 4.5, pw - 34.0, 0.78, GOLD_BRIGHT);
        self.draw_button(
            batch,
            atlas,
            px + pw - 21.0,
            py + 3.0,
            15.0,
            11.0,
            "X",
            false,
            PanelAction::CloseModal,
        );

        // 5 Tabs
        let mut tx = px + 8.0;
        let ty = py + 17.5;
        let tab_w = ((pw - 32.0) / 5.0).floor();
        for t in EMPIRE_TABS {
            self.draw_button(
                batch,
                atlas,
                tx,
                ty,
                tab_w,
                12.0,
                empire_tab_label(t),
                t == tab,
                PanelAction::EmpireTab(t),
            );
            tx += tab_w + 4.0;
        }

        let by = py + 33.0;
        let bh = ph - 49.0;
        match tab {
            EmpirePanelTab::Overview => {
                draw_sub_box(batch, atlas, px + 8.0, by, pw - 16.0, bh, "REALM CHARTER & 5-ERA PROGRESSION");
                // 5-Era progression bar
                let step_w = (pw - 36.0) / 5.0;
                for era_i in 1..=5u8 {
                    let sx = px + 14.0 + f32::from(era_i - 1) * step_w;
                    let reached = era_i <= emp.world_era;
                    batch.fill(
                        atlas,
                        sx,
                        by + 14.0,
                        step_w - 3.0,
                        11.0,
                        if reached {
                            rgba(176, 136, 54, 235)
                        } else {
                            rgba(32, 28, 25, 220)
                        },
                    );
                    let lbl = format!("Era {era_i}");
                    draw_centered_text(
                        batch,
                        atlas,
                        &lbl,
                        sx + (step_w - 3.0) * 0.5,
                        by + 16.5,
                        step_w - 6.0,
                        0.64,
                        if reached { rgba(18, 14, 10, 255) } else { INK_DIM },
                    );
                }
                if let Some(ref realm) = emp.realm {
                    let l1 = format!(
                        "{} ({}) · Tier: {} · Treasury: {}m (+{}m/d)",
                        realm.name,
                        realm.charter_path.display_name(),
                        realm.tier.display_name(),
                        realm.treasury,
                        realm.daily_income
                    );
                    let l2 = format!(
                        "Pop: {} · Prosperity: {} · Morale: {}% · Tax: {:.1}%",
                        realm.population,
                        realm.prosperity,
                        realm.morale,
                        f32::from(realm.tax_rate_bps) / 100.0
                    );
                    draw_fitted_text(batch, atlas, &l1, px + 14.0, by + 30.0, pw - 28.0, 0.72, INK_IVORY);
                    draw_fitted_text(batch, atlas, &l2, px + 14.0, by + 42.0, pw - 28.0, 0.66, INK_MUTED);

                    let edicts: Vec<&str> = realm
                        .active_edicts
                        .iter()
                        .map(|e| e.display_name())
                        .collect();
                    let l3 = format!(
                        "Active Edicts: {}",
                        if edicts.is_empty() {
                            "None".to_owned()
                        } else {
                            edicts.join(", ")
                        }
                    );
                    draw_fitted_text(batch, atlas, &l3, px + 14.0, by + 54.0, pw - 28.0, 0.66, GOLD_BRIGHT);

                    self.draw_button(
                        batch,
                        atlas,
                        px + 14.0,
                        by + 70.0,
                        88.0,
                        13.0,
                        "[A] Advance Era",
                        true,
                        PanelAction::AdvanceEra,
                    );
                    self.draw_button(
                        batch,
                        atlas,
                        px + 106.0,
                        by + 70.0,
                        88.0,
                        13.0,
                        "[1] Open Markets",
                        false,
                        PanelAction::ToggleEdict(CivicEdict::OpenMarkets),
                    );
                    self.draw_button(
                        batch,
                        atlas,
                        px + 198.0,
                        by + 70.0,
                        88.0,
                        13.0,
                        "[4] Wonder Corvee",
                        false,
                        PanelAction::ToggleEdict(CivicEdict::WonderCorvee),
                    );
                } else {
                    draw_fitted_text(
                        batch,
                        atlas,
                        "No Realm Charter sealed yet — found your Realm to begin Era I!",
                        px + 14.0,
                        by + 34.0,
                        pw - 28.0,
                        0.72,
                        INK_IVORY,
                    );
                    self.draw_button(
                        batch,
                        atlas,
                        px + 14.0,
                        by + 52.0,
                        116.0,
                        14.0,
                        "[F] Found Realm Charter",
                        true,
                        PanelAction::FoundRealm,
                    );
                }
            }
            EmpirePanelTab::VassalsAndTreasury => {
                draw_sub_box(batch, atlas, px + 8.0, by, pw - 16.0, bh, "SWORN VASSALS & TRIBUTE LEDGER");
                let summary = format!(
                    "Vassals: {} · Daily Tribute: +{}m · Avg Loyalty: {}% · Garrison: {}",
                    emp.vassals.len(),
                    emp.total_vassal_tribute(),
                    emp.average_vassal_loyalty(),
                    emp.total_vassal_garrison()
                );
                draw_fitted_text(batch, atlas, &summary, px + 14.0, by + 15.0, pw - 28.0, 0.68, GOLD_BRIGHT);
                let mut ry = by + 28.0;
                for v in emp.vassals.iter().take(5) {
                    if ry + 15.0 > by + bh - 18.0 {
                        break;
                    }
                    let line = format!(
                        "{} [{}] · Loyalty {}% · +{}m/d · Garrison {}",
                        v.settlement_name,
                        v.fealty.display_name(),
                        v.loyalty,
                        v.tribute_marks,
                        v.garrison_power
                    );
                    draw_fitted_text(batch, atlas, &line, px + 14.0, ry, pw - 28.0, 0.66, INK_IVORY);
                    ry += 15.0;
                }
                self.draw_button(
                    batch,
                    atlas,
                    px + 14.0,
                    by + bh - 16.0,
                    108.0,
                    12.0,
                    "[V] Annex Settlement",
                    true,
                    PanelAction::AnnexVassal,
                );
            }
            EmpirePanelTab::DynastyAndCouncil => {
                draw_sub_box(batch, atlas, px + 8.0, by, pw - 16.0, bh, "RULING DYNASTY & ROYAL COUNCIL");
                if let Some(ref dyn_s) = emp.dynasty {
                    let l1 = format!(
                        "{} (Gen {}) — Monarch: {} · Legitimacy {}%",
                        dyn_s.house_name, dyn_s.generation, dyn_s.monarch_name, dyn_s.legitimacy
                    );
                    let l2 = format!(
                        "Motto: \"{}\" · Heir: {}",
                        dyn_s.motto,
                        dyn_s.heir_name.as_deref().unwrap_or("Unassigned")
                    );
                    draw_fitted_text(batch, atlas, &l1, px + 14.0, by + 15.0, pw - 28.0, 0.70, GOLD_BRIGHT);
                    draw_fitted_text(batch, atlas, &l2, px + 14.0, by + 26.0, pw - 28.0, 0.64, INK_MUTED);
                } else {
                    draw_fitted_text(
                        batch,
                        atlas,
                        "Royal Dynasty forms as your Realm ascends.",
                        px + 14.0,
                        by + 16.0,
                        pw - 28.0,
                        0.68,
                        INK_DIM,
                    );
                }
                let mut ry = by + 40.0;
                for c in emp.council.iter().take(4) {
                    if ry + 14.0 > by + bh - 18.0 {
                        break;
                    }
                    let dec = c
                        .active_decree
                        .map_or("No Decree", CouncilDecreeKind::display_name);
                    let line = format!(
                        "{}: {} (Lv.{}) — {dec}",
                        c.office.display_name(),
                        c.holder_name,
                        c.skill_level
                    );
                    draw_fitted_text(batch, atlas, &line, px + 14.0, ry, pw - 28.0, 0.64, INK_IVORY);
                    ry += 14.0;
                }
                self.draw_button(
                    batch,
                    atlas,
                    px + 14.0,
                    by + bh - 16.0,
                    118.0,
                    12.0,
                    "[4] Grand Masonry Decree",
                    true,
                    PanelAction::EnactDecree(
                        CouncilOffice::ChiefEngineer,
                        CouncilDecreeKind::GrandMasonry,
                    ),
                );
            }
            EmpirePanelTab::WarFronts => {
                draw_sub_box(batch, atlas, px + 8.0, by, pw - 16.0, bh, "TERRITORIAL WAR FRONTS & SIEGES");
                if emp.wars.is_empty() {
                    draw_fitted_text(
                        batch,
                        atlas,
                        "Realm at peace — press [1] to declare war or [R] to raise a regiment",
                        px + 14.0,
                        by + 18.0,
                        pw - 28.0,
                        0.68,
                        INK_DIM,
                    );
                } else {
                    let mut ry = by + 15.0;
                    for w in emp.wars.iter().take(4) {
                        if ry + 22.0 > by + bh - 18.0 {
                            break;
                        }
                        let line = format!(
                            "{} [{:?}] · Score {:+} · Siege {}% · Army {} vs {}",
                            w.rival.display_name(),
                            w.status,
                            w.war_score,
                            w.siege_progress,
                            w.our_army_power,
                            w.enemy_army_power
                        );
                        draw_fitted_text(batch, atlas, &line, px + 14.0, ry, pw - 86.0, 0.64, INK_IVORY);
                        if w.status.is_ongoing() {
                            self.draw_button(
                                batch,
                                atlas,
                                px + pw - 68.0,
                                ry - 1.0,
                                54.0,
                                11.5,
                                "Assault",
                                true,
                                PanelAction::LaunchBattle(w.war_id, true),
                            );
                        }
                        ry += 18.0;
                    }
                }
                self.draw_button(
                    batch,
                    atlas,
                    px + 14.0,
                    by + bh - 16.0,
                    92.0,
                    12.0,
                    "[R] Raise Regiment",
                    false,
                    PanelAction::RaiseRegiment(RegimentKind::Infantry),
                );
                self.draw_button(
                    batch,
                    atlas,
                    px + 110.0,
                    by + bh - 16.0,
                    108.0,
                    12.0,
                    "[1] War: Iron Hounds",
                    false,
                    PanelAction::DeclareWar(RivalPower::IronHounds),
                );
            }
            EmpirePanelTab::WorldWonders => {
                draw_sub_box(batch, atlas, px + 8.0, by, pw - 16.0, bh, "ERA V WORLD-WONDERS (256-CHUNK HORIZON)");
                if emp.wonders.is_empty() {
                    draw_fitted_text(
                        batch,
                        atlas,
                        "No World-Wonders commissioned yet — press [N] to raise a Horizon Spire!",
                        px + 14.0,
                        by + 18.0,
                        pw - 28.0,
                        0.68,
                        INK_DIM,
                    );
                } else {
                    let mut ry = by + 15.0;
                    for (idx, w) in emp.wonders.iter().take(4).enumerate() {
                        if ry + 26.0 > by + bh - 16.0 {
                            break;
                        }
                        let sel = idx == self.guildmark_ui.selected_wonder_idx;
                        batch.fill(
                            atlas,
                            px + 12.0,
                            ry,
                            pw - 24.0,
                            23.0,
                            if sel {
                                rgba(48, 38, 22, 235)
                            } else {
                                rgba(26, 22, 19, 215)
                            },
                        );
                        self.guildmark_ui.push_hit(
                            px + 12.0,
                            ry,
                            pw - 86.0,
                            23.0,
                            PanelAction::SelectWonder(idx),
                        );
                        let pct = w.progress_percent();
                        let status = if w.completed {
                            "STANDING ON HORIZON".to_owned()
                        } else {
                            format!("{} ({pct}%)", w.stage.display_name())
                        };
                        let l1 = format!(
                            "{} [{}] — {status}",
                            w.name,
                            w.kind.display_name()
                        );
                        draw_fitted_text(
                            batch,
                            atlas,
                            &l1,
                            px + 16.0,
                            ry + 2.5,
                            pw - 92.0,
                            0.68,
                            if w.completed { GOLD_BRIGHT } else { INK_IVORY },
                        );
                        let l2 = format!(
                            "Res {}/{} · Bit #{} · +{} MW · +{}m/d",
                            w.resources_contributed,
                            w.resources_required,
                            w.wonder_bit,
                            w.grid_mw,
                            w.daily_dividend
                        );
                        draw_fitted_text(batch, atlas, &l2, px + 16.0, ry + 11.5, pw - 92.0, 0.58, INK_MUTED);
                        draw_bar_row(
                            batch,
                            atlas,
                            px + 16.0,
                            ry + 18.5,
                            pw - 94.0,
                            2.5,
                            f32::from(pct) / 100.0,
                            f32::from(pct) / 100.0,
                            rgba(164, 126, 48, 255),
                            GOLD_BRIGHT,
                        );
                        if !w.completed {
                            self.draw_button(
                                batch,
                                atlas,
                                px + pw - 70.0,
                                ry + 6.0,
                                54.0,
                                12.0,
                                "Contribute",
                                true,
                                PanelAction::ContributeWonder(w.wonder_id),
                            );
                        }
                        ry += 25.0;
                    }
                }
                self.draw_button(
                    batch,
                    atlas,
                    px + 14.0,
                    by + bh - 16.0,
                    116.0,
                    12.0,
                    "[N] Commission Wonder",
                    true,
                    PanelAction::CommissionWonder,
                );
                let mask_txt = format!("Horizon Mask: 0x{:016x}", emp.built_wonders_mask);
                draw_fitted_text(
                    batch,
                    atlas,
                    &mask_txt,
                    px + 136.0,
                    by + bh - 13.5,
                    pw - 150.0,
                    0.62,
                    GOLD_BRIGHT,
                );
            }
        }

        draw_centered_text(
            batch,
            atlas,
            "[Tab/Left/Right] Tabs · [F] Found · [A] Era · [N] Wonder · [Enter/C] Contribute · [K/Esc] Close",
            px + pw * 0.5,
            py + ph - 11.0,
            pw - 16.0,
            0.56,
            INK_MUTED,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_button(
        &self,
        batch: &mut HudBatch,
        atlas: &HudAtlas,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        label: &str,
        highlighted: bool,
        action: PanelAction,
    ) {
        let hovered = self.cursor.0 >= x
            && self.cursor.0 <= x + w
            && self.cursor.1 >= y
            && self.cursor.1 <= y + h;
        let border = if hovered || highlighted {
            GOLD_BRIGHT
        } else {
            rgba(136, 108, 62, 200)
        };
        let fill = if hovered {
            rgba(62, 48, 30, 240)
        } else if highlighted {
            rgba(46, 36, 22, 238)
        } else {
            rgba(26, 22, 19, 232)
        };
        batch.fill(atlas, x, y, w, h, border);
        batch.fill(atlas, x + 1.0, y + 1.0, w - 2.0, h - 2.0, fill);
        draw_centered_text(
            batch,
            atlas,
            label,
            x + w * 0.5,
            y + (h - 6.0) * 0.5,
            w - 4.0,
            0.64,
            if hovered || highlighted {
                GOLD_BRIGHT
            } else {
                INK_IVORY
            },
        );
        self.guildmark_ui.push_hit(x, y, w, h, action);
    }
}

// ── Pure Drawing Primitives ──────────────────────────────────────────────────────────────────────

#[inline]
const fn rgb_a(rgb: u32, alpha: u8) -> u32 {
    rgba(
        ((rgb >> 16) & 0xFF) as u8,
        ((rgb >> 8) & 0xFF) as u8,
        (rgb & 0xFF) as u8,
        alpha,
    )
}

fn draw_frame(batch: &mut HudBatch, atlas: &HudAtlas, x: f32, y: f32, w: f32, h: f32, border: u32) {
    batch.fill(atlas, x - 1.0, y - 1.0, w + 2.0, h + 2.0, border);
    batch.fill_gradient(atlas, (x, y, w, h), IRON_TOP, IRON_BOT);
}

fn draw_sub_box(batch: &mut HudBatch, atlas: &HudAtlas, x: f32, y: f32, w: f32, h: f32, title: &str) {
    batch.fill(atlas, x, y, w, h, rgba(114, 92, 54, 170));
    batch.fill(atlas, x + 1.0, y + 1.0, w - 2.0, h - 2.0, IRON_SUB);
    draw_fitted_text(batch, atlas, title, x + 6.0, y + 3.5, w - 12.0, 0.66, GOLD_BRIGHT);
    batch.fill(atlas, x + 4.0, y + 12.0, w - 8.0, 1.0, rgba(132, 104, 58, 120));
}

#[allow(clippy::too_many_arguments)]
fn draw_scaled_text(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    text: &str,
    x: f32,
    y: f32,
    scale: f32,
    color: u32,
) {
    let start = batch.vertices.len();
    batch.text(atlas, text, x, y, color, true);
    batch.scale_since(start, x, y, scale, scale);
}

#[allow(clippy::too_many_arguments)]
fn draw_fitted_text(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    text: &str,
    x: f32,
    y: f32,
    max_w: f32,
    max_scale: f32,
    color: u32,
) {
    if text.is_empty() {
        return;
    }
    let tw = HudBatch::text_width(atlas, text).max(1.0);
    let scale = (max_w / tw).min(max_scale).max(0.45);
    draw_scaled_text(batch, atlas, text, x, y, scale, color);
}

#[allow(clippy::too_many_arguments)]
fn draw_centered_text(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    text: &str,
    cx: f32,
    y: f32,
    max_w: f32,
    max_scale: f32,
    color: u32,
) {
    if text.is_empty() {
        return;
    }
    let tw = HudBatch::text_width(atlas, text).max(1.0);
    let scale = (max_w / tw).min(max_scale).max(0.45);
    let draw_w = tw * scale;
    draw_scaled_text(batch, atlas, text, cx - draw_w * 0.5, y, scale, color);
}

fn draw_pin_marker(
    batch: &mut HudBatch,
    atlas: &HudAtlas,
    sx: f32,
    sy: f32,
    kind: PinKind,
    color: u32,
) {
    let outline = rgba(32, 22, 16, 240);
    match kind {
        PinKind::Capital => {
            batch.fill(atlas, sx - 4.0, sy - 4.0, 8.0, 8.0, outline);
            batch.fill(atlas, sx - 3.0, sy - 3.0, 6.0, 6.0, color);
            batch.fill(atlas, sx - 1.5, sy - 1.5, 3.0, 3.0, GOLD_BRIGHT);
        }
        PinKind::Wardfire => {
            batch.fill_quad(
                atlas,
                [
                    [sx, sy - 4.0],
                    [sx + 3.5, sy],
                    [sx, sy + 4.0],
                    [sx - 3.5, sy],
                ],
                outline,
            );
            batch.fill_quad(
                atlas,
                [
                    [sx, sy - 2.6],
                    [sx + 2.2, sy],
                    [sx, sy + 2.6],
                    [sx - 2.2, sy],
                ],
                color,
            );
        }
        _ => {
            batch.fill(atlas, sx - 3.0, sy - 3.0, 6.0, 6.0, outline);
            batch.fill(atlas, sx - 2.0, sy - 2.0, 4.0, 4.0, color);
        }
    }
}
