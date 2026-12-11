//! Zero-conversion Guildmark orchestral menu music & forged-iron UI SFX playback
//! directly from `/home/ransom/Projekte/Guildmark/src/main/resources/assets/guildmark/sounds/`.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Non-blocking audio controller for launcher title music and UI click/hover cues.
pub struct LauncherAudio {
    assets_root: PathBuf,
    music_playing: Arc<AtomicBool>,
    sfx_enabled: Arc<AtomicBool>,
    no_audio: bool,
}

impl LauncherAudio {
    #[must_use]
    pub fn new(assets_root: PathBuf, music_enabled: bool, sfx_enabled: bool) -> Self {
        let no_audio = std::env::var("HORIZON_NO_AUDIO")
            .ok()
            .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
        let audio = Self {
            assets_root,
            music_playing: Arc::new(AtomicBool::new(false)),
            sfx_enabled: Arc::new(AtomicBool::new(sfx_enabled && !no_audio)),
            no_audio,
        };
        if music_enabled && !no_audio {
            audio.set_music(true);
        }
        audio
    }

    pub fn set_music(&self, enabled: bool) {
        if self.no_audio {
            return;
        }
        if !enabled {
            self.music_playing.store(false, Ordering::Release);
            return;
        }
        if self.music_playing.swap(true, Ordering::AcqRel) {
            return;
        }
        let path = self
            .assets_root
            .join("assets/guildmark/sounds/music/menu.ogg");
        if !path.is_file() {
            self.music_playing.store(false, Ordering::Release);
            return;
        }
        let flag = Arc::clone(&self.music_playing);
        let _ = std::thread::Builder::new()
            .name("guildmark-menu-music".into())
            .spawn(move || {
                while flag.load(Ordering::Acquire) {
                    if play_ogg_blocking(&path, 0.28, Some(&flag)).is_err() {
                        break;
                    }
                }
            });
    }

    pub fn set_sfx(&self, enabled: bool) {
        self.sfx_enabled
            .store(enabled && !self.no_audio, Ordering::Release);
    }

    /// Plays one of Guildmark's forged stone/iron UI sound effects asynchronously.
    pub fn play_ui(&self, clip_name: &'static str) {
        if self.no_audio || !self.sfx_enabled.load(Ordering::Acquire) {
            return;
        }
        let path = self
            .assets_root
            .join(format!("assets/guildmark/sounds/ui/{clip_name}.ogg"));
        if !path.is_file() {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("guildmark-ui-sfx".into())
            .spawn(move || {
                let _ = play_ogg_blocking(&path, 0.45, None);
            });
    }
}

impl Drop for LauncherAudio {
    fn drop(&mut self) {
        self.music_playing.store(false, Ordering::Release);
    }
}

fn decode_ogg_pcm(path: &Path) -> Result<(Vec<f32>, u32, usize), String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("ogg");

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| e.to_string())?;
    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| "no default audio track".to_owned())?;
    let track_id = track.id;
    let sample_rate = track.codec_params.sample_rate.unwrap_or(44_100);
    let channels = track.codec_params.channels.map_or(2, |c| c.count());

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| e.to_string())?;

    let mut pcm = Vec::new();
    while let Ok(packet) = format.next_packet() {
        if packet.track_id() != track_id {
            continue;
        }
        if let Ok(decoded) = decoder.decode(&packet) {
            let mut buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, *decoded.spec());
            buf.copy_interleaved_ref(decoded);
            pcm.extend_from_slice(buf.samples());
        }
    }
    Ok((pcm, sample_rate, channels))
}

fn play_ogg_blocking(path: &Path, gain: f32, keep_playing: Option<&AtomicBool>) -> Result<(), String> {
    let (pcm, src_rate, src_ch) = decode_ogg_pcm(path)?;
    if pcm.is_empty() || src_ch == 0 {
        return Ok(());
    }
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| "no audio output device".to_owned())?;
    let default_cfg = device.default_output_config().map_err(|e| e.to_string())?;
    let out_rate = default_cfg.sample_rate().0;
    let out_ch = default_cfg.channels() as usize;

    let src_frames = pcm.len() / src_ch;
    let ratio = f64::from(src_rate) / f64::from(out_rate);
    let total_out_frames = ((src_frames as f64) / ratio) as usize;
    let pcm = Arc::new(pcm);
    let done = Arc::new(AtomicBool::new(false));
    let done_cb = Arc::clone(&done);
    let mut frame_pos = 0usize;

    let stream = device
        .build_output_stream(
            &default_cfg.into(),
            move |data: &mut [f32], _| {
                for out_frame in data.chunks_mut(out_ch) {
                    if frame_pos >= total_out_frames {
                        for s in out_frame.iter_mut() {
                            *s = 0.0;
                        }
                        done_cb.store(true, Ordering::Release);
                        continue;
                    }
                    let src_idx = ((frame_pos as f64) * ratio) as usize;
                    let base = src_idx.min(src_frames.saturating_sub(1)) * src_ch;
                    for (c, sample) in out_frame.iter_mut().enumerate() {
                        let s = pcm[base + (c % src_ch)];
                        *sample = s * gain;
                    }
                    frame_pos += 1;
                }
            },
            |_| {},
            None,
        )
        .map_err(|e| e.to_string())?;

    stream.play().map_err(|e| e.to_string())?;
    while !done.load(Ordering::Acquire) {
        if let Some(flag) = keep_playing
            && !flag.load(Ordering::Acquire)
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    drop(stream);
    Ok(())
}
