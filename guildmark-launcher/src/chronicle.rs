//! Chronicle metadata, persistent player UUID identity (`offline_identity.json`),
//! binary/resource auto-discovery, and launcher settings.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use guildmark_world::{GuildmarkWorld, WorldgenVersion};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OfflineIdentity {
    pub player_uuid: String,
    pub player_name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChronicleMeta {
    pub slug: String,
    pub name: String,
    pub seed: String,
    pub gamemode: String,
    pub worldgen_version: u32,
    pub world_era: u8,
    pub built_wonders_mask: u64,
    pub spawn_region: String,
    pub last_played_epoch: u64,
    pub created_epoch: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LauncherSettings {
    pub active_chronicle: Option<String>,
    pub lod_distance: u32,
    pub render_distance: u32,
    pub prewarm_sidecar: bool,
    pub music_enabled: bool,
    pub sfx_enabled: bool,
    pub pumpkin_bin: PathBuf,
    pub horizon_bin: PathBuf,
    pub resources_dir: PathBuf,
    pub guildmark_assets_dir: PathBuf,
}

pub struct LauncherStore {
    pub home_dir: PathBuf,
    pub identity: OfflineIdentity,
    pub settings: LauncherSettings,
    pub chronicles: Vec<ChronicleMeta>,
}

impl LauncherStore {
    #[must_use]
    pub fn load() -> Self {
        let home_dir = std::env::var_os("GUILDMARK_LAUNCHER_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                dirs::data_local_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("guildmark-launcher")
            });
        let _ = std::fs::create_dir_all(home_dir.join("chronicles"));

        let identity = load_or_create_identity(&home_dir);
        let mut settings = load_or_default_settings(&home_dir);
        let mut chronicles = scan_chronicles(&home_dir);

        // Seed a default playable Chronicle if none exists yet so 1-click CONTINUE always works!
        if chronicles.is_empty() {
            let meta = create_chronicle_on_disk(
                &home_dir,
                "Heartland Chronicle",
                "12345678",
                "Creative",
                0,
            );
            settings.active_chronicle = Some(meta.slug.clone());
            chronicles.push(meta);
            save_settings(&home_dir, &settings);
        } else if settings.active_chronicle.is_none()
            || !chronicles
                .iter()
                .any(|c| Some(c.slug.as_str()) == settings.active_chronicle.as_deref())
        {
            settings.active_chronicle = chronicles.first().map(|c| c.slug.clone());
            save_settings(&home_dir, &settings);
        }

        Self {
            home_dir,
            identity,
            settings,
            chronicles,
        }
    }

    #[must_use]
    pub fn active(&self) -> Option<&ChronicleMeta> {
        let slug = self.settings.active_chronicle.as_deref()?;
        self.chronicles.iter().find(|c| c.slug == slug)
    }

    #[must_use]
    pub fn chronicle_dir(&self, slug: &str) -> PathBuf {
        self.home_dir.join("chronicles").join(slug)
    }

    pub fn save_settings(&self) {
        save_settings(&self.home_dir, &self.settings);
    }

    pub fn save_identity(&self) {
        save_identity(&self.home_dir, &self.identity);
    }

    pub fn select_chronicle(&mut self, slug: &str) {
        if self.chronicles.iter().any(|c| c.slug == slug) {
            self.settings.active_chronicle = Some(slug.to_owned());
            self.save_settings();
        }
    }

    pub fn touch_last_played(&mut self, slug: &str) {
        let now = now_epoch();
        if let Some(meta) = self.chronicles.iter_mut().find(|c| c.slug == slug) {
            meta.last_played_epoch = now;
            let dir = self.home_dir.join("chronicles").join(&meta.slug);
            write_chronicle_meta(&dir, meta);
        }
        self.chronicles
            .sort_by_key(|a| std::cmp::Reverse(a.last_played_epoch));
    }

    pub fn create_chronicle(
        &mut self,
        name: &str,
        seed: &str,
        gamemode: &str,
        built_wonders_mask: u64,
    ) -> ChronicleMeta {
        let clean_name = if name.trim().is_empty() {
            "New Chronicle"
        } else {
            name.trim()
        };
        let clean_seed = if seed.trim().is_empty() {
            format!("{}", now_epoch() % 999_999_999 + 1000)
        } else {
            seed.trim().to_owned()
        };
        let meta = create_chronicle_on_disk(
            &self.home_dir,
            clean_name,
            &clean_seed,
            gamemode,
            built_wonders_mask,
        );
        self.settings.active_chronicle = Some(meta.slug.clone());
        self.save_settings();
        self.chronicles.insert(0, meta.clone());
        meta
    }

    pub fn remake_chronicle(&self, slug: &str) {
        let dir = self.chronicle_dir(slug);
        let _ = std::fs::remove_dir_all(dir.join("server/world"));
        let _ = std::fs::remove_dir_all(dir.join("client/server-terrain"));
        let _ = std::fs::remove_dir_all(dir.join("home/server-terrain"));
    }
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn slugify(name: &str, home_dir: &Path) -> String {
    let base: String = name
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .to_owned();
    let base = if base.is_empty() {
        "chronicle".to_owned()
    } else {
        base
    };
    let mut candidate = base.clone();
    let mut n = 2u32;
    while home_dir.join("chronicles").join(&candidate).exists() {
        candidate = format!("{base}-{n}");
        n += 1;
    }
    candidate
}

fn parse_seed_i64(seed_str: &str) -> i64 {
    if let Ok(n) = seed_str.trim().parse::<i64>() {
        return n;
    }
    // Java String.hashCode compatible fallback
    let mut h: i32 = 0;
    for b in seed_str.bytes() {
        h = h.wrapping_mul(31).wrapping_add(i32::from(b));
    }
    i64::from(h)
}

fn create_chronicle_on_disk(
    home_dir: &Path,
    name: &str,
    seed: &str,
    gamemode: &str,
    built_wonders_mask: u64,
) -> ChronicleMeta {
    let slug = slugify(name, home_dir);
    let dir = home_dir.join("chronicles").join(&slug);
    let _ = std::fs::create_dir_all(dir.join("server"));
    let _ = std::fs::create_dir_all(dir.join("client"));
    let _ = std::fs::create_dir_all(dir.join("home"));

    // Fast deterministic RegionKind lookup for the launcher badge using canonical guildmark-world!
    let seed_num = parse_seed_i64(seed);
    let gm_world = GuildmarkWorld::new(WorldgenVersion::LATEST, seed_num);
    let (sx, _, sz) = gm_world.find_spawn_position();
    let spawn_region = gm_world
        .sample_column_fast_lod(sx, sz)
        .region
        .kind
        .map_or("Heartland", |k| match k {
            guildmark_world::RegionKind::Heartland => "Heartland",
            guildmark_world::RegionKind::Wildwood => "Wildwood",
            guildmark_world::RegionKind::Marsh => "Rotting Marsh",
            guildmark_world::RegionKind::Frozen => "Frozen Peaks",
            guildmark_world::RegionKind::Ashen => "Ashen Highlands",
            guildmark_world::RegionKind::Crags => "High Crags",
            guildmark_world::RegionKind::Dunes => "Shifting Dunes",
            guildmark_world::RegionKind::Steppe => "Sunlit Steppe",
            guildmark_world::RegionKind::Jungle => "Deep Jungle",
            guildmark_world::RegionKind::Sea => "Open Sea",
            guildmark_world::RegionKind::Mushroom => "Fungal Isles",
            _ => "Heartland",
        })
        .to_owned();

    let now = now_epoch();
    let meta = ChronicleMeta {
        slug,
        name: name.to_owned(),
        seed: seed.to_owned(),
        gamemode: gamemode.to_owned(),
        worldgen_version: WorldgenVersion::LATEST.as_u32(),
        world_era: if built_wonders_mask != 0 { 5 } else { 1 },
        built_wonders_mask,
        spawn_region,
        last_played_epoch: now,
        created_epoch: now,
    };
    write_chronicle_meta(&dir, &meta);
    meta
}

fn write_chronicle_meta(dir: &Path, meta: &ChronicleMeta) {
    if let Ok(toml_str) = toml::to_string_pretty(meta) {
        let _ = std::fs::write(dir.join("chronicle.toml"), toml_str);
    }
}

fn scan_chronicles(home_dir: &Path) -> Vec<ChronicleMeta> {
    let mut list = Vec::new();
    let Ok(entries) = std::fs::read_dir(home_dir.join("chronicles")) else {
        return list;
    };
    for entry in entries.flatten() {
        let meta_path = entry.path().join("chronicle.toml");
        if let Ok(raw) = std::fs::read_to_string(&meta_path)
            && let Ok(meta) = toml::from_str::<ChronicleMeta>(&raw)
        {
            list.push(meta);
        }
    }
    list.sort_by_key(|a| std::cmp::Reverse(a.last_played_epoch));
    list
}

fn load_or_create_identity(home_dir: &Path) -> OfflineIdentity {
    let path = home_dir.join("offline_identity.json");
    if let Ok(raw) = std::fs::read_to_string(&path)
        && let Ok(id) = serde_json::from_str::<OfflineIdentity>(&raw)
    {
        return id;
    }
    let id = OfflineIdentity {
        player_uuid: Uuid::new_v4().to_string(),
        player_name: std::env::var("GUILDMARK_PLAYER").unwrap_or_else(|_| "Vaspy".to_owned()),
    };
    save_identity(home_dir, &id);
    id
}

fn save_identity(home_dir: &Path, id: &OfflineIdentity) {
    if let Ok(json) = serde_json::to_string_pretty(id) {
        let _ = std::fs::write(home_dir.join("offline_identity.json"), json);
    }
}

fn first_existing(candidates: &[PathBuf]) -> PathBuf {
    candidates
        .iter()
        .find(|p| p.exists())
        .cloned()
        .unwrap_or_else(|| candidates[0].clone())
}

fn load_or_default_settings(home_dir: &Path) -> LauncherSettings {
    let path = home_dir.join("settings.toml");
    if let Ok(raw) = std::fs::read_to_string(&path)
        && let Ok(s) = toml::from_str::<LauncherSettings>(&raw)
    {
        return s;
    }

    let user_home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/home/ransom"));
    let data_local = dirs::data_local_dir().unwrap_or_else(|| user_home.join(".local/share"));

    let pumpkin_bin = first_existing(&[
        PathBuf::from("/home/ransom/.t3/worktrees/Pumpkin/t3-2eef95f6-812ba19077fe7fda/target/prof-fast/pumpkin"),
        user_home.join("Projekte/Pumpkin/target/prof-fast/pumpkin"),
        user_home.join("Projekte/Pumpkin/target/release-native/pumpkin"),
    ]);
    let horizon_bin = first_existing(&[
        user_home.join("Projekte/horizon/target/fast/horizon-client"),
        data_local.join("horizon-launcher/versions/punypumpkin-lod-fe4c662/horizon-client"),
    ]);
    let resources_dir = first_existing(&[
        data_local.join("horizon-launcher/versions/punypumpkin-lod-fe4c662/.local/horizon-client/26.3"),
        user_home.join("Projekte/horizon/.local/horizon-client/26.3"),
    ]);
    let guildmark_assets_dir = first_existing(&[
        user_home.join("Projekte/Guildmark/src/main/resources"),
    ]);

    LauncherSettings {
        active_chronicle: None,
        lod_distance: 256,
        render_distance: 24,
        prewarm_sidecar: true,
        music_enabled: true,
        sfx_enabled: true,
        pumpkin_bin,
        horizon_bin,
        resources_dir,
        guildmark_assets_dir,
    }
}

fn save_settings(home_dir: &Path, settings: &LauncherSettings) {
    if let Ok(toml_str) = toml::to_string_pretty(settings) {
        let _ = std::fs::write(home_dir.join("settings.toml"), toml_str);
    }
}
