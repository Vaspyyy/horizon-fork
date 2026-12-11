//! Guildmark Launcher — dark-iron & burnished-gold RPG desktop launcher (`gpui-fast`)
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
    Graphics,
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
    // Status banner & background worker channel
    status_line: Option<String>,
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

        // Background 100 ms ticker to drain sidecar pre-warm, Co-Op events, and game exit.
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
            status_line: None,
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
                    let is_current = self
                        .store
                        .active()
                        .is_some_and(|c| c.slug == slug);
                    match result {
                        Ok(sc) if is_current => {
                            self.status_line = Some(format!(
                                "Sidecar pre-warmed on 127.0.0.1:{} ({} ms · V{})",
                                sc.port, sc.boot_ms, sc.worldgen_version
                            ));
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
                            let mode = if bridge.direct { "Direct P2P" } else { "Relayed" };
                            self.status_line = Some(format!(
                                "Encrypted Co-Op tunnel open ({mode}) — launching PunyHorizon..."
                            ));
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

        // Poll Co-Op host snapshot for invite code & connected friends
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

        // Check if active game client exited so we restore menu music cleanly
        if let Some(child) = self.game_child.as_mut()
            && !matches!(child.try_wait(), Ok(None))
        {
            self.game_child = None;
            self.coop_bridge = None;
            self.status_line = Some("Returned from realm. Sidecar standing by.".to_owned());
            if self.store.settings.music_enabled {
                self.audio.set_music(true);
            }
            dirty = true;
        }

        // Verify sidecar is still alive
        if let Some(sc) = self.sidecar.as_mut()
            && !sc.is_alive()
        {
            self.sidecar = None;
            if self.coop_host.is_some() {
                self.stop_coop_host();
            }
            self.status_line = Some("Sidecar stopped.".to_owned());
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
        self.status_line = Some(format!("Pre-warming {} sidecar...", meta.name));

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
        self.status_line = Some(format!(
            "Sidecar ready on 127.0.0.1:{port} ({} ms)",
            sc.boot_ms
        ));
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
        match self.ensure_sidecar_for_active() {
            Ok(port) => {
                let target = format!("127.0.0.1:{port}");
                self.status_line = Some(format!("Entering realm on {target}..."));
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
        self.status_line = Some(format!(
            "Forged Chronicle '{}' (Seed {}) — entering...",
            meta.name, meta.seed
        ));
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
                        self.status_line = Some(
                            "Encrypted Co-Op Host active — generating invite code...".to_owned(),
                        );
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
            self.error_line = Some("Paste or type your friend's Co-Op invite code first.".to_owned());
            cx.notify();
            return;
        }
        self.audio.play_ui("seal1");
        self.joining_coop = true;
        self.error_line = None;
        self.status_line = Some("Establishing encrypted SPAKE2 Co-Op tunnel...".to_owned());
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
                let clean = text.trim();
                self.active_buffer_mut().push_str(clean);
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

    fn render_top_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let art = theme::art();
        let active = self.store.active();
        let title_str: SharedString = active
            .map_or_else(|| "No Chronicle".to_owned(), |c| c.name.clone())
            .into();
        let meta_str: SharedString = active
            .map_or_else(
                || "Create a Chronicle to begin".to_owned(),
                |c| {
                    format!(
                        "Seed {}  ·  V{}  ·  {}  ·  Era {}",
                        c.seed, c.worldgen_version, c.spawn_region, c.world_era
                    )
                },
            )
            .into();

        let (pill_label, pill_fg, pill_bg) = if self.game_child.is_some() {
            ("IN REALM", theme::wardfire_blue(), theme::iron_well())
        } else if let Some(sc) = self.sidecar.as_ref() {
            (
                if sc.boot_ms < 500 {
                    "SIDECAR WARM"
                } else {
                    "SIDECAR READY"
                },
                theme::emerald(),
                theme::emerald_fill(),
            )
        } else if self.sidecar_warming.is_some() {
            ("WARMING...", theme::ember_glow(), theme::iron_well())
        } else {
            ("COLD START", theme::pewter(), theme::iron_well())
        };

        div()
            .w_full()
            .px(px(28.0))
            .py(px(16.0))
            .bg(theme::scrim_soft())
            .border_b_1()
            .border_color(theme::gold_subtle())
            .flex()
            .items_center()
            .justify_between()
            .child(
                // Left: Real transparent-alpha Guild Crest + Active Chronicle Plaque
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.0))
                    .child(
                        img(art.guild_crest.clone())
                            .w(px(46.0))
                            .h(px(50.0))
                            .object_fit(ObjectFit::Contain),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .text_size(px(17.0))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(theme::parchment())
                                            .child(title_str),
                                    )
                                    .child(
                                        div()
                                            .px(px(9.0))
                                            .py(px(2.0))
                                            .rounded(px(4.0))
                                            .bg(pill_bg)
                                            .border_1()
                                            .border_color(pill_fg)
                                            .text_size(px(10.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pill_fg)
                                            .child(pill_label),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(theme::pewter())
                                    .child(meta_str),
                            ),
                    ),
            )
            .child(
                // Right: Forged-iron utility nav pills
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(self.top_pill(
                        "nav-chronicles",
                        "Chronicles",
                        self.drawer == Drawer::Chronicles,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.toggle_drawer(Drawer::Chronicles, cx);
                        }),
                    ))
                    .child(self.top_pill(
                        "nav-graphics",
                        &format!("LOD {}ch", self.store.settings.lod_distance),
                        self.drawer == Drawer::Graphics,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.toggle_drawer(Drawer::Graphics, cx);
                        }),
                    ))
                    .child(self.top_pill(
                        "nav-music",
                        if self.store.settings.music_enabled {
                            "Music: On"
                        } else {
                            "Music: Off"
                        },
                        false,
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
                    .child(self.top_pill(
                        "nav-profile",
                        &self.store.identity.player_name,
                        self.drawer == Drawer::Profile,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.toggle_drawer(Drawer::Profile, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    fn top_pill(
        &self,
        id: &'static str,
        label: &str,
        active: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let label: SharedString = label.to_owned().into();
        div()
            .id(id)
            .px(px(14.0))
            .py(px(7.0))
            .rounded(px(6.0))
            .bg(if active {
                theme::iron_hover()
            } else {
                theme::iron_panel()
            })
            .border_1()
            .border_color(if active {
                theme::gold_bright()
            } else {
                theme::gold_subtle()
            })
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if active {
                theme::gold_bright()
            } else {
                theme::parchment()
            })
            .cursor_pointer()
            .hover(|s| s.bg(theme::iron_hover()).border_color(theme::gold_border()))
            .on_click(on_click)
            .child(label)
            .into_any_element()
    }

    fn render_hero_brand(&self) -> AnyElement {
        let art = theme::art();
        div()
            .px(px(42.0))
            .pt(px(28.0))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.0))
            .child(
                // Real burnished-gold GUILDMARK title wordmark PNG!
                img(art.logo.clone())
                    .w(px(430.0))
                    .h(px(128.0))
                    .object_fit(ObjectFit::Contain),
            )
            .child(
                div()
                    .px(px(12.0))
                    .py(px(4.0))
                    .rounded(px(4.0))
                    .bg(theme::scrim_soft())
                    .border_1()
                    .border_color(theme::gold_subtle())
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::gold_bright())
                    .child("SOLO & ENCRYPTED CO-OP RPG  ·  PUNYPUMPKIN + PUNYHORIZON"),
            )
            .into_any_element()
    }

    fn render_coop_live_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let snap = self.coop_snapshot.as_ref()?;
        let code_display: SharedString = snap
            .invite_code
            .clone()
            .unwrap_or_else(|| "Discovering endpoints...".to_owned())
            .into();
        let summary: SharedString = format!(
            "{}  ·  {} guest(s) connected",
            snap.reach_summary, snap.guest_sessions
        )
        .into();
        let copy_code = snap.invite_code.clone();

        Some(
            div()
                .mx(px(36.0))
                .mb(px(12.0))
                .px(px(18.0))
                .py(px(12.0))
                .rounded(px(8.0))
                .bg(theme::iron_panel())
                .border_1()
                .border_color(theme::gold_border())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(16.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::ember_glow())
                                .child("ENCRYPTED CO-OP REALM LIVE (SPAKE2 + CHACHA20)"),
                        )
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::parchment())
                                .child(code_display),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(theme::pewter())
                                .child(summary),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .when_some(copy_code, |el, code| {
                            el.child(self.top_pill(
                                "banner-copy-code",
                                "Copy Invite",
                                true,
                                cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.audio.play_ui("select1");
                                    cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                                    let _ = coop::copy_to_clipboard(&code);
                                    this.status_line =
                                        Some("Encrypted Co-Op invite copied to clipboard!".to_owned());
                                    cx.notify();
                                }),
                            ))
                        })
                        .child(self.top_pill(
                            "banner-stop-coop",
                            "Stop Host",
                            false,
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.audio.play_ui("close1");
                                this.stop_coop_host();
                                this.status_line = Some("Co-Op hosting closed.".to_owned());
                                cx.notify();
                            }),
                        )),
                )
                .into_any_element(),
        )
    }

    fn render_iron_cta(
        &self,
        id: &'static str,
        title: &str,
        subtitle: &str,
        primary: bool,
        width: f32,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let art = theme::art();
        let title: SharedString = title.to_owned().into();
        let subtitle: SharedString = subtitle.to_owned().into();

        div()
            .id(id)
            .relative()
            .overflow_hidden()
            .w(px(width))
            .h(px(74.0))
            .rounded(px(8.0))
            .border_2()
            .border_color(if primary {
                theme::gold_border()
            } else {
                theme::gold_subtle()
            })
            .cursor_pointer()
            .hover(|s| s.border_color(theme::gold_bright()))
            .on_click(on_click)
            // Real hammered wrought-iron texture plate beneath button copy!
            .child(
                img(art.iron_plate.clone())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            )
            // Subtle warm ember or dark-iron atmospheric glaze over plate
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(if primary {
                        theme::ember_wash()
                    } else {
                        theme::scrim_soft()
                    }),
            )
            // Crisp button label & subcaption
            .child(
                div()
                    .relative()
                    .size_full()
                    .px(px(22.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_size(px(if primary { 19.0 } else { 15.5 }))
                            .font_weight(FontWeight::EXTRA_BOLD)
                            .text_color(if primary {
                                theme::gold_bright()
                            } else {
                                theme::parchment()
                            })
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme::parchment())
                            .child(subtitle),
                    ),
            )
            .into_any_element()
    }

    fn render_bottom_dock(&self, cx: &mut Context<Self>) -> AnyElement {
        let active_name = self
            .store
            .active()
            .map_or("Chronicle", |c| c.name.as_str());
        let continue_sub = if self.sidecar.is_some() {
            format!("{active_name}  ·  Instant Launch")
        } else {
            format!("{active_name}  ·  1-Click Sidecar")
        };

        div()
            .w_full()
            .px(px(36.0))
            .pt(px(18.0))
            .pb(px(26.0))
            .bg(theme::scrim_dark())
            .border_t_1()
            .border_color(theme::gold_subtle())
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.0))
            .when_some(self.error_line.as_ref(), |el, err| {
                el.child(
                    div()
                        .px(px(14.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(theme::iron_well())
                        .border_1()
                        .border_color(theme::crimson())
                        .text_size(px(12.0))
                        .text_color(theme::crimson())
                        .child(SharedString::from(err.clone())),
                )
            })
            .when_some(self.status_line.as_ref(), |el, msg| {
                el.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(theme::pewter())
                        .child(SharedString::from(msg.clone())),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(18.0))
                    .child(self.render_iron_cta(
                        "cta-continue",
                        "CONTINUE",
                        &continue_sub,
                        true,
                        340.0,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.action_continue(cx);
                        }),
                    ))
                    .child(self.render_iron_cta(
                        "cta-new-chronicle",
                        "NEW CHRONICLE",
                        "Forge V2 World & Seed",
                        false,
                        230.0,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.toggle_drawer(Drawer::NewChronicle, cx);
                        }),
                    ))
                    .child(self.render_iron_cta(
                        "cta-coop",
                        if self.coop_host.is_some() {
                            "CO-OP LIVE"
                        } else {
                            "CO-OP / HOST"
                        },
                        "1-Click Encrypted Invite",
                        false,
                        230.0,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.toggle_drawer(Drawer::Coop, cx);
                        }),
                    )),
            )
            .into_any_element()
    }

    fn render_drawer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.drawer == Drawer::None {
            return None;
        }
        let art = theme::art();
        let (title, body) = match self.drawer {
            Drawer::Chronicles => ("CHRONICLES", self.drawer_chronicles(cx)),
            Drawer::NewChronicle => ("FORGE NEW CHRONICLE", self.drawer_new_chronicle(cx)),
            Drawer::Coop => ("ENCRYPTED CO-OP", self.drawer_coop(cx)),
            Drawer::Graphics => ("GRAPHICS & AUDIO", self.drawer_graphics(cx)),
            Drawer::Profile => ("ADVENTURER PROFILE", self.drawer_profile(cx)),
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
                        .relative()
                        .overflow_hidden()
                        .w(px(430.0))
                        .h_full()
                        .border_l_2()
                        .border_color(theme::gold_border())
                        // Forged wrought-iron plate raster texture behind drawer
                        .child(
                            img(art.iron_plate.clone())
                                .absolute()
                                .inset_0()
                                .size_full()
                                .object_fit(ObjectFit::Cover),
                        )
                        .child(div().absolute().inset_0().bg(theme::iron_panel()))
                        .child(
                            div()
                                .relative()
                                .size_full()
                                .p(px(24.0))
                                .flex()
                                .flex_col()
                                .gap(px(16.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .pb(px(12.0))
                                        .border_b_1()
                                        .border_color(theme::gold_subtle())
                                        .child(
                                            div()
                                                .text_size(px(16.0))
                                                .font_weight(FontWeight::EXTRA_BOLD)
                                                .text_color(theme::gold_bright())
                                                .child(title),
                                        )
                                        .child(self.top_pill(
                                            "drawer-close",
                                            "Close [Esc]",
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
                        ),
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
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::gold_bright())
                    .child(label),
            )
            .child(
                div()
                    .id(id)
                    .w_full()
                    .px(px(12.0))
                    .py(px(9.0))
                    .rounded(px(6.0))
                    .bg(theme::iron_well())
                    .border_1()
                    .border_color(if focused {
                        theme::gold_bright()
                    } else {
                        theme::gold_subtle()
                    })
                    .text_size(px(13.0))
                    .text_color(if value.is_empty() && !focused {
                        theme::pewter()
                    } else {
                        theme::parchment()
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
            list = list.child(self.chronicle_card(meta, is_active, card_id, remake_id, slug, slug_remake, cx));
        }

        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(list)
            .child(self.top_pill(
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
        let info: SharedString = format!(
            "Seed {}  ·  V{}  ·  {}  ·  {}",
            meta.seed, meta.worldgen_version, meta.spawn_region, meta.gamemode
        )
        .into();
        div()
            .id(card_id)
            .p(px(12.0))
            .rounded(px(7.0))
            .bg(if is_active {
                theme::iron_hover()
            } else {
                theme::iron_well()
            })
            .border_1()
            .border_color(if is_active {
                theme::gold_bright()
            } else {
                theme::gold_subtle()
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
                            .text_size(px(14.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(if is_active {
                                theme::gold_bright()
                            } else {
                                theme::parchment()
                            })
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme::pewter())
                            .child(info),
                    ),
            )
            .child(
                div()
                    .id(remake_id)
                    .px(px(9.0))
                    .py(px(5.0))
                    .rounded(px(5.0))
                    .bg(theme::iron_panel())
                    .border_1()
                    .border_color(theme::gold_subtle())
                    .text_size(px(11.0))
                    .text_color(theme::pewter())
                    .hover(|s| s.border_color(theme::ember_glow()).text_color(theme::ember_glow()))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.audio.play_ui("select1");
                        if let Some(old) = this.sidecar.take() {
                            this.stop_coop_host();
                            old.stop();
                        }
                        this.store.remake_chronicle(&slug_remake);
                        this.status_line = Some(
                            "Terrain & LOD cache cleared (same seed kept — fresh V2 generation on launch)."
                                .to_owned(),
                        );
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
        div()
            .flex()
            .flex_col()
            .gap(px(14.0))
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
                        "WORLD SEED (GUILDMARK V2)",
                        &self.new_seed,
                        "Numeric or text seed",
                        TextField::NewSeed,
                        cx,
                    )))
                    .child(self.top_pill(
                        "btn-rand-seed",
                        "Random",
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
                            .text_size(px(12.5))
                            .text_color(theme::parchment())
                            .child("Gamemode"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(self.top_pill(
                                "gm-creative",
                                "Creative",
                                self.new_gamemode == "Creative",
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.new_gamemode = "Creative";
                                    cx.notify();
                                }),
                            ))
                            .child(self.top_pill(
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
                            .text_size(px(12.5))
                            .text_color(theme::parchment())
                            .child("Era V Horizon Wonders"),
                    )
                    .child(self.top_pill(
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
            .child(self.render_iron_cta(
                "btn-forge-chronicle",
                "FORGE & ENTER",
                "Pins V2 snapshot & launches immediately",
                true,
                380.0,
                cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.action_create_and_launch(cx);
                }),
            ))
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
                || "Start hosting to mint an encrypted P2P/UPnP/Tailscale invite code.".to_owned(),
                |s| format!("{} ({} guests)", s.reach_summary, s.guest_sessions),
            )
            .into();

        div()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(
                div()
                    .p(px(14.0))
                    .rounded(px(8.0))
                    .bg(theme::iron_well())
                    .border_1()
                    .border_color(theme::gold_subtle())
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::gold_bright())
                            .child("HOST ACTIVE CHRONICLE"),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(theme::pewter())
                            .child(reach_text),
                    )
                    .when_some(invite_code.clone(), |el, code| {
                        el.child(
                            div()
                                .p(px(10.0))
                                .rounded(px(6.0))
                                .bg(theme::iron_base())
                                .border_1()
                                .border_color(theme::gold_border())
                                .text_size(px(13.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::parchment())
                                .child(SharedString::from(code)),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(self.top_pill(
                                "coop-host-toggle",
                                if host_active {
                                    "Stop Hosting"
                                } else {
                                    "1-Click Host Realm"
                                },
                                !host_active,
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    if this.coop_host.is_some() {
                                        this.audio.play_ui("close1");
                                        this.stop_coop_host();
                                        this.status_line = Some("Co-Op hosting stopped.".to_owned());
                                        cx.notify();
                                    } else {
                                        this.action_start_coop_host(cx);
                                    }
                                }),
                            ))
                            .when_some(invite_code, |el, code| {
                                el.child(self.top_pill(
                                    "coop-copy-btn",
                                    "Copy Code",
                                    true,
                                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.audio.play_ui("select1");
                                        cx.write_to_clipboard(ClipboardItem::new_string(code.clone()));
                                        let _ = coop::copy_to_clipboard(&code);
                                        this.status_line = Some("Invite code copied!".to_owned());
                                        cx.notify();
                                    }),
                                ))
                            })
                            .when(host_active, |el| {
                                el.child(self.top_pill(
                                    "coop-enter-host",
                                    "Enter As Host",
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
                    .rounded(px(8.0))
                    .bg(theme::iron_well())
                    .border_1()
                    .border_color(theme::gold_subtle())
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::gold_bright())
                            .child("JOIN A FRIEND'S REALM"),
                    )
                    .child(self.text_input_box(
                        "input-join-code",
                        "FRIEND'S INVITE CODE",
                        &self.join_code,
                        "Paste Crockford invite code...",
                        TextField::JoinCode,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.0))
                            .child(self.top_pill(
                                "coop-paste-btn",
                                "Paste Clipboard",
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
                            .child(self.top_pill(
                                "coop-join-btn",
                                if self.joining_coop {
                                    "Connecting..."
                                } else {
                                    "Join Encrypted Realm"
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

    fn drawer_graphics(&self, cx: &mut Context<Self>) -> AnyElement {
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
                    .rounded(px(6.0))
                    .bg(if active { theme::iron_hover() } else { theme::iron_well() })
                    .border_1()
                    .border_color(if active { theme::gold_bright() } else { theme::gold_subtle() })
                    .text_size(px(12.0))
                    .text_color(if active { theme::gold_bright() } else { theme::parchment() })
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
                    .rounded(px(6.0))
                    .bg(if active { theme::iron_hover() } else { theme::iron_well() })
                    .border_1()
                    .border_color(if active { theme::gold_bright() } else { theme::gold_subtle() })
                    .text_size(px(12.0))
                    .text_color(if active { theme::gold_bright() } else { theme::parchment() })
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
                            .text_size(px(12.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::gold_bright())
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
                            .text_size(px(12.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::gold_bright())
                            .child("FULL-DETAIL CHUNK RENDER DISTANCE"),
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
                            .text_size(px(12.5))
                            .text_color(theme::parchment())
                            .child("Pre-warm Sidecar in Background"),
                    )
                    .child(self.top_pill(
                        "toggle-prewarm",
                        if self.store.settings.prewarm_sidecar {
                            "Enabled"
                        } else {
                            "Disabled"
                        },
                        self.store.settings.prewarm_sidecar,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.store.settings.prewarm_sidecar = !this.store.settings.prewarm_sidecar;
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
                            .text_size(px(12.5))
                            .text_color(theme::parchment())
                            .child("Forged UI Sound Effects"),
                    )
                    .child(self.top_pill(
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
                    .p(px(10.0))
                    .rounded(px(6.0))
                    .bg(theme::iron_well())
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(theme::pewter())
                            .child(SharedString::from(format!(
                                "PunyPumpkin: {}",
                                self.store.settings.pumpkin_bin.display()
                            ))),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(theme::pewter())
                            .child(SharedString::from(format!(
                                "PunyHorizon: {}",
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
                "OFFLINE / CO-OP PLAYER NAME (MAX 16 CHARS)",
                &self.player_name_buf,
                "Vaspy",
                TextField::PlayerName,
                cx,
            ))
            .child(
                div()
                    .p(px(12.0))
                    .rounded(px(6.0))
                    .bg(theme::iron_well())
                    .border_1()
                    .border_color(theme::gold_subtle())
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::gold_bright())
                            .child("PERSISTENT CHRONICLE UUIDv4 (offline_identity.json)"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(theme::parchment())
                            .child(SharedString::from(uuid)),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(theme::pewter())
                            .child(
                                "Preserves RPG progression, guild membership, and inventories across Solo & Co-Op sessions without requiring Microsoft auth.",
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
            .bg(theme::iron_base())
            .overflow_hidden()
            // Layer 0: Full-bleed painterly AAA dark-fantasy hero backdrop PNG!
            .child(
                img(art.hero_backdrop.clone())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            )
            // Layer 1: Main chrome layout (Top Bar -> Brand & Breathing Sky -> Co-Op Banner -> Iron CTA Dock)
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .flex_col()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(self.render_top_bar(cx))
                            .child(self.render_hero_brand()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .children(self.render_coop_live_banner(cx))
                            .child(self.render_bottom_dock(cx)),
                    ),
            )
            // Layer 2: Forged-iron slide-over drawer when active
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
                   guildmark-launcher --check-assets      Verify embedded raster assets & store\n\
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
                "ASSETS_OK backdrop={}B crest={}B iron={}B logo={}B chronicles={} active={:?}",
                art.hero_backdrop.bytes().len(),
                art.guild_crest.bytes().len(),
                art.iron_plate.bytes().len(),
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
                    println!("LAUNCHER_SIDECAR_READY target={target} boot_ms={}", sc.boot_ms);
                    match sidecar::spawn_horizon_client(&dir, &target, &store.settings, &store.identity)
                    {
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
            // Stay alive until stdin closes (controlled cleanly by test harness)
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
        let bounds = Bounds::centered(None, size(px(1240.0), px(740.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.0), px(620.0))),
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
