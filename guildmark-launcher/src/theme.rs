//! Dark-iron & burnished-gold RPG design tokens and real embedded raster assets for
//! Guildmark Launcher (`gpui-fast`).

use std::sync::{Arc, OnceLock};

use gpui::{Hsla, Image, ImageFormat, rgba};

// Real painted/photorealistic raster assets (ZERO flat SVG slop!)
const HERO_BACKDROP_PNG: &[u8] = include_bytes!("../assets/hero_backdrop.png");
const GUILD_CREST_PNG: &[u8] = include_bytes!("../assets/guild_crest.png");
const IRON_PLATE_PNG: &[u8] = include_bytes!("../assets/iron_plate.png");
const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");

/// Pre-decoded static launcher imagery shared across frames with zero per-frame allocations.
pub struct LauncherArt {
    pub hero_backdrop: Arc<Image>,
    pub guild_crest: Arc<Image>,
    pub iron_plate: Arc<Image>,
    pub logo: Arc<Image>,
}

static ART: OnceLock<LauncherArt> = OnceLock::new();

#[must_use]
pub fn art() -> &'static LauncherArt {
    ART.get_or_init(|| LauncherArt {
        hero_backdrop: Arc::new(Image::from_bytes(
            ImageFormat::Png,
            HERO_BACKDROP_PNG.to_vec(),
        )),
        guild_crest: Arc::new(Image::from_bytes(
            ImageFormat::Png,
            GUILD_CREST_PNG.to_vec(),
        )),
        iron_plate: Arc::new(Image::from_bytes(
            ImageFormat::Png,
            IRON_PLATE_PNG.to_vec(),
        )),
        logo: Arc::new(Image::from_bytes(ImageFormat::Png, LOGO_PNG.to_vec())),
    })
}

/// Forged dark iron base (`#111317`).
pub fn iron_base() -> Hsla {
    rgba(0x1113_17FF).into()
}

/// Translucent forged iron panel surface (`#14161BE6`).
pub fn iron_panel() -> Hsla {
    rgba(0x1416_1BE6).into()
}

/// Recessed charcoal input/card well (`#0B0D10E0`).
pub fn iron_well() -> Hsla {
    rgba(0x0B0D_10E0).into()
}

/// Elevated iron hover tint (`#232730EE`).
pub fn iron_hover() -> Hsla {
    rgba(0x2327_30EE).into()
}

/// Burnished antique gold border (`#C8A253`).
pub fn gold_border() -> Hsla {
    rgba(0xC8A2_53FF).into()
}

/// Subtle aged-gold hairline (`#C8A25366`).
pub fn gold_subtle() -> Hsla {
    rgba(0xC8A2_5366).into()
}

/// Highlighted burnished gold (`#E6C472`).
pub fn gold_bright() -> Hsla {
    rgba(0xE6C4_72FF).into()
}

/// Warm Wardfire ember accent (`#E8833A`).
pub fn ember_glow() -> Hsla {
    rgba(0xE883_3AFF).into()
}

/// Soft Wardfire ember wash (`#E8833A38`).
pub fn ember_wash() -> Hsla {
    rgba(0xE883_3A38).into()
}

/// Warm parchment primary text (`#EFE4CE`).
pub fn parchment() -> Hsla {
    rgba(0xEFE4_CEFF).into()
}

/// Muted pewter secondary text (`#A39C8F`).
pub fn pewter() -> Hsla {
    rgba(0xA39C_8FFF).into()
}

/// Deep atmospheric scrim over hero art bottom/top (`#0A0C10C8`).
pub fn scrim_dark() -> Hsla {
    rgba(0x0A0C_10C8).into()
}

/// Lighter top header scrim (`#0A0C1096`).
pub fn scrim_soft() -> Hsla {
    rgba(0x0A0C_1096).into()
}

/// Modal backdrop dimmer (`#06070ACC`).
pub fn modal_dim() -> Hsla {
    rgba(0x0607_0ACC).into()
}

/// Warm emerald status badge (`#5BB882`).
pub fn emerald() -> Hsla {
    rgba(0x5BB8_82FF).into()
}

/// Soft emerald badge fill (`#1D3B2AC8`).
pub fn emerald_fill() -> Hsla {
    rgba(0x1D3B_2AC8).into()
}

/// Warning/error crimson (`#D8645A`).
pub fn crimson() -> Hsla {
    rgba(0xD864_5AFF).into()
}

/// Wardfire blue-gold highlight (`#6BC8E8`).
pub fn wardfire_blue() -> Hsla {
    rgba(0x6BC8_E8FF).into()
}
