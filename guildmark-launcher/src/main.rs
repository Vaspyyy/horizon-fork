//! Guildmark Launcher — layered dark-fantasy RPG desktop launcher (`gpui-fast`)
//! fusing PunyPumpkin (supervised local `127.0.0.1` sidecar) + PunyHorizon (Vulkan client)
//! + 1-click encrypted Co-Op (`horizon-friends`).

mod audio;
mod chronicle;
mod coop;
mod sidecar;
mod theme;

use std::io::{BufRead, Write};
use std::process::Child;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, App, Bounds, ClickEvent, ClipboardItem, Context, FocusHandle, FontWeight,
    KeyDownEvent, ObjectFit, SharedString, Window, WindowBounds, WindowOptions, div, img,
    prelude::*, px, size,
};

use audio::LauncherAudio;
use chronicle::{ChronicleMeta, LauncherStore};
use coop::{CoopGuestBridge, CoopHost, CoopHostSnapshot};
use sidecar::RunningSidecar;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Drawer {
    None,
    Chronicles,
    NewChronicle,
    Coop,
    Settings,
    Profile,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TextField {
    None,
    NewName,
    NewSeed,
    JoinCode,
    PlayerName,
}

enum BgEvent {
    SidecarPrewarmed {
        slug: String,
        result: Result<RunningSidecar, String>,
    },
    GuestJoined {
        result: Result<(CoopGuestBridge, String), String>,
    },
}

struct GuildmarkLauncher {
    store: LauncherStore,
    audio: LauncherAudio,
    sidecar: Option<RunningSidecar>,
    sidecar_warming: Option<String>,
    coop_host: Option<CoopHost>,
    coop_snapshot: Option<CoopHostSnapshot>,
    coop_bridge: Option<CoopGuestBridge>,
    game_child: Option<Child>,
    drawer: Drawer,
    active_field: TextField,
    focus: FocusHandle,
    // Editable form buffers
    new_name: String,
    new_seed: String,
    new_gamemode: &'static str,
    new_wonders_all: bool,
    join_code: String,
    player_name_buf: String,
    // Ephemeral toast & error banner (quiet at rest)
    notice_line: Option<String>,
    error_line: Option<String>,
    joining_coop: bool,
    tx: Sender<BgEvent>,
    rx: Receiver<BgEvent>,
}

impl GuildmarkLauncher {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = LauncherStore::load();
        let audio = LauncherAudio::new(
            store.settings.guildmark_assets_dir.clone(),
            store.settings.music_enabled,
            store.settings.sfx_enabled,
        );
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let (tx, rx) = mpsc::channel();
        let player_name_buf = store.identity.player_name.clone();

        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            if this.update(cx, |this, cx| this.poll_background(cx)).is_err() {
                break;
            }
        })
        .detach();

        let mut this = Self {
            store,
            audio,
            sidecar: None,
            sidecar_warming: None,
            coop_host: None,
            coop_snapshot: None,
            coop_bridge: None,
            game_child: None,
            drawer: Drawer::None,
            active_field: TextField::None,
            focus,
            new_name: String::from("Frontier Chronicle"),
            new_seed: format!("{}", epoch_seed()),
            new_gamemode: "Creative",
            new_wonders_all: false,
            join_code: String::new(),
            player_name_buf,
            notice_line: None,
            error_line: None,
            joining_coop: false,
            tx,
            rx,
        };

        if this.store.settings.prewarm_sidecar {
            this.start_prewarm_active();
        }
        this
    }

    fn poll_background(&mut self, cx: &mut Context<Self>) {
        let mut dirty = false;

        while let Ok(ev) = self.rx.try_recv() {
            dirty = true;
            match ev {
                BgEvent::SidecarPrewarmed { slug, result } => {
                    if self.sidecar_warming.as_deref() == Some(slug.as_str()) {
                        self.sidecar_warming = None;
                    }
                    let is_current = self.store.active().is_some_and(|c| c.slug == slug);
                    match result {
                        Ok(sc) if is_current => {
                            self.error_line = None;
                            self.sidecar = Some(sc);
                        }
                        Ok(sc) => {
                            sc.stop();
                        }
                        Err(err) => {
                            self.error_line = Some(err);
                        }
                    }
                }
                BgEvent::GuestJoined { result } => {
                    self.joining_coop = false;
                    match result {
                        Ok((bridge, target)) => {
                            let mode = if bridge.direct {
                                "Direct"
                            } else {
                                "Relayed"
                            };
                            self.notice_line =
                                Some(format!("Joined Co-Op realm ({mode}) — entering..."));
                            self.error_line = None;
                            self.coop_bridge = Some(bridge);
                            self.launch_client_to(&target);
                        }
                        Err(err) => {
                            self.error_line = Some(err);
                        }
                    }
                }
            }
        }

        if let Some(host) = self.coop_host.as_mut() {
            let snap = host.poll_snapshot();
            let changed = self.coop_snapshot.as_ref().is_none_or(|prev| {
                prev.invite_code != snap.invite_code
                    || prev.guest_sessions != snap.guest_sessions
                    || prev.reach_summary != snap.reach_summary
            });
            if changed {
                self.coop_snapshot = Some(snap);
                dirty = true;
            }
        }

        if let Some(child) = self.game_child.as_mut()
            && !matches!(child.try_wait(), Ok(None))
        {
            self.game_child = None;
            self.coop_bridge = None;
            self.notice_line = None;
            if self.store.settings.music_enabled {
                self.audio.set_music(true);
            }
            dirty = true;
        }

        if let Some(sc) = self.sidecar.as_mut()
            && !sc.is_alive()
        {
            self.sidecar = None;
            if self.coop_host.is_some() {
                self.stop_coop_host();
            }
            dirty = true;
        }

        if dirty {
            cx.notify();
        }
    }

    fn start_prewarm_active(&mut self) {
        let Some(meta) = self.store.active().cloned() else {
            return;
        };
        if self.sidecar.as_ref().is_some_and(|s| s.slug == meta.slug) {
            return;
        }
        if self.sidecar_warming.as_deref() == Some(meta.slug.as_str()) {
            return;
        }
        if let Some(old) = self.sidecar.take() {
            self.stop_coop_host();
            old.stop();
        }
        let chronicle_dir = self.store.chronicle_dir(&meta.slug);
        let settings = self.store.settings.clone();
        let slug = meta.slug.clone();
        let tx = self.tx.clone();
        self.sidecar_warming = Some(slug.clone());

        let _ = std::thread::Builder::new()
            .name("guildmark-sidecar-prewarm".into())
            .spawn(move || {
                let result = sidecar::spawn_sidecar(&chronicle_dir, &meta, &settings);
                let _ = tx.send(BgEvent::SidecarPrewarmed { slug, result });
            });
    }

    fn ensure_sidecar_for_active(&mut self) -> Result<u16, String> {
        let Some(meta) = self.store.active().cloned() else {
            return Err("No active Chronicle selected.".to_owned());
        };
        if let Some(sc) = self.sidecar.as_mut()
            && sc.slug == meta.slug
            && sc.is_alive()
        {
            return Ok(sc.port);
        }
        if let Some(old) = self.sidecar.take() {
            self.stop_coop_host();
            old.stop();
        }
        let dir = self.store.chronicle_dir(&meta.slug);
        let sc = sidecar::spawn_sidecar(&dir, &meta, &self.store.settings)?;
        let port = sc.port;
        self.sidecar = Some(sc);
        Ok(port)
    }

    fn launch_client_to(&mut self, target_addr: &str) {
        let Some(meta) = self.store.active().cloned() else {
            self.error_line = Some("No Chronicle selected.".to_owned());
            return;
        };
        let dir = self.store.chronicle_dir(&meta.slug);
        match sidecar::spawn_horizon_client(
            &dir,
            target_addr,
            &self.store.settings,
            &self.store.identity,
        ) {
            Ok(child) => {
                self.store.touch_last_played(&meta.slug);
                self.game_child = Some(child);
                self.audio.set_music(false);
                self.error_line = None;
                self.drawer = Drawer::None;
                self.active_field = TextField::None;
            }
            Err(err) => {
                self.error_line = Some(err);
            }
        }
    }

    fn action_continue(&mut self, cx: &mut Context<Self>) {
        self.audio.play_ui("seal1");
        self.error_line = None;
        let name = self
            .store
            .active()
            .map_or_else(|| "realm".to_owned(), |c| c.name.clone());
        match self.ensure_sidecar_for_active() {
            Ok(port) => {
                let target = format!("127.0.0.1:{port}");
                self.notice_line = Some(format!("Entering {name}..."));
                self.launch_client_to(&target);
            }
            Err(err) => {
                self.error_line = Some(err);
            }
        }
        cx.notify();
    }

    fn action_create_and_launch(&mut self, cx: &mut Context<Self>) {
        self.audio.play_ui("seal1");
        let wonders = if self.new_wonders_all { 0x1F } else { 0 };
        let meta = self.store.create_chronicle(
            &self.new_name,
            &self.new_seed,
            self.new_gamemode,
            wonders,
        );
        self.new_seed = format!("{}", epoch_seed().wrapping_add(17));
        self.notice_line = Some(format!("Forged '{}' — entering...", meta.name));
        self.action_continue(cx);
    }

    fn action_start_coop_host(&mut self, cx: &mut Context<Self>) {
        self.audio.play_ui("select1");
        self.error_line = None;
        match self.ensure_sidecar_for_active() {
            Ok(port) => {
                self.stop_coop_host();
                match CoopHost::start(port, horizon_friends::host::DEFAULT_PORT) {
                    Ok(mut host) => {
                        let snap = host.poll_snapshot();
                        self.coop_snapshot = Some(snap);
                        self.coop_host = Some(host);
                        self.notice_line = Some("Co-Op lantern lit — minting invite...".to_owned());
                    }
                    Err(err) => self.error_line = Some(err),
                }
            }
            Err(err) => self.error_line = Some(err),
        }
        cx.notify();
    }

    fn stop_coop_host(&mut self) {
        if let Some(host) = self.coop_host.take() {
            host.stop();
        }
        self.coop_snapshot = None;
    }

    fn action_join_coop(&mut self, cx: &mut Context<Self>) {
        if self.joining_coop {
            return;
        }
        let code = self.join_code.trim().to_owned();
        if code.is_empty() {
            self.error_line = Some("Paste or enter a friend's invite code first.".to_owned());
            cx.notify();
            return;
        }
        self.audio.play_ui("seal1");
        self.joining_coop = true;
        self.error_line = None;
        self.notice_line = Some("Connecting to friend's realm...".to_owned());
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new()
            .name("guildmark-coop-join".into())
            .spawn(move || {
                let result = CoopGuestBridge::connect(&code).map(|bridge| {
                    let target = bridge.target_addr();
                    (bridge, target)
                });
                let _ = tx.send(BgEvent::GuestJoined { result });
            });
        cx.notify();
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.key == "escape" {
            if self.drawer != Drawer::None {
                self.audio.play_ui("close1");
                self.drawer = Drawer::None;
                self.active_field = TextField::None;
                cx.notify();
            }
            return;
        }
        if self.active_field == TextField::None {
            return;
        }
        let is_cmd = k.modifiers.control || k.modifiers.platform;
        if is_cmd && k.key.eq_ignore_ascii_case("v") {
            let pasted = cx
                .read_from_clipboard()
                .and_then(|c| c.text())
                .or_else(|| coop::read_from_clipboard().ok());
            if let Some(text) = pasted {
                self.active_buffer_mut().push_str(text.trim());
                self.sync_active_buffer();
                cx.notify();
            }
            return;
        }
        match k.key.as_str() {
            "backspace" => {
                self.active_buffer_mut().pop();
                self.sync_active_buffer();
                cx.notify();
            }
            "enter" => match self.active_field {
                TextField::NewName | TextField::NewSeed => self.action_create_and_launch(cx),
                TextField::JoinCode => self.action_join_coop(cx),
                TextField::PlayerName => {
                    self.active_field = TextField::None;
                    cx.notify();
                }
                TextField::None => {}
            },
            _ => {
                if !is_cmd
                    && let Some(ch) = k.key_char.as_deref()
                    && !ch.chars().any(char::is_control)
                {
                    let buf = self.active_buffer_mut();
                    if buf.len() < 160 {
                        buf.push_str(ch);
                        self.sync_active_buffer();
                        cx.notify();
                    }
                }
            }
        }
    }

    fn active_buffer_mut(&mut self) -> &mut String {
        match self.active_field {
            TextField::NewName => &mut self.new_name,
            TextField::NewSeed => &mut self.new_seed,
            TextField::JoinCode => &mut self.join_code,
            TextField::PlayerName => &mut self.player_name_buf,
            TextField::None => &mut self.join_code,
        }
    }

    fn sync_active_buffer(&mut self) {
        if self.active_field == TextField::PlayerName {
            let clean = self.player_name_buf.trim();
            if !clean.is_empty() {
                self.store.identity.player_name = clean.chars().take(16).collect();
                self.store.save_identity();
            }
        }
    }

    fn toggle_drawer(&mut self, target: Drawer, cx: &mut Context<Self>) {
        if self.drawer == target {
            self.audio.play_ui("close1");
            self.drawer = Drawer::None;
            self.active_field = TextField::None;
        } else {
            self.audio.play_ui("open1");
            self.drawer = target;
            self.active_field = match target {
                Drawer::NewChronicle => TextField::NewName,
                Drawer::Coop => TextField::JoinCode,
                Drawer::Profile => TextField::PlayerName,
                _ => TextField::None,
            };
        }
        cx.notify();
    }

    /// Minimal unified dark-obsidian & tarnished-bronze utility strip floating top-right
    /// (zero floating rectangular web chips or full-width navbar).
    fn render_corner_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .absolute()
            .top(px(18.0))
            .right(px(24.0))
            .bg(theme::obsidian_glass())
            .border_1()
            .border_color(theme::gold_hairline())
            .px(px(4.0))
            .py(px(3.0))
            .flex()
            .items_center()
            .child(self.corner_strip_item(
                "util-chronicles",
                "CHRONICLES",
                self.drawer == Drawer::Chronicles,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_drawer(Drawer::Chronicles, cx);
                }),
            ))
            .child(div().w(px(1.0)).h(px(14.0)).bg(theme::gold_hairline()))
            .child(self.corner_strip_item(
                "util-settings",
                "SETTINGS",
                self.drawer == Drawer::Settings,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_drawer(Drawer::Settings, cx);
                }),
            ))
            .child(div().w(px(1.0)).h(px(14.0)).bg(theme::gold_hairline()))
            .child(self.corner_strip_item(
                "util-music",
                if self.store.settings.music_enabled {
                    "AUDIO"
                } else {
                    "MUTED"
                },
                !self.store.settings.music_enabled,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.audio.play_ui("hover1");
                    this.store.settings.music_enabled = !this.store.settings.music_enabled;
                    this.store.save_settings();
                    if this.game_child.is_none() {
                        this.audio.set_music(this.store.settings.music_enabled);
                    }
                    cx.notify();
                }),
            ))
            .child(div().w(px(1.0)).h(px(14.0)).bg(theme::gold_hairline()))
            .child(self.corner_strip_item(
                "util-profile",
                &self.store.identity.player_name.to_uppercase(),
                self.drawer == Drawer::Profile,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_drawer(Drawer::Profile, cx);
                }),
            ))
            .into_any_element()
    }

    fn corner_strip_item(
        &self,
        id: &'static str,
        label: &str,
        highlighted: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let label: SharedString = label.to_owned().into();
        div()
            .id(id)
            .px(px(12.0))
            .py(px(5.0))
            .font_family(theme::FONT_DISPLAY)
            .text_size(px(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if highlighted {
                theme::gold_bright()
            } else {
                theme::parchment_light()
            })
            .cursor_pointer()
            .hover(|s| s.bg(theme::hover_slate_wash()).text_color(theme::gold_bright()))
            .on_click(on_click)
            .child(label)
            .into_any_element()
    }

    fn corner_btn(
        &self,
        id: &'static str,
        label: &str,
        active: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let label: SharedString = label.to_owned().into();
        div()
            .id(id)
            .px(px(12.0))
            .py(px(6.0))
            .bg(if active {
                theme::obsidian_hover()
            } else {
                theme::obsidian_glass()
            })
            .border_1()
            .border_color(if active {
                theme::gold_border()
            } else {
                theme::gold_hairline()
            })
            .font_family(theme::FONT_UI)
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if active {
                theme::gold_bright()
            } else {
                theme::parchment_light()
            })
            .cursor_pointer()
            .hover(|s| s.bg(theme::obsidian_hover()).border_color(theme::gold_border()))
            .on_click(on_click)
            .child(label)
            .into_any_element()
    }

    /// Asymmetric left-rail Guild Charter banner with separated raster layers:
    /// `charter_banner.png` -> `logo.png` -> `parchment_card.png` + `crest_emblem.png`
    /// -> `btn_continue_plaque.png` + `wax_seal.png` -> `btn_secondary_plaque.png` × 2.
    fn render_charter_rail(&self, cx: &mut Context<Self>) -> AnyElement {
        let art = theme::art();

        div()
            .absolute()
            .left(px(34.0))
            .top(px(0.0))
            .w(px(366.0))
            .h(px(724.0))
            // Layer 1A: Separate dark matte woven swallowtail banner PNG
            .child(
                img(art.charter_banner.clone())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Fill),
            )
            // Layer 1B: Charter contents nested cleanly inside the bronze trim
            .child(
                div()
                    .relative()
                    .size_full()
                    .px(px(24.0))
                    .pt(px(26.0))
                    .pb(px(72.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(13.0))
                    // 1. Guildmark burnished-gold wordmark + quiet display serif subtitle
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(5.0))
                            .child(
                                img(art.logo.clone())
                                    .w(px(286.0))
                                    .h(px(62.0))
                                    .object_fit(ObjectFit::Contain),
                            )
                            .child(
                                div()
                                    .font_family(theme::FONT_DISPLAY)
                                    .text_size(px(10.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::gold_muted())
                                    .child("A  G U I L D  R P G   ·   S O L O  &  C O - O P"),
                            ),
                    )
                    // 2. Diegetic antique parchment Chronicle folio + region heraldry crest
                    .child(self.render_parchment_folio(cx))
                    // 3. Sculpted crimson primary CONTINUE plaque with proud stamped wax seal
                    .child(self.render_continue_plaque(cx))
                    // 4. Two quieter forged-iron secondary action plaques
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(7.0))
                            .child(self.render_secondary_plaque(
                                "cta-new-chronicle",
                                "NEW CHRONICLE",
                                false,
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.toggle_drawer(Drawer::NewChronicle, cx);
                                }),
                            ))
                            .child(self.render_secondary_plaque(
                                "cta-coop",
                                if self.coop_host.is_some() {
                                    "CO-OP LIVE"
                                } else {
                                    "CO-OP REALM"
                                },
                                self.coop_host.is_some(),
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.toggle_drawer(Drawer::Coop, cx);
                                }),
                            )),
                    )
                    // 5. Ephemeral notice or error whisper (completely invisible during calm idle)
                    .when_some(self.error_line.as_ref(), |el, err| {
                        el.child(
                            div()
                                .px(px(10.0))
                                .font_family(theme::FONT_UI)
                                .text_size(px(11.0))
                                .text_color(theme::crimson_text())
                                .child(SharedString::from(err.clone())),
                        )
                    })
                    .when(self.error_line.is_none(), |el| {
                        el.when_some(self.notice_line.as_ref(), |el, msg| {
                            el.child(
                                div()
                                    .px(px(10.0))
                                    .font_family(theme::FONT_SERIF)
                                    .text_size(px(11.5))
                                    .text_color(theme::gold_bright())
                                    .child(SharedString::from(msg.clone())),
                            )
                        })
                    }),
            )
            .into_any_element()
    }

    fn render_parchment_folio(&self, cx: &mut Context<Self>) -> AnyElement {
        let art = theme::art();
        let active = self.store.active();

        let title: SharedString = active
            .map_or_else(|| "Uncharted Realm".to_owned(), |c| c.name.clone())
            .into();
        let region: SharedString = active
            .map_or_else(|| "Heartland".to_owned(), |c| c.spawn_region.clone())
            .into();
        let era: SharedString = active
            .map_or("Era I — The First Watch", ChronicleMeta::era_title)
            .into();
        let lore: SharedString = active
            .map_or(
                "Rolling river vales and ancient wardfires watching over the eastern road.",
                ChronicleMeta::region_lore,
            )
            .into();

        let (party_label, party_live) = if let Some(snap) = self.coop_snapshot.as_ref() {
            (
                SharedString::from(format!("Co-Op Live · {} online", snap.guest_sessions + 1)),
                true,
            )
        } else {
            let gm = active.map_or("Creative", |c| c.gamemode.as_str());
            (SharedString::from(format!("Solo · {gm}")), false)
        };

        div()
            .id("parchment-chronicle-folio")
            .relative()
            .w(px(312.0))
            .h(px(200.0))
            .cursor_pointer()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_drawer(Drawer::Chronicles, cx);
            }))
            // Separate deckled antique parchment PNG layer
            .child(
                img(art.parchment_card.clone())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Fill),
            )
            // Folio typography in warm dark sepia ink
            .child(
                div()
                    .relative()
                    .size_full()
                    .px(px(18.0))
                    .py(px(15.0))
                    .flex()
                    .flex_col()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(12.0))
                            // Separate transparent heraldry crest PNG
                            .child(
                                img(art.crest_emblem.clone())
                                    .w(px(62.0))
                                    .h(px(81.0))
                                    .object_fit(ObjectFit::Contain),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.0))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .font_family(theme::FONT_UI)
                                                    .text_size(px(9.0))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme::ink_muted())
                                                    .child("CHRONICLE"),
                                            )
                                            .child(
                                                div()
                                                    .font_family(theme::FONT_UI)
                                                    .text_size(px(9.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::ink_crimson())
                                                    .child("Switch ›"),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(theme::FONT_DISPLAY)
                                            .text_size(px(16.5))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::ink_dark())
                                            .child(title),
                                    )
                                    .child(div().w_full().h(px(1.0)).my(px(2.0)).bg(theme::ink_rule()))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .font_family(theme::FONT_UI)
                                                    .text_size(px(9.5))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(theme::ink_muted())
                                                    .child("REGION"),
                                            )
                                            .child(
                                                div()
                                                    .font_family(theme::FONT_SERIF)
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme::ink_dark())
                                                    .child(region),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(theme::FONT_SERIF)
                                            .text_size(px(11.0))
                                            .text_color(theme::ink_body())
                                            .child(era),
                                    )
                                    .child(
                                        div()
                                            .font_family(theme::FONT_UI)
                                            .text_size(px(10.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if party_live {
                                                theme::ink_crimson()
                                            } else {
                                                theme::ink_muted()
                                            })
                                            .child(party_label),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .pt(px(6.0))
                            .border_t_1()
                            .border_color(theme::ink_rule())
                            .font_family(theme::FONT_SERIF)
                            .italic()
                            .text_size(px(10.5))
                            .text_color(theme::ink_muted())
                            .child(lore),
                    ),
            )
            .into_any_element()
    }

    fn render_continue_plaque(&self, cx: &mut Context<Self>) -> AnyElement {
        let art = theme::art();
        let label = if self.game_child.is_some() {
            "IN REALM"
        } else {
            "C O N T I N U E"
        };

        div()
            .id("cta-continue")
            .relative()
            .w(px(316.0))
            .h(px(76.0))
            .cursor_pointer()
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.action_continue(cx);
            }))
            // Separate oxblood leather & chamfered bronze primary button plaque PNG
            .child(
                img(art.btn_continue.clone())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Fill),
            )
            // Subtle inner ember hover wash strictly within the inner leather recess
            .child(
                div()
                    .absolute()
                    .left(px(34.0))
                    .right(px(34.0))
                    .top(px(15.0))
                    .bottom(px(15.0))
                    .hover(|s| s.bg(theme::hover_warm_wash())),
            )
            // Engraved display serif label centered cleanly to the right of the wax seal
            .child(
                div()
                    .relative()
                    .size_full()
                    .pl(px(34.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_family(theme::FONT_DISPLAY)
                    .text_size(px(20.0))
                    .font_weight(FontWeight::EXTRA_BOLD)
                    .text_color(theme::parchment_light())
                    .hover(|s| s.text_color(theme::gold_bright()))
                    .child(label),
            )
            // Separate sculpted crimson wax seal PNG floating slightly proud over the left bezel
            .child(
                img(art.wax_seal.clone())
                    .absolute()
                    .left(px(-6.0))
                    .top(px(1.0))
                    .w(px(72.0))
                    .h(px(74.0))
                    .object_fit(ObjectFit::Contain),
            )
            .into_any_element()
    }

    fn render_secondary_plaque(
        &self,
        id: &'static str,
        label: &'static str,
        ember_active: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let art = theme::art();

        div()
            .id(id)
            .relative()
            .w(px(252.0))
            .h(px(58.0))
            .cursor_pointer()
            .on_click(on_click)
            // Separate forged charcoal-iron & gunmetal secondary button plaque PNG
            .child(
                img(art.btn_secondary.clone())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Fill),
            )
            // Quiet inner hover tint
            .child(
                div()
                    .absolute()
                    .left(px(18.0))
                    .right(px(18.0))
                    .top(px(10.0))
                    .bottom(px(10.0))
                    .hover(|s| s.bg(theme::hover_slate_wash())),
            )
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(8.0))
                    .when(ember_active, |el| {
                        el.child(
                            div()
                                .w(px(7.0))
                                .h(px(7.0))
                                .rounded(px(4.0))
                                .bg(theme::ember_glow()),
                        )
                    })
                    .child(
                        div()
                            .font_family(theme::FONT_DISPLAY)
                            .text_size(px(12.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(if ember_active {
                                theme::gold_bright()
                            } else {
                                theme::parchment_light()
                            })
                            .hover(|s| s.text_color(theme::gold_bright()))
                            .child(label),
                    ),
            )
            .into_any_element()
    }

    /// Quiet floating bottom-right Co-Op lantern badge (rendered ONLY while Co-Op hosting is live).
    fn render_coop_lantern_badge(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let snap = self.coop_snapshot.as_ref()?;
        let code_display: SharedString = snap
            .invite_code
            .as_ref()
            .map_or_else(
                || "Opening Co-Op lantern...".to_owned(),
                |c| {
                    if c.len() > 34 {
                        format!("{}…{}", &c[..18], &c[c.len() - 10..])
                    } else {
                        c.clone()
                    }
                },
            )
            .into();
        let guests: SharedString = format!("{} friend(s) connected", snap.guest_sessions).into();
        let copy_code = snap.invite_code.clone();

        Some(
            div()
                .absolute()
                .bottom(px(22.0))
                .right(px(24.0))
                .w(px(330.0))
                .p(px(14.0))
                .bg(theme::obsidian_drawer())
                .border_1()
                .border_color(theme::gold_border())
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(7.0))
                                .child(
                                    div()
                                        .w(px(7.0))
                                        .h(px(7.0))
                                        .rounded(px(4.0))
                                        .bg(theme::ember_glow()),
                                )
                                .child(
                                    div()
                                        .font_family(theme::FONT_DISPLAY)
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::gold_bright())
                                        .child("CO-OP REALM LIVE"),
                                ),
                        )
                        .child(
                            div()
                                .font_family(theme::FONT_UI)
                                .text_size(px(10.5))
                                .text_color(theme::pewter())
                                .child(guests),
                        ),
                )
                .child(
                    div()
                        .px(px(10.0))
                        .py(px(6.0))
                        .bg(theme::obsidian_well())
                        .border_1()
                        .border_color(theme::gold_hairline())
                        .font_family(theme::FONT_UI)
                        .text_size(px(11.5))
                        .text_color(theme::parchment_light())
                        .child(code_display),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .when_some(copy_code, |el, code| {
                            el.child(self.corner_btn(
                                "lantern-copy-code",
                                "Copy Invite",
                                true,
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.audio.play_ui("select1");
                                    cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                                    let _ = coop::copy_to_clipboard(&code);
                                    this.notice_line = Some("Invite code copied.".to_owned());
                                    cx.notify();
                                }),
                            ))
                        })
                        .child(self.corner_btn(
                            "lantern-stop-coop",
                            "End Host",
                            false,
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.audio.play_ui("close1");
                                this.stop_coop_host();
                                this.notice_line = None;
                                cx.notify();
                            }),
                        )),
                )
                .into_any_element(),
        )
    }

    fn render_drawer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.drawer == Drawer::None {
            return None;
        }
        let (title, body) = match self.drawer {
            Drawer::Chronicles => ("CHRONICLES", self.drawer_chronicles(cx)),
            Drawer::NewChronicle => ("NEW CHRONICLE", self.drawer_new_chronicle(cx)),
            Drawer::Coop => ("CO-OP REALM", self.drawer_coop(cx)),
            Drawer::Settings => ("SETTINGS & REALM", self.drawer_settings(cx)),
            Drawer::Profile => ("ADVENTURER", self.drawer_profile(cx)),
            Drawer::None => return None,
        };

        Some(
            div()
                .absolute()
                .inset_0()
                .bg(theme::modal_dim())
                .flex()
                .justify_end()
                .child(
                    div()
                        .w(px(436.0))
                        .h_full()
                        .bg(theme::obsidian_drawer())
                        .border_l_2()
                        .border_color(theme::gold_border())
                        .p(px(26.0))
                        .flex()
                        .flex_col()
                        .gap(px(18.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .pb(px(12.0))
                                .border_b_1()
                                .border_color(theme::gold_hairline())
                                .child(
                                    div()
                                        .font_family(theme::FONT_DISPLAY)
                                        .text_size(px(17.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme::gold_bright())
                                        .child(title),
                                )
                                .child(self.corner_btn(
                                    "drawer-close",
                                    "Close",
                                    false,
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.audio.play_ui("close1");
                                        this.drawer = Drawer::None;
                                        this.active_field = TextField::None;
                                        cx.notify();
                                    }),
                                )),
                        )
                        .child(body),
                )
                .into_any_element(),
        )
    }

    fn text_input_box(
        &self,
        id: &'static str,
        label: &'static str,
        value: &str,
        placeholder: &'static str,
        field: TextField,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focused = self.active_field == field;
        let shown: SharedString = if value.is_empty() {
            if focused {
                "|".to_owned().into()
            } else {
                placeholder.into()
            }
        } else if focused {
            format!("{value}|").into()
        } else {
            value.to_owned().into()
        };

        div()
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(
                div()
                    .font_family(theme::FONT_UI)
                    .text_size(px(10.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme::gold_muted())
                    .child(label),
            )
            .child(
                div()
                    .id(id)
                    .w_full()
                    .px(px(12.0))
                    .py(px(9.0))
                    .bg(theme::obsidian_well())
                    .border_1()
                    .border_color(if focused {
                        theme::gold_bright()
                    } else {
                        theme::gold_hairline()
                    })
                    .font_family(theme::FONT_UI)
                    .text_size(px(13.0))
                    .text_color(if value.is_empty() && !focused {
                        theme::pewter()
                    } else {
                        theme::parchment_light()
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.active_field = field;
                        window.focus(&this.focus, cx);
                        cx.notify();
                    }))
                    .child(shown),
            )
            .into_any_element()
    }

    fn drawer_chronicles(&self, cx: &mut Context<Self>) -> AnyElement {
        let active_slug = self.store.settings.active_chronicle.as_deref();
        let mut list = div().flex().flex_col().gap(px(10.0));

        for (idx, meta) in self.store.chronicles.iter().enumerate() {
            let is_active = Some(meta.slug.as_str()) == active_slug;
            let slug = meta.slug.clone();
            let slug_remake = meta.slug.clone();
            let card_id: SharedString = format!("chronicle-card-{idx}").into();
            let remake_id: SharedString = format!("chronicle-remake-{idx}").into();
            list = list.child(self.chronicle_card(
                meta,
                is_active,
                card_id,
                remake_id,
                slug,
                slug_remake,
                cx,
            ));
        }

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(list)
            .child(self.corner_btn(
                "chronicles-new-btn",
                "+ Forge New Chronicle",
                true,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.drawer = Drawer::NewChronicle;
                    this.active_field = TextField::NewName;
                    this.audio.play_ui("select1");
                    cx.notify();
                }),
            ))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn chronicle_card(
        &self,
        meta: &ChronicleMeta,
        is_active: bool,
        card_id: SharedString,
        remake_id: SharedString,
        slug: String,
        slug_remake: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title: SharedString = meta.name.clone().into();
        let primary_meta: SharedString = format!(
            "{}  ·  {}  ·  {}",
            meta.spawn_region,
            meta.gamemode,
            meta.last_played_label()
        )
        .into();
        let tech_meta: SharedString =
            format!("Seed {}  ·  Worldgen V{}", meta.seed, meta.worldgen_version).into();

        div()
            .id(card_id)
            .p(px(13.0))
            .bg(if is_active {
                theme::obsidian_hover()
            } else {
                theme::obsidian_well()
            })
            .border_1()
            .border_color(if is_active {
                theme::gold_border()
            } else {
                theme::gold_hairline()
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.audio.play_ui("select1");
                this.store.select_chronicle(&slug);
                if this.store.settings.prewarm_sidecar {
                    this.start_prewarm_active();
                }
                cx.notify();
            }))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(
                        div()
                            .font_family(theme::FONT_DISPLAY)
                            .text_size(px(14.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(if is_active {
                                theme::gold_bright()
                            } else {
                                theme::parchment_light()
                            })
                            .child(title),
                    )
                    .child(
                        div()
                            .font_family(theme::FONT_SERIF)
                            .text_size(px(11.5))
                            .text_color(theme::parchment_light())
                            .child(primary_meta),
                    )
                    .child(
                        div()
                            .font_family(theme::FONT_UI)
                            .text_size(px(10.5))
                            .text_color(theme::pewter())
                            .child(tech_meta),
                    ),
            )
            .child(
                div()
                    .id(remake_id)
                    .px(px(10.0))
                    .py(px(5.0))
                    .bg(theme::obsidian())
                    .border_1()
                    .border_color(theme::gold_hairline())
                    .font_family(theme::FONT_UI)
                    .text_size(px(10.5))
                    .text_color(theme::pewter())
                    .hover(|s| {
                        s.border_color(theme::ember_glow())
                            .text_color(theme::ember_glow())
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.audio.play_ui("select1");
                        if let Some(old) = this.sidecar.take() {
                            this.stop_coop_host();
                            old.stop();
                        }
                        this.store.remake_chronicle(&slug_remake);
                        this.notice_line =
                            Some("Terrain & LOD cache reset (same seed preserved).".to_owned());
                        if this.store.settings.prewarm_sidecar {
                            this.start_prewarm_active();
                        }
                        cx.notify();
                    }))
                    .child("Remake"),
            )
            .into_any_element()
    }

    fn drawer_new_chronicle(&self, cx: &mut Context<Self>) -> AnyElement {
        let art = theme::art();
        div()
            .flex()
            .flex_col()
            .gap(px(15.0))
            .child(self.text_input_box(
                "input-new-name",
                "CHRONICLE NAME",
                &self.new_name,
                "e.g. Heartland Chronicle",
                TextField::NewName,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.0))
                    .child(div().flex_1().child(self.text_input_box(
                        "input-new-seed",
                        "WORLD SEED",
                        &self.new_seed,
                        "Numeric or text seed",
                        TextField::NewSeed,
                        cx,
                    )))
                    .child(self.corner_btn(
                        "btn-rand-seed",
                        "Randomize",
                        false,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.audio.play_ui("hover1");
                            this.new_seed = format!("{}", epoch_seed());
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_family(theme::FONT_UI)
                            .text_size(px(12.0))
                            .text_color(theme::parchment_light())
                            .child("Gamemode"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(self.corner_btn(
                                "gm-creative",
                                "Creative",
                                self.new_gamemode == "Creative",
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.new_gamemode = "Creative";
                                    cx.notify();
                                }),
                            ))
                            .child(self.corner_btn(
                                "gm-survival",
                                "Survival",
                                self.new_gamemode == "Survival",
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.new_gamemode = "Survival";
                                    cx.notify();
                                }),
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_family(theme::FONT_UI)
                            .text_size(px(12.0))
                            .text_color(theme::parchment_light())
                            .child("Era V Horizon Wonders"),
                    )
                    .child(self.corner_btn(
                        "toggle-wonders",
                        if self.new_wonders_all {
                            "All 5 Built"
                        } else {
                            "Era I (Fresh)"
                        },
                        self.new_wonders_all,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.new_wonders_all = !this.new_wonders_all;
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .id("btn-forge-chronicle")
                    .relative()
                    .mt(px(6.0))
                    .w(px(330.0))
                    .h(px(74.0))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.action_create_and_launch(cx);
                    }))
                    .child(
                        img(art.btn_continue.clone())
                            .absolute()
                            .inset_0()
                            .size_full()
                            .object_fit(ObjectFit::Fill),
                    )
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family(theme::FONT_DISPLAY)
                            .text_size(px(16.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::parchment_light())
                            .hover(|s| s.text_color(theme::gold_bright()))
                            .child("FORGE & ENTER"),
                    ),
            )
            .into_any_element()
    }

    fn drawer_coop(&self, cx: &mut Context<Self>) -> AnyElement {
        let host_active = self.coop_host.is_some();
        let invite_code = self
            .coop_snapshot
            .as_ref()
            .and_then(|s| s.invite_code.clone());
        let reach_text: SharedString = self
            .coop_snapshot
            .as_ref()
            .map_or_else(
                || {
                    "Light the Co-Op lantern to share your active Chronicle over encrypted peer-to-peer."
                        .to_owned()
                },
                |s| format!("{} ({} friend(s))", s.reach_summary, s.guest_sessions),
            )
            .into();

        div()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(
                div()
                    .p(px(14.0))
                    .bg(theme::obsidian_well())
                    .border_1()
                    .border_color(theme::gold_hairline())
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .font_family(theme::FONT_DISPLAY)
                            .text_size(px(13.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::gold_bright())
                            .child("HOST ACTIVE CHRONICLE"),
                    )
                    .child(
                        div()
                            .font_family(theme::FONT_UI)
                            .text_size(px(11.5))
                            .text_color(theme::pewter())
                            .child(reach_text),
                    )
                    .when_some(invite_code.clone(), |el, code| {
                        el.child(
                            div()
                                .p(px(10.0))
                                .bg(theme::obsidian())
                                .border_1()
                                .border_color(theme::gold_border())
                                .font_family(theme::FONT_UI)
                                .text_size(px(12.0))
                                .text_color(theme::parchment_light())
                                .child(SharedString::from(code)),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(self.corner_btn(
                                "coop-host-toggle",
                                if host_active {
                                    "End Hosting"
                                } else {
                                    "Host Realm"
                                },
                                !host_active,
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    if this.coop_host.is_some() {
                                        this.audio.play_ui("close1");
                                        this.stop_coop_host();
                                        this.notice_line = None;
                                        cx.notify();
                                    } else {
                                        this.action_start_coop_host(cx);
                                    }
                                }),
                            ))
                            .when_some(invite_code, |el, code| {
                                el.child(self.corner_btn(
                                    "coop-copy-btn",
                                    "Copy Invite",
                                    true,
                                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.audio.play_ui("select1");
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            code.clone(),
                                        ));
                                        let _ = coop::copy_to_clipboard(&code);
                                        this.notice_line = Some("Invite code copied.".to_owned());
                                        cx.notify();
                                    }),
                                ))
                            })
                            .when(host_active, |el| {
                                el.child(self.corner_btn(
                                    "coop-enter-host",
                                    "Enter Realm",
                                    false,
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.action_continue(cx);
                                    }),
                                ))
                            }),
                    ),
            )
            .child(
                div()
                    .p(px(14.0))
                    .bg(theme::obsidian_well())
                    .border_1()
                    .border_color(theme::gold_hairline())
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .font_family(theme::FONT_DISPLAY)
                            .text_size(px(13.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::gold_bright())
                            .child("JOIN A FRIEND'S REALM"),
                    )
                    .child(self.text_input_box(
                        "input-join-code",
                        "INVITE CODE",
                        &self.join_code,
                        "Paste friend's invite code...",
                        TextField::JoinCode,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(self.corner_btn(
                                "coop-paste-btn",
                                "Paste",
                                false,
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.audio.play_ui("hover1");
                                    if let Some(txt) = cx
                                        .read_from_clipboard()
                                        .and_then(|c| c.text())
                                        .or_else(|| coop::read_from_clipboard().ok())
                                    {
                                        this.join_code = txt.trim().to_owned();
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(self.corner_btn(
                                "coop-join-btn",
                                if self.joining_coop {
                                    "Connecting..."
                                } else {
                                    "Join Realm"
                                },
                                true,
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.action_join_coop(cx);
                                }),
                            )),
                    ),
            )
            .into_any_element()
    }

    fn drawer_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let lod_choices = [64u32, 128, 256, 384, 512];
        let rd_choices = [12u32, 16, 24, 32];

        let mut lod_row = div().flex().flex_wrap().gap(px(8.0));
        for &val in &lod_choices {
            let id: SharedString = format!("lod-{val}").into();
            let active = self.store.settings.lod_distance == val;
            lod_row = lod_row.child(
                div()
                    .id(id)
                    .px(px(12.0))
                    .py(px(6.0))
                    .bg(if active {
                        theme::obsidian_hover()
                    } else {
                        theme::obsidian_well()
                    })
                    .border_1()
                    .border_color(if active {
                        theme::gold_border()
                    } else {
                        theme::gold_hairline()
                    })
                    .font_family(theme::FONT_UI)
                    .text_size(px(11.5))
                    .text_color(if active {
                        theme::gold_bright()
                    } else {
                        theme::parchment_light()
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.audio.play_ui("hover1");
                        this.store.settings.lod_distance = val;
                        this.store.save_settings();
                        cx.notify();
                    }))
                    .child(SharedString::from(format!("{val} ch"))),
            );
        }

        let mut rd_row = div().flex().flex_wrap().gap(px(8.0));
        for &val in &rd_choices {
            let id: SharedString = format!("rd-{val}").into();
            let active = self.store.settings.render_distance == val;
            rd_row = rd_row.child(
                div()
                    .id(id)
                    .px(px(12.0))
                    .py(px(6.0))
                    .bg(if active {
                        theme::obsidian_hover()
                    } else {
                        theme::obsidian_well()
                    })
                    .border_1()
                    .border_color(if active {
                        theme::gold_border()
                    } else {
                        theme::gold_hairline()
                    })
                    .font_family(theme::FONT_UI)
                    .text_size(px(11.5))
                    .text_color(if active {
                        theme::gold_bright()
                    } else {
                        theme::parchment_light()
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.audio.play_ui("hover1");
                        this.store.settings.render_distance = val;
                        this.store.save_settings();
                        cx.notify();
                    }))
                    .child(SharedString::from(format!("{val} ch"))),
            );
        }

        let diag_sidecar: SharedString = if let Some(sc) = self.sidecar.as_ref() {
            format!(
                "Pre-warmed on 127.0.0.1:{} ({} ms · V{})",
                sc.port, sc.boot_ms, sc.worldgen_version
            )
        } else if self.sidecar_warming.is_some() {
            "Warming local server in background...".to_owned()
        } else {
            "On-demand local server (starts on Continue)".to_owned()
        }
        .into();

        div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .font_family(theme::FONT_UI)
                            .text_size(px(10.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::gold_muted())
                            .child("FAR HORIZON LOD DISTANCE"),
                    )
                    .child(lod_row),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(
                        div()
                            .font_family(theme::FONT_UI)
                            .text_size(px(10.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::gold_muted())
                            .child("FULL-DETAIL RENDER DISTANCE"),
                    )
                    .child(rd_row),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_family(theme::FONT_UI)
                            .text_size(px(12.0))
                            .text_color(theme::parchment_light())
                            .child("Pre-warm Realm in Background"),
                    )
                    .child(self.corner_btn(
                        "toggle-prewarm",
                        if self.store.settings.prewarm_sidecar {
                            "Enabled"
                        } else {
                            "Disabled"
                        },
                        self.store.settings.prewarm_sidecar,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.store.settings.prewarm_sidecar =
                                !this.store.settings.prewarm_sidecar;
                            this.store.save_settings();
                            if this.store.settings.prewarm_sidecar {
                                this.start_prewarm_active();
                            }
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_family(theme::FONT_UI)
                            .text_size(px(12.0))
                            .text_color(theme::parchment_light())
                            .child("Forged UI Sound Effects"),
                    )
                    .child(self.corner_btn(
                        "toggle-sfx",
                        if self.store.settings.sfx_enabled {
                            "Enabled"
                        } else {
                            "Muted"
                        },
                        self.store.settings.sfx_enabled,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.store.settings.sfx_enabled = !this.store.settings.sfx_enabled;
                            this.store.save_settings();
                            this.audio.set_sfx(this.store.settings.sfx_enabled);
                            cx.notify();
                        }),
                    )),
            )
            .child(
                div()
                    .p(px(12.0))
                    .bg(theme::obsidian_well())
                    .border_1()
                    .border_color(theme::gold_hairline())
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        div()
                            .font_family(theme::FONT_UI)
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::gold_muted())
                            .child("RUNTIME DIAGNOSTICS"),
                    )
                    .child(
                        div()
                            .font_family(theme::FONT_UI)
                            .text_size(px(11.0))
                            .text_color(if self.sidecar.is_some() {
                                theme::emerald()
                            } else {
                                theme::pewter()
                            })
                            .child(diag_sidecar),
                    )
                    .child(
                        div()
                            .font_family(theme::FONT_UI)
                            .text_size(px(10.5))
                            .text_color(theme::pewter())
                            .child(SharedString::from(format!(
                                "Server: {}",
                                self.store.settings.pumpkin_bin.display()
                            ))),
                    )
                    .child(
                        div()
                            .font_family(theme::FONT_UI)
                            .text_size(px(10.5))
                            .text_color(theme::pewter())
                            .child(SharedString::from(format!(
                                "Client: {}",
                                self.store.settings.horizon_bin.display()
                            ))),
                    ),
            )
            .into_any_element()
    }

    fn drawer_profile(&self, cx: &mut Context<Self>) -> AnyElement {
        let uuid = self.store.identity.player_uuid.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.text_input_box(
                "input-player-name",
                "ADVENTURER NAME (MAX 16 CHARS)",
                &self.player_name_buf,
                "Vaspy",
                TextField::PlayerName,
                cx,
            ))
            .child(
                div()
                    .p(px(12.0))
                    .bg(theme::obsidian_well())
                    .border_1()
                    .border_color(theme::gold_hairline())
                    .flex()
                    .flex_col()
                    .gap(px(5.0))
                    .child(
                        div()
                            .font_family(theme::FONT_UI)
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::gold_muted())
                            .child("PERSISTENT CHRONICLE UUIDv4"),
                    )
                    .child(
                        div()
                            .font_family(theme::FONT_UI)
                            .text_size(px(12.0))
                            .text_color(theme::parchment_light())
                            .child(SharedString::from(uuid)),
                    )
                    .child(
                        div()
                            .font_family(theme::FONT_UI)
                            .text_size(px(11.0))
                            .text_color(theme::pewter())
                            .child(
                                "Preserves RPG progression, guild ranks, and inventories across Solo & Co-Op sessions without Microsoft login.",
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl Render for GuildmarkLauncher {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let art = theme::art();

        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::handle_key_down))
            .relative()
            .size_full()
            .bg(theme::obsidian())
            .overflow_hidden()
            // Layer 0: Unobstructed full-bleed matte-painted dark-fantasy landscape
            .child(
                img(art.backdrop.clone())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            )
            // Layer 1: Asymmetric Left Guild Charter Rail (banner + logo + parchment folio + plaques)
            .child(self.render_charter_rail(cx))
            // Layer 2: Minimal floating top-right utility triggers (no navbar!)
            .child(self.render_corner_controls(cx))
            // Layer 3: Floating bottom-right Co-Op lantern badge (only while hosting)
            .children(self.render_coop_lantern_badge(cx))
            // Layer 4: Clean dark obsidian slide-over drawer when open
            .children(self.render_drawer(cx))
    }
}

fn epoch_seed() -> u64 {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(12_345_678, |d| d.as_millis() as u64);
    (ms % 900_000_000) + 100_000
}

fn run_cli_subcommand(args: &[String]) -> Option<i32> {
    let first = args.get(1)?.as_str();
    match first {
        "--help" | "-h" => {
            println!(
                "Guildmark Launcher — Solo & Co-Op RPG Launcher (PunyPumpkin + PunyHorizon)\n\
                 \n\
                 USAGE:\n\
                   guildmark-launcher                     Open the desktop RPG launcher\n\
                   guildmark-launcher --check-assets      Verify separated raster layers & store\n\
                   guildmark-launcher --launch-continue   Headless 1-click launch active Chronicle\n\
                   guildmark-launcher --coop-host-daemon --sidecar-port <P> [--direct-port <D>] [--ready-file <F>]\n\
                   guildmark-launcher --coop-guest-bridge --code <INVITE> [--ready-file <F>]"
            );
            Some(0)
        }
        "--check-assets" => {
            let art = theme::art();
            let store = LauncherStore::load();
            println!(
                "ASSETS_OK backdrop={}B banner={}B parchment={}B continue={}B secondary={}B wax={}B crest={}B logo={}B chronicles={} active={:?}",
                art.backdrop.bytes().len(),
                art.charter_banner.bytes().len(),
                art.parchment_card.bytes().len(),
                art.btn_continue.bytes().len(),
                art.btn_secondary.bytes().len(),
                art.wax_seal.bytes().len(),
                art.crest_emblem.bytes().len(),
                art.logo.bytes().len(),
                store.chronicles.len(),
                store.active().map(|c| c.slug.as_str()),
            );
            Some(0)
        }
        "--launch-continue" => {
            let store = LauncherStore::load();
            let Some(meta) = store.active().cloned() else {
                eprintln!("No active Chronicle");
                return Some(1);
            };
            let dir = store.chronicle_dir(&meta.slug);
            match sidecar::spawn_sidecar(&dir, &meta, &store.settings) {
                Ok(sc) => {
                    let target = format!("127.0.0.1:{}", sc.port);
                    println!(
                        "LAUNCHER_SIDECAR_READY target={target} boot_ms={}",
                        sc.boot_ms
                    );
                    match sidecar::spawn_horizon_client(
                        &dir,
                        &target,
                        &store.settings,
                        &store.identity,
                    ) {
                        Ok(mut child) => {
                            let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
                            sc.stop();
                            Some(code)
                        }
                        Err(e) => {
                            eprintln!("Launch failed: {e}");
                            sc.stop();
                            Some(1)
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Sidecar failed: {e}");
                    Some(1)
                }
            }
        }
        "--coop-host-daemon" => {
            let mut sidecar_port: Option<u16> = None;
            let mut direct_port: u16 = 0;
            let mut ready_file: Option<String> = None;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--sidecar-port" if i + 1 < args.len() => {
                        sidecar_port = args[i + 1].parse().ok();
                        i += 2;
                    }
                    "--direct-port" if i + 1 < args.len() => {
                        direct_port = args[i + 1].parse().unwrap_or(0);
                        i += 2;
                    }
                    "--ready-file" if i + 1 < args.len() => {
                        ready_file = Some(args[i + 1].clone());
                        i += 2;
                    }
                    _ => i += 1,
                }
            }
            let Some(sp) = sidecar_port else {
                eprintln!("--sidecar-port is required");
                return Some(2);
            };
            let mut host = match CoopHost::start(sp, direct_port) {
                Ok(h) => h,
                Err(e) => {
                    eprintln!("{e}");
                    return Some(1);
                }
            };
            let deadline = std::time::Instant::now() + Duration::from_secs(20);
            let snap = loop {
                let s = host.poll_snapshot();
                if s.invite_code.is_some() {
                    break s;
                }
                if std::time::Instant::now() > deadline {
                    eprintln!("Timed out waiting for Co-Op invite code");
                    host.stop();
                    return Some(1);
                }
                std::thread::sleep(Duration::from_millis(50));
            };
            let code = snap.invite_code.unwrap_or_default();
            if let Some(rf) = ready_file {
                let json = serde_json::json!({
                    "code": code,
                    "host_port": snap.host_port,
                    "sidecar_port": snap.sidecar_port,
                    "summary": snap.reach_summary,
                });
                let _ = std::fs::write(&rf, json.to_string());
            }
            println!("COOP_HOST_READY code={code} host_port={}", snap.host_port);
            let _ = std::io::stdout().flush();
            let stdin = std::io::stdin();
            let mut line = String::new();
            while stdin.lock().read_line(&mut line).unwrap_or(0) > 0 {
                let _ = host.poll_snapshot();
                line.clear();
            }
            host.stop();
            Some(0)
        }
        "--coop-guest-bridge" => {
            let mut code: Option<String> = None;
            let mut ready_file: Option<String> = None;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--code" if i + 1 < args.len() => {
                        code = Some(args[i + 1].clone());
                        i += 2;
                    }
                    "--ready-file" if i + 1 < args.len() => {
                        ready_file = Some(args[i + 1].clone());
                        i += 2;
                    }
                    _ => i += 1,
                }
            }
            let Some(invite) = code else {
                eprintln!("--code is required");
                return Some(2);
            };
            let bridge = match CoopGuestBridge::connect(&invite) {
                Ok(b) => b,
                Err(e) => {
                    eprintln!("{e}");
                    return Some(1);
                }
            };
            let addr = bridge.target_addr();
            if let Some(rf) = ready_file {
                let json = serde_json::json!({
                    "addr": addr,
                    "port": bridge.bridge_port,
                    "direct": bridge.direct,
                });
                let _ = std::fs::write(&rf, json.to_string());
            }
            println!("COOP_BRIDGE_READY addr={addr} direct={}", bridge.direct);
            let _ = std::io::stdout().flush();
            let stdin = std::io::stdin();
            let mut line = String::new();
            while stdin.lock().read_line(&mut line).unwrap_or(0) > 0 {
                line.clear();
            }
            drop(bridge);
            Some(0)
        }
        _ => None,
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let Some(code) = run_cli_subcommand(&args) {
        std::process::exit(code);
    }

    gpui_platform::application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1280.0), px(740.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(1060.0), px(680.0))),
                app_id: Some("guildmark-launcher".into()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| GuildmarkLauncher::new(window, cx)),
        )
        .detach();
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
}
