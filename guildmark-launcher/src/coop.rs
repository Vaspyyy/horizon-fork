//! 1-Click Encrypted Co-Op via Horizon's `horizon-friends` crate (`SPAKE2 + ChaCha20-Poly1305`,
//! UPnP/PCP/NAT-PMP + STUN + Tailscale/LAN, zero official central servers).
//!
//! - **Host side (`CoopHost`)**: wraps `horizon_friends::Host` aimed at the local PunyPumpkin
//!   sidecar (`127.0.0.1:<sidecar_port>`), producing an encrypted Crockford-base32 invite code.
//! - **Guest side (`CoopGuestBridge`)**: joins a host's invite code via `horizon_friends::guest::join`,
//!   binds `tunnel.serve_loopback()`, and opens a local single-use plain-TCP loopback bridge
//!   (`127.0.0.1:<bridge_port>`) that writes the 16-byte `Loopback::token` on accept and pumps bytes
//!   bidirectionally — letting `horizon-client --quickPlayMultiplayer 127.0.0.1:<bridge_port>`
//!   connect transparently with zero changes to Horizon's layer boundaries.

use std::io::{self, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use horizon_friends::guest::{GuestConfig, Loopback};
use horizon_friends::host::{Host, HostConfig, HostEvent};
use horizon_friends::reach::Options as ReachOptions;
use horizon_friends::PathMode;

/// Minecraft 26.3 exact protocol version (`horizon_core::version::PROTOCOL_VERSION`).
pub const PROTOCOL_VERSION: i32 = 777;
/// Minecraft 26.3 version name.
pub const GAME_VERSION: &str = "26.3";

/// Live status snapshot of an active Co-Op Host session.
#[derive(Clone, Debug, Default)]
pub struct CoopHostSnapshot {
    pub invite_code: Option<String>,
    pub reach_summary: String,
    pub guest_sessions: usize,
    pub host_port: u16,
    pub sidecar_port: u16,
}

/// Active encrypted Co-Op host exposing a local PunyPumpkin sidecar.
pub struct CoopHost {
    host: Host,
    sidecar_port: u16,
    last_code: Option<String>,
}

fn env_flag(name: &str, default: bool) -> bool {
    match std::env::var(name).ok().as_deref() {
        Some("1" | "true" | "TRUE" | "yes") => true,
        Some("0" | "false" | "FALSE" | "no") => false,
        _ => default,
    }
}

fn default_reach_options() -> ReachOptions {
    let map_port = env_flag("HORIZON_FRIENDS_UPNP", true);
    let loopback = env_flag("HORIZON_FRIENDS_LOOPBACK", false);
    let stun = if env_flag("HORIZON_FRIENDS_STUN", map_port) {
        vec![
            "stun.l.google.com:19302".to_owned(),
            "stun.cloudflare.com:3478".to_owned(),
        ]
    } else {
        Vec::new()
    };
    ReachOptions {
        map_port,
        stun,
        loopback,
    }
}

impl CoopHost {
    /// Starts exposing `127.0.0.1:<sidecar_port>` over encrypted `horizon-friends`.
    pub fn start(sidecar_port: u16, direct_port: u16) -> Result<Self, String> {
        Self::start_with_reach(sidecar_port, direct_port, default_reach_options())
    }

    pub fn start_with_reach(
        sidecar_port: u16,
        direct_port: u16,
        reach: ReachOptions,
    ) -> Result<Self, String> {
        let cfg = HostConfig {
            lan: SocketAddr::from((Ipv4Addr::LOCALHOST, sidecar_port)),
            protocol: PROTOCOL_VERSION,
            game: GAME_VERSION.to_owned(),
            relay: std::env::var("GUILDMARK_COOP_RELAY")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            path: PathMode::from_env(),
            port: direct_port,
            reach,
        };
        let host = Host::start(cfg).map_err(|e| format!("failed to start Co-Op host: {e}"))?;
        Ok(Self {
            host,
            sidecar_port,
            last_code: None,
        })
    }

    /// Polls `horizon-friends` events and returns the latest status snapshot.
    pub fn poll_snapshot(&mut self) -> CoopHostSnapshot {
        for ev in self.host.poll() {
            if let HostEvent::Code(code) = ev {
                self.last_code = Some(code);
            }
        }
        let state = self.host.state();
        let invite_code = state.invite.or_else(|| self.last_code.clone());
        let summary = if state.summary.is_empty() {
            "Discovering local & internet endpoints...".to_owned()
        } else {
            state.summary
        };
        CoopHostSnapshot {
            invite_code,
            reach_summary: summary,
            guest_sessions: self.host.sessions(),
            host_port: state.port,
            sidecar_port: self.sidecar_port,
        }
    }

    pub fn stop(mut self) {
        self.host.stop();
    }
}

/// Single-use local plain-TCP bridge forwarding `127.0.0.1:<bridge_port>` into an
/// authenticated `horizon-friends` `Loopback` session (injecting its 16-byte secret token).
pub struct CoopGuestBridge {
    pub bridge_port: u16,
    pub direct: bool,
    stop: Arc<AtomicBool>,
    _bridge_thread: JoinHandle<()>,
    _loopback_thread: JoinHandle<()>,
}

impl CoopGuestBridge {
    /// Connects to a friend's invite code and exposes a plain-TCP loopback endpoint
    /// (`127.0.0.1:<bridge_port>`) suitable for `horizon-client --quickPlayMultiplayer`.
    pub fn connect(invite_code: &str) -> Result<Self, String> {
        let code = invite_code.trim();
        if code.is_empty() {
            return Err("Paste an invite code first.".to_owned());
        }
        let cfg = GuestConfig {
            code: code.to_owned(),
            relay: std::env::var("GUILDMARK_COOP_RELAY")
                .ok()
                .filter(|s| !s.trim().is_empty()),
            protocol: PROTOCOL_VERSION,
            game: GAME_VERSION.to_owned(),
            path: PathMode::from_env(),
        };
        let tunnel = horizon_friends::guest::join(&cfg).map_err(|e| e.to_string())?;
        let direct = tunnel.direct;
        let loopback = tunnel
            .serve_loopback()
            .map_err(|e| format!("failed to open guest loopback: {e}"))?;
        Self::wrap_loopback(loopback, direct)
    }

    fn wrap_loopback(loopback: Loopback, direct: bool) -> Result<Self, String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|e| format!("failed to bind plain bridge: {e}"))?;
        let bridge_port = listener
            .local_addr()
            .map_err(|e| e.to_string())?
            .port();
        listener
            .set_nonblocking(true)
            .map_err(|e| e.to_string())?;

        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&stop);
        let target_port = loopback.port;
        let token = loopback.token;
        let loopback_thread = loopback.thread;

        let bridge_thread = std::thread::Builder::new()
            .name("guildmark-coop-bridge".into())
            .spawn(move || {
                let deadline = std::time::Instant::now() + Duration::from_secs(30);
                let client_stream = loop {
                    if stop_flag.load(Ordering::Acquire) {
                        return;
                    }
                    match listener.accept() {
                        Ok((stream, addr)) if addr.ip().is_loopback() => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_nodelay(true);
                            break Some(stream);
                        }
                        Ok(_) => {}
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            if std::time::Instant::now() > deadline {
                                break None;
                            }
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(_) => break None,
                    }
                };
                drop(listener);
                let Some(client) = client_stream else {
                    return;
                };
                let Ok(mut upstream) =
                    TcpStream::connect((Ipv4Addr::LOCALHOST, target_port))
                else {
                    return;
                };
                let _ = upstream.set_nodelay(true);
                if upstream.write_all(&token).is_err() || upstream.flush().is_err() {
                    return;
                }
                pump_bidirectional(client, upstream);
            })
            .map_err(|e| format!("failed to spawn bridge thread: {e}"))?;

        Ok(Self {
            bridge_port,
            direct,
            stop,
            _bridge_thread: bridge_thread,
            _loopback_thread: loopback_thread,
        })
    }

    #[must_use]
    pub fn target_addr(&self) -> String {
        format!("127.0.0.1:{}", self.bridge_port)
    }
}

impl Drop for CoopGuestBridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn pump_bidirectional(a: TcpStream, b: TcpStream) {
    let Ok(mut a_read) = a.try_clone() else {
        return;
    };
    let Ok(mut b_write) = b.try_clone() else {
        return;
    };
    let mut b_read = b;
    let mut a_write = a;

    let t = std::thread::Builder::new()
        .name("guildmark-coop-a2b".into())
        .spawn(move || {
            let _ = io::copy(&mut a_read, &mut b_write);
            let _ = b_write.shutdown(Shutdown::Write);
        });
    let _ = io::copy(&mut b_read, &mut a_write);
    let _ = a_write.shutdown(Shutdown::Write);
    if let Ok(handle) = t {
        let _ = handle.join();
    }
}

/// Copies `text` to the system clipboard (best-effort; returns descriptive error on headless).
pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| format!("clipboard unavailable: {e}"))?;
    cb.set_text(text.to_owned())
        .map_err(|e| format!("clipboard copy failed: {e}"))
}

/// Reads plain text from the system clipboard (used by the Join Co-Op paste button).
pub fn read_from_clipboard() -> Result<String, String> {
    let mut cb = arboard::Clipboard::new().map_err(|e| format!("clipboard unavailable: {e}"))?;
    cb.get_text()
        .map_err(|e| format!("clipboard read failed: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::time::Instant;

    #[test]
    fn coop_host_and_guest_bridge_roundtrip_over_loopback() {
        // 1. Dummy local server mimicking PunyPumpkin on 127.0.0.1:0
        let server_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind dummy server");
        let sidecar_port = server_listener.local_addr().unwrap().port();
        let server_thread = std::thread::spawn(move || {
            let (mut conn, _) = server_listener.accept().expect("accept bridged guest");
            let mut buf = [0u8; 18];
            conn.read_exact(&mut buf).expect("read payload");
            assert_eq!(&buf, b"GUILDMARK_COOP_ACK");
            conn.write_all(b"WARDFIRE_VERIFIED!").expect("write reply");
            conn.flush().expect("flush reply");
        });

        // 2. Start encrypted Co-Op host on an ephemeral direct port (loopback-only for instant deterministic test)
        let mut host = CoopHost::start_with_reach(
            sidecar_port,
            0,
            ReachOptions {
                map_port: false,
                stun: Vec::new(),
                loopback: true,
            },
        )
        .expect("start CoopHost");
        let deadline = Instant::now() + Duration::from_secs(15);
        let invite_code = loop {
            let snap = host.poll_snapshot();
            if let Some(code) = snap.invite_code {
                break code;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for CoopHost invite code"
            );
            std::thread::sleep(Duration::from_millis(50));
        };
        assert!(!invite_code.is_empty(), "invite code should not be empty");

        // 3. Join via CoopGuestBridge (encrypted SPAKE2 + ChaCha20-Poly1305 tunnel)
        let bridge = CoopGuestBridge::connect(&invite_code).expect("join via CoopGuestBridge");
        assert!(bridge.direct, "loopback/LAN join should take direct path");

        // 4. Connect plain TCP client to bridge (just like `horizon-client --quickPlayMultiplayer`)
        let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, bridge.bridge_port))
            .expect("connect to guest bridge");
        client.write_all(b"GUILDMARK_COOP_ACK").expect("send payload");
        client.flush().expect("flush payload");

        let mut reply = [0u8; 18];
        client.read_exact(&mut reply).expect("read reply");
        assert_eq!(&reply, b"WARDFIRE_VERIFIED!");

        drop(client);
        server_thread.join().expect("server thread finished cleanly");
        host.stop();
    }
}
