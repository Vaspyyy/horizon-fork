//! Supervised local PunyPumpkin sidecar lifecycle, background pre-warming, and
//! zero-title-screen PunyHorizon (`--quickPlayMultiplayer`) process launching.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::chronicle::{ChronicleMeta, LauncherSettings, OfflineIdentity};

/// Active supervised PunyPumpkin sidecar process running on `127.0.0.1:<port>`.
pub struct RunningSidecar {
    pub slug: String,
    pub port: u16,
    pub boot_ms: u64,
    pub worldgen_version: u32,
    child: Child,
}

impl RunningSidecar {
    /// Checks if the sidecar process is still alive.
    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Gracefully terminates PunyPumpkin so `Pump` v2 chunks & metadata flush cleanly.
    pub fn stop(mut self) {
        self.stop_inner();
    }

    fn stop_inner(&mut self) {
        #[cfg(unix)]
        {
            let pid = self.child.id();
            let _ = Command::new("kill")
                .args(["-TERM", &pid.to_string()])
                .status();
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                if !matches!(self.child.try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for RunningSidecar {
    fn drop(&mut self) {
        self.stop_inner();
    }
}

/// Ensures the Chronicle's `server/pumpkin.toml` exists with lean local-sidecar defaults.
pub fn write_sidecar_config(server_dir: &Path, meta: &ChronicleMeta, view_distance: u32) -> std::io::Result<()> {
    std::fs::create_dir_all(server_dir)?;
    let cfg = format!(
        r#"seed = "{seed}"
default_difficulty = "Normal"
op_permission_level = 4
allow_nether = true
allow_end = true
hardcore = false
tps = 20.0
default_gamemode = "{gamemode}"
force_gamemode = false
scrub_ips = false
use_favicon = false
default_level_name = "world"
allow_chat_reports = false
white_list = false
enforce_whitelist = false
accepts_transfers = true
allow_flight = true
spawn_protection = 0
initial_enabled_packs = ["vanilla"]
initial_disabled_packs = []

[logging]
enabled = true
level = "info"
threads = false
thread_ids = false
target = false
color = false
timestamp = false
file = "latest.log"

[world]
lighting = "default"
autosave_ticks = 6000

[world.chunk]
type = "pump"

[networking.java]
enabled = true
address = "127.0.0.1:0"
encryption = false
online_mode = false
max_players = 8
view_distance = {view_distance}
simulation_distance = 12
keep_alive_time = 15
motd = "Guildmark Chronicle — {name}"

[networking.java.compression]
enabled = true
threshold = 512
level = 1

[networking.bedrock]
enabled = false
"#,
        seed = meta.seed,
        gamemode = meta.gamemode,
        view_distance = view_distance.clamp(8, 32),
        name = meta.name.replace('"', "'"),
    );
    std::fs::write(server_dir.join("pumpkin.toml"), cfg)
}

/// Spawns PunyPumpkin as a supervised sidecar on an ephemeral `127.0.0.1:0` port and waits
/// for its machine-readable `GUILDMARK_READY port=<N>` stdout signal (~15–40 ms).
pub fn spawn_sidecar(
    chronicle_dir: &Path,
    meta: &ChronicleMeta,
    settings: &LauncherSettings,
) -> Result<RunningSidecar, String> {
    if !settings.pumpkin_bin.is_file() {
        return Err(format!(
            "PunyPumpkin binary not found at {}",
            settings.pumpkin_bin.display()
        ));
    }
    let server_dir = chronicle_dir.join("server");
    write_sidecar_config(&server_dir, meta, settings.render_distance)
        .map_err(|e| format!("failed to write pumpkin.toml: {e}"))?;

    let ready_file = server_dir.join("sidecar_ready.json");
    let _ = std::fs::remove_file(&ready_file);
    let my_pid = std::process::id().to_string();

    let start = Instant::now();
    let mut cmd = Command::new(&settings.pumpkin_bin);
    cmd.args([
        "--world",
        &server_dir.to_string_lossy(),
        "--bind",
        "127.0.0.1:0",
        "--offline",
        "--seed",
        &meta.seed,
        "--gamemode",
        &meta.gamemode,
        "--parent-pid",
        &my_pid,
        "--ready-file",
        &ready_file.to_string_lossy(),
    ])
    .env(
        "GUILDMARK_WONDERS_MASK",
        meta.built_wonders_mask.to_string(),
    )
    .stdout(Stdio::piped())
    .stderr(Stdio::null());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn PunyPumpkin: {e}"))?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "PunyPumpkin stdout pipe missing".to_owned())?;

    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let mut ready_port: Option<u16> = None;
    let mut wg_ver = meta.worldgen_version;

    // Drain stdout until `GUILDMARK_READY` arrives, then hand stdout off to a drainer thread
    // so the pipe never fills up!
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        if let Some(rest) = line.trim().strip_prefix("GUILDMARK_READY ") {
            for tok in rest.split_whitespace() {
                if let Some(p) = tok.strip_prefix("port=") {
                    ready_port = p.parse().ok();
                } else if let Some(v) = tok.strip_prefix("worldgen_version=")
                    && let Ok(parsed) = v.parse()
                {
                    wg_ver = parsed;
                }
            }
            break;
        }
        line.clear();
    }

    let Some(port) = ready_port else {
        let _ = child.kill();
        return Err("PunyPumpkin exited before signaling GUILDMARK_READY".to_owned());
    };

    // Keep draining stdout in background so PunyPumpkin logging never blocks on a full pipe.
    let _ = std::thread::Builder::new()
        .name("sidecar-stdout-drain".into())
        .spawn(move || {
            let mut sink = String::new();
            while reader.read_line(&mut sink).unwrap_or(0) > 0 {
                sink.clear();
            }
        });

    Ok(RunningSidecar {
        slug: meta.slug.clone(),
        port,
        boot_ms: start.elapsed().as_millis() as u64,
        worldgen_version: wg_ver,
        child,
    })
}

/// Prepares the Chronicle's isolated client game dir (copying user's keybinds/options once,
/// symlinking shaderpacks/resourcepacks, and writing `lodDistance` into `horizon-graphics.txt`).
pub fn prepare_client_dir(
    chronicle_dir: &Path,
    settings: &LauncherSettings,
) -> (PathBuf, PathBuf) {
    let game_dir = chronicle_dir.join("client");
    let home_dir = chronicle_dir.join("home");
    let _ = std::fs::create_dir_all(&game_dir);
    let _ = std::fs::create_dir_all(&home_dir);

    if let Some(data_local) = dirs::data_local_dir() {
        let main_horizon = data_local.join("horizon");
        for cfg in ["options.txt", "horizon-graphics.txt", "horizon-extras.txt"] {
            let dst = game_dir.join(cfg);
            let src = main_horizon.join(cfg);
            if !dst.exists() && src.is_file() {
                let _ = std::fs::copy(&src, &dst);
            }
        }
        #[cfg(unix)]
        for dir_name in ["shaderpacks", "resourcepacks"] {
            let dst = game_dir.join(dir_name);
            let src = main_horizon.join(dir_name);
            if !dst.exists() && src.is_dir() {
                let _ = std::os::unix::fs::symlink(&src, &dst);
            }
        }
    }

    // Apply user's Guildmark Launcher LOD distance into `horizon-graphics.txt`.
    let gfx_path = game_dir.join("horizon-graphics.txt");
    let target_lod = format!("lodDistance:{}", settings.lod_distance);
    if let Ok(raw) = std::fs::read_to_string(&gfx_path) {
        let mut found = false;
        let mut lines: Vec<String> = raw
            .lines()
            .map(|l| {
                if l.starts_with("lodDistance:") {
                    found = true;
                    target_lod.clone()
                } else {
                    l.to_owned()
                }
            })
            .collect();
        if !found {
            lines.push(target_lod);
        }
        let _ = std::fs::write(&gfx_path, lines.join("\n") + "\n");
    } else {
        let _ = std::fs::write(&gfx_path, format!("{target_lod}\nfarDetail:full\n"));
    }

    (game_dir, home_dir)
}

/// Launches PunyHorizon straight into `target_addr` via `--quickPlayMultiplayer` (zero MC title screen).
pub fn spawn_horizon_client(
    chronicle_dir: &Path,
    target_addr: &str,
    settings: &LauncherSettings,
    identity: &OfflineIdentity,
) -> Result<Child, String> {
    if !settings.horizon_bin.is_file() {
        return Err(format!(
            "PunyHorizon binary not found at {}",
            settings.horizon_bin.display()
        ));
    }
    if !settings.resources_dir.is_dir() {
        return Err(format!(
            "MC 26.3 prepared resources not found at {}",
            settings.resources_dir.display()
        ));
    }

    let (game_dir, home_dir) = prepare_client_dir(chronicle_dir, settings);

    let mut cmd = Command::new(&settings.horizon_bin);
    cmd.env("HORIZON_HOME", &home_dir)
        .env("HORIZON_LAUNCHER_NO_SELF_UPDATE", "1")
        .args([
            "--resources",
            &settings.resources_dir.to_string_lossy(),
            "--game-dir",
            &game_dir.to_string_lossy(),
            "--home",
            &home_dir.to_string_lossy(),
            "--render-distance",
            &settings.render_distance.to_string(),
            "--name",
            &identity.player_name,
            "--quickPlayMultiplayer",
            target_addr,
        ]);
    let dev_assets = std::env::var("GUILDMARK_ASSETS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/home/ransom/Projekte/Guildmark/src/main/resources"));
    if dev_assets.join("assets").join("guildmark").is_dir() {
        cmd.args(["--guildmark-assets", &dev_assets.to_string_lossy()]);
    }
    cmd.spawn()
        .map_err(|e| format!("failed to launch PunyHorizon: {e}"))
}
