//! Refined dark-fantasy RPG palette tokens, engraved serif font constants, and separated
//! layered raster UI assets for Guildmark Launcher (`gpui-fast`).

use std::sync::{Arc, OnceLock};

use gpui::{Hsla, Image, ImageFormat, rgba};

// Separated production raster layers (zero monolithic mockups, zero flat SVG slop)
const BACKDROP_PNG: &[u8] = include_bytes!("../assets/backdrop.png");
const CHARTER_BANNER_PNG: &[u8] = include_bytes!("../assets/charter_banner.png");
const PARCHMENT_CARD_PNG: &[u8] = include_bytes!("../assets/parchment_card.png");
const BTN_CONTINUE_PNG: &[u8] = include_bytes!("../assets/btn_continue_plaque.png");
const BTN_SECONDARY_PNG: &[u8] = include_bytes!("../assets/btn_secondary_plaque.png");
const WAX_SEAL_PNG: &[u8] = include_bytes!("../assets/wax_seal.png");
const CREST_EMBLEM_PNG: &[u8] = include_bytes!("../assets/crest_emblem.png");
const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");

/// High-contrast engraved display serif for titles & primary plaques.
pub const FONT_DISPLAY: &str = "Noto Serif Display";
/// Authentic book serif for parchment Chronicle folio text & lore.
pub const FONT_SERIF: &str = "Noto Serif";
/// Clean readable sans-serif for compact metadata & settings controls.
pub const FONT_UI: &str = "Noto Sans";

/// Pre-decoded separated launcher imagery shared across frames with zero per-frame allocations.
pub struct LauncherArt {
    pub backdrop: Arc<Image>,
    pub charter_banner: Arc<Image>,
    pub parchment_card: Arc<Image>,
    pub btn_continue: Arc<Image>,
    pub btn_secondary: Arc<Image>,
    pub wax_seal: Arc<Image>,
    pub crest_emblem: Arc<Image>,
    pub logo: Arc<Image>,
}

static ART: OnceLock<LauncherArt> = OnceLock::new();

#[must_use]
pub fn art() -> &'static LauncherArt {
    ART.get_or_init(|| LauncherArt {
        backdrop: Arc::new(Image::from_bytes(ImageFormat::Png, BACKDROP_PNG.to_vec())),
        charter_banner: Arc::new(Image::from_bytes(
            ImageFormat::Png,
            CHARTER_BANNER_PNG.to_vec(),
        )),
        parchment_card: Arc::new(Image::from_bytes(
            ImageFormat::Png,
            PARCHMENT_CARD_PNG.to_vec(),
        )),
        btn_continue: Arc::new(Image::from_bytes(
            ImageFormat::Png,
            BTN_CONTINUE_PNG.to_vec(),
        )),
        btn_secondary: Arc::new(Image::from_bytes(
            ImageFormat::Png,
            BTN_SECONDARY_PNG.to_vec(),
        )),
        wax_seal: Arc::new(Image::from_bytes(ImageFormat::Png, WAX_SEAL_PNG.to_vec())),
        crest_emblem: Arc::new(Image::from_bytes(
            ImageFormat::Png,
            CREST_EMBLEM_PNG.to_vec(),
        )),
        logo: Arc::new(Image::from_bytes(ImageFormat::Png, LOGO_PNG.to_vec())),
    })
}

// --- Dark Obsidian & Brushed Bronze Chrome ---

pub fn obsidian() -> Hsla {
    rgba(0x0E10_14FF).into()
}

pub fn obsidian_glass() -> Hsla {
    rgba(0x1013_19CC).into()
}

pub fn obsidian_drawer() -> Hsla {
    rgba(0x1114_1AF2).into()
}

pub fn obsidian_well() -> Hsla {
    rgba(0x090B_0EE6).into()
}

pub fn obsidian_hover() -> Hsla {
    rgba(0x1F24_2EE6).into()
}

pub fn modal_dim() -> Hsla {
    rgba(0x0607_0AB8).into()
}

// --- Tarnished Brass & Warm Gold Accents ---

pub fn gold_border() -> Hsla {
    rgba(0xB898_58FF).into()
}

pub fn gold_hairline() -> Hsla {
    rgba(0xB898_5852).into()
}

pub fn gold_bright() -> Hsla {
    rgba(0xE8CC_88FF).into()
}

pub fn gold_muted() -> Hsla {
    rgba(0xA68D_5EFF).into()
}

pub fn parchment_light() -> Hsla {
    rgba(0xF0E5_CEFF).into()
}

pub fn pewter() -> Hsla {
    rgba(0x9E97_8AFF).into()
}

pub fn ember_glow() -> Hsla {
    rgba(0xE48B_3EFF).into()
}

pub fn emerald() -> Hsla {
    rgba(0x63B8_84FF).into()
}

pub fn crimson_text() -> Hsla {
    rgba(0xDF6C_62FF).into()
}

pub fn hover_warm_wash() -> Hsla {
    rgba(0xF6C8_7818).into()
}

pub fn hover_slate_wash() -> Hsla {
    rgba(0xFFF6_E012).into()
}

// --- Sepia Ink on Antique Parchment Folio ---

pub fn ink_dark() -> Hsla {
    rgba(0x2118_10FF).into()
}

pub fn ink_body() -> Hsla {
    rgba(0x3B2E_21FF).into()
}

pub fn ink_muted() -> Hsla {
    rgba(0x6350_3CFF).into()
}

pub fn ink_rule() -> Hsla {
    rgba(0x8A71_5366).into()
}

pub fn ink_crimson() -> Hsla {
    rgba(0x7D1E_19FF).into()
}
