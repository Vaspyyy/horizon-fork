//! Pure-Rust Titanic Continental far-LOD sampler for `PunyPumpkin` servers.
//!
//! Mirrors `crates/pumpkin-world/src/generation/continental.rs` 1-to-1 so Horizon
//! can render unvisited far-distance Vulkan LODs (128-512+ chunks) matching
//! PunyPumpkin's 1,024-tall Overworld from the first frame of login, while
//! observed/edited chunks from [`crate::server_terrain::ServerTerrain`] always
//! take priority over procedural LODs.

use crate::biome::Biomes;
use crate::lod::{Column, Surface};
use crate::streaming::{LodSampler, LodSource};
use horizon_world::registry::{BlockRegistry, BlockStateId};
use std::sync::Arc;

/// Standard Java play `custom_payload` channel sent by PunyPumpkin on Overworld login.
pub const CHANNEL: &str = "punypumpkin:continental_lod";

/// Overworld sea level (matches PunyPumpkin `continental::SEA_LEVEL`).
pub const SEA_LEVEL: i32 = 63;

/// Decoded `punypumpkin:continental_lod` handshake payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContinentalLodInfo {
    pub seed: u64,
    pub min_y: i32,
    pub height: i32,
}

/// Parses a `punypumpkin:continental_lod` custom payload (`[version=1, seed: u64 LE, min_y: i32 LE, height: i32 LE]`).
#[must_use]
pub fn parse_handshake(data: &[u8]) -> Option<ContinentalLodInfo> {
    if data.len() < 17 || data[0] != 1 {
        return None;
    }
    let seed = u64::from_le_bytes(data[1..9].try_into().ok()?);
    let min_y = i32::from_le_bytes(data[9..13].try_into().ok()?);
    let height = i32::from_le_bytes(data[13..17].try_into().ok()?);
    Some(ContinentalLodInfo {
        seed,
        min_y,
        height,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
enum BiomeKind {
    Ocean = 0,
    DeepOcean,
    ColdOcean,
    DeepColdOcean,
    FrozenOcean,
    DeepFrozenOcean,
    LukewarmOcean,
    DeepLukewarmOcean,
    WarmOcean,
    River,
    FrozenRiver,
    Badlands,
    ErodedBadlands,
    WoodedBadlands,
    FrozenPeaks,
    JaggedPeaks,
    StonyPeaks,
    SnowySlopes,
    Grove,
    CherryGrove,
    Meadow,
    Beach,
    SnowyBeach,
    StonyShore,
    Desert,
    SnowyTaiga,
    SnowyPlains,
    OldGrowthSpruceTaiga,
    OldGrowthPineTaiga,
    Taiga,
    DarkForest,
    Forest,
    BirchForest,
    Plains,
    FlowerForest,
    MangroveSwamp,
    Jungle,
    SparseJungle,
    Savanna,
    SavannaPlateau,
}

const BIOME_NAMES: [&str; 40] = [
    "minecraft:ocean",
    "minecraft:deep_ocean",
    "minecraft:cold_ocean",
    "minecraft:deep_cold_ocean",
    "minecraft:frozen_ocean",
    "minecraft:deep_frozen_ocean",
    "minecraft:lukewarm_ocean",
    "minecraft:deep_lukewarm_ocean",
    "minecraft:warm_ocean",
    "minecraft:river",
    "minecraft:frozen_river",
    "minecraft:badlands",
    "minecraft:eroded_badlands",
    "minecraft:wooded_badlands",
    "minecraft:frozen_peaks",
    "minecraft:jagged_peaks",
    "minecraft:stony_peaks",
    "minecraft:snowy_slopes",
    "minecraft:grove",
    "minecraft:cherry_grove",
    "minecraft:meadow",
    "minecraft:beach",
    "minecraft:snowy_beach",
    "minecraft:stony_shore",
    "minecraft:desert",
    "minecraft:snowy_taiga",
    "minecraft:snowy_plains",
    "minecraft:old_growth_spruce_taiga",
    "minecraft:old_growth_pine_taiga",
    "minecraft:taiga",
    "minecraft:dark_forest",
    "minecraft:forest",
    "minecraft:birch_forest",
    "minecraft:plains",
    "minecraft:flower_forest",
    "minecraft:mangrove_swamp",
    "minecraft:jungle",
    "minecraft:sparse_jungle",
    "minecraft:savanna",
    "minecraft:savanna_plateau",
];

#[derive(Clone, Copy, Debug)]
struct PaletteBlocks {
    stone: BlockStateId,
    andesite: BlockStateId,
    grass: BlockStateId,
    sand: BlockStateId,
    sandstone: BlockStateId,
    gravel: BlockStateId,
    snow_block: BlockStateId,
    podzol: BlockStateId,
    mud: BlockStateId,
    clay: BlockStateId,
    water: BlockStateId,
    terracotta_bands: [BlockStateId; 16],
}

impl PaletteBlocks {
    fn from_registry(registry: &BlockRegistry) -> Self {
        let stone = registry
            .default_state("minecraft:stone")
            .unwrap_or(BlockStateId(1));
        let get = |name: &str| registry.default_state(name).unwrap_or(stone);
        let tc = get("minecraft:terracotta");
        let orange = get("minecraft:orange_terracotta");
        let yellow = get("minecraft:yellow_terracotta");
        let brown = get("minecraft:brown_terracotta");
        let red = get("minecraft:red_terracotta");
        let lgray = get("minecraft:light_gray_terracotta");
        let white = get("minecraft:white_terracotta");
        Self {
            stone,
            andesite: get("minecraft:andesite"),
            grass: get("minecraft:grass_block"),
            sand: get("minecraft:sand"),
            sandstone: get("minecraft:sandstone"),
            gravel: get("minecraft:gravel"),
            snow_block: get("minecraft:snow_block"),
            podzol: get("minecraft:podzol"),
            mud: get("minecraft:mud"),
            clay: get("minecraft:clay"),
            water: get("minecraft:water"),
            terracotta_bands: [
                tc, orange, tc, yellow, tc, brown, red, orange, tc, lgray, tc, red, brown, orange,
                white, tc,
            ],
        }
    }

    #[inline]
    fn badlands_strata(&self, x: i32, y: i32, z: i32) -> BlockStateId {
        let tilt = ((x >> 5) + (z >> 6)) & 3;
        let idx = ((y >> 1) + tilt).rem_euclid(16) as usize;
        self.terracotta_bands[idx]
    }
}

#[derive(Clone, Copy, Debug)]
struct ColumnSample {
    surface_y: i32,
    is_ocean: bool,
    is_river: bool,
    bank_factor: f32,
    badlands_weight: f32,
    desert_weight: f32,
    effective_temp: f32,
    biome: BiomeKind,
}

#[derive(Clone, Debug)]
struct ContinentalSeeds {
    continent_seed: u64,
    warp_x_seed: u64,
    warp_z_seed: u64,
    river_a_seed: u64,
    river_b_seed: u64,
    river_warp_x_seed: u64,
    river_warp_z_seed: u64,
    temp_seed: u64,
    moisture_seed: u64,
    hills_seed: u64,
    mountain_chain_seed: u64,
    mountain_ridge_seed: u64,
    badlands_seed: u64,
    dune_seed: u64,
    detail_seed: u64,
}

impl ContinentalSeeds {
    const fn new(seed: u64) -> Self {
        const fn mix(mut x: u64) -> u64 {
            x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            x ^ (x >> 31)
        }
        let s1 = mix(seed);
        let s2 = mix(s1);
        let s3 = mix(s2);
        let s4 = mix(s3);
        let s5 = mix(s4);
        let s6 = mix(s5);
        let s7 = mix(s6);
        let s8 = mix(s7);
        let s9 = mix(s8);
        let s10 = mix(s9);
        let s11 = mix(s10);
        let s12 = mix(s11);
        let s13 = mix(s12);
        let s14 = mix(s13);
        let s15 = mix(s14);
        Self {
            continent_seed: s1,
            warp_x_seed: s2,
            warp_z_seed: s3,
            river_a_seed: s4,
            river_b_seed: s5,
            river_warp_x_seed: s6,
            river_warp_z_seed: s7,
            temp_seed: s8,
            moisture_seed: s9,
            hills_seed: s10,
            mountain_chain_seed: s11,
            mountain_ridge_seed: s12,
            badlands_seed: s13,
            dune_seed: s14,
            detail_seed: s15,
        }
    }

    fn sample_column(&self, x: i32, z: i32) -> ColumnSample {
        let fx = f64::from(x);
        let fz = f64::from(z);

        let wx = fbm2(fx / 3600.0, fz / 3600.0, self.warp_x_seed, 2) * 1050.0;
        let wz = fbm2(fx / 3600.0, fz / 3600.0, self.warp_z_seed, 2) * 1050.0;
        let px = fx + wx;
        let pz = fz + wz;

        let cont_macro = fbm2(px / 8200.0, pz / 8200.0, self.continent_seed, 4);
        let cont_coast = fbm2(fx / 1600.0, fz / 1600.0, self.detail_seed ^ 0x51A7, 2) * 0.085;
        let origin_dist = fx.hypot(fz);
        let spawn_lift = 0.26 * smoothstep(4200.0, 1100.0, origin_dist);
        let continent = cont_macro + cont_coast + spawn_lift;

        let temp_base = (fbm2(px / 6200.0, pz / 6200.0, self.temp_seed, 3) * 1.32).clamp(-1.0, 1.0);
        let moisture =
            (fbm2(px / 5400.0, pz / 5400.0, self.moisture_seed, 3) * 1.32).clamp(-1.0, 1.0);

        let is_ocean = continent < 0.0;
        let land_mask = smoothstep(-0.015, 0.14, continent);

        let ocean_h = if continent < -0.22 {
            let deep = smoothstep(-0.22, -0.68, continent);
            let abyss_detail = fbm2(fx / 620.0, fz / 620.0, self.detail_seed, 2) * 6.5;
            lerp(42.0, 18.0, deep) + abyss_detail
        } else {
            let shelf = smoothstep(-0.22, 0.0, continent);
            lerp(42.0, 62.2, shelf)
        };

        let plains_undulation =
            (fbm2(fx / 1350.0, fz / 1350.0, self.detail_seed, 3) * 0.5 + 0.5) * 24.0;
        let base_land = f64::from(SEA_LEVEL) + 3.0 + continent.max(0.0) * 26.0 + plains_undulation;

        let desert_w = smoothstep(0.10, 0.35, temp_base) * smoothstep(0.10, -0.20, moisture);
        let dune_swell = (fbm2(px / 1050.0, pz / 1050.0, self.dune_seed, 3) * 0.5 + 0.5) * 52.0;
        let dune_phase = (fx * 0.72 + fz * 0.69) / 72.0
            + fbm2(fx / 460.0, fz / 460.0, self.dune_seed ^ 0xBEEF, 2) * 3.0;
        let dune_ripple = (dune_phase.sin() * 0.5 + 0.5).powf(1.35) * 8.0;
        let dune_add = desert_w * (dune_swell + dune_ripple);

        let badlands_noise = fbm2(px / 2600.0, pz / 2600.0, self.badlands_seed, 3);
        let badlands_w = desert_w * smoothstep(-0.04, 0.24, badlands_noise);
        let badlands_raw_ridge =
            ridged_fbm2(px / 1150.0, pz / 1150.0, self.badlands_seed ^ 0x77, 4);
        let badlands_raw_h = badlands_raw_ridge.powf(1.15) * 225.0 + 30.0;
        let badlands_terraced = terrace(badlands_raw_h, 16.0, 0.64);
        let badlands_add = badlands_w * badlands_terraced;

        let hills_mask = smoothstep(
            -0.06,
            0.46,
            fbm2(px / 2900.0, pz / 2900.0, self.hills_seed, 3),
        );
        let hills_shape = (fbm2(px / 1250.0, pz / 1250.0, self.hills_seed ^ 0x33, 4) * 0.5 + 0.5)
            .powf(1.25)
            * 135.0;
        let hills_add = (1.0 - desert_w * 0.85) * hills_mask * hills_shape;

        let inland = smoothstep(0.12, 0.44, continent);
        let chain_raw = ridged_fbm2(px / 5400.0, pz / 5400.0, self.mountain_chain_seed, 3);
        let chain_mask = smoothstep(0.28, 0.70, chain_raw) * inland * (1.0 - badlands_w * 0.72);
        let peak_detail = eroded_ridged_fbm2(px / 1550.0, pz / 1550.0, self.mountain_ridge_seed, 5);
        let mountain_add = chain_mask * (peak_detail.powf(1.32) * 560.0 + 36.0);

        let raw_land_h = base_land + dune_add + badlands_add + hills_add + mountain_add;
        let mut height = lerp(ocean_h, raw_land_h, land_mask);

        let rwx = fbm2(fx / 1650.0, fz / 1650.0, self.river_warp_x_seed, 3) * 820.0;
        let rwz = fbm2(fx / 1650.0, fz / 1650.0, self.river_warp_z_seed, 3) * 820.0;
        let rx = fx + rwx;
        let rz = fz + rwz;

        let river_a = noise2(rx / 5800.0, rz / 5800.0, self.river_a_seed).abs();
        let trib_suppress = 1.0 + smoothstep(0.22, 0.62, chain_mask) * 4.0;
        let river_b =
            noise2(rx / 3800.0, rz / 3800.0, self.river_b_seed).abs() * 1.45 * trib_suppress;
        let river_dist = river_a.min(river_b);

        let estuary_boost = 1.0 + 0.65 * smoothstep(0.14, 0.0, continent.max(0.0));
        let channel_w = 0.0115 * estuary_boost;
        let bank_w = 0.024 * estuary_boost;
        let valley_w = 0.078 * estuary_boost;

        let mut is_river = false;
        let mut bank_factor = 0.0f32;

        if !is_ocean && river_dist < valley_w {
            let valley_blend = smoothstep(valley_w, bank_w, river_dist);
            let valley_floor = f64::from(SEA_LEVEL)
                + 2.2
                + (fbm2(fx / 650.0, fz / 650.0, self.detail_seed ^ 0x19, 2) * 0.5 + 0.5) * 7.5;
            let valley_strength = valley_blend * smoothstep(0.0, 0.045, continent);
            height = lerp(height, valley_floor.min(height), valley_strength * 0.94);

            let b_prox = smoothstep(valley_w * 0.56, channel_w, river_dist);
            bank_factor = (b_prox as f32).clamp(0.0, 1.0);

            if river_dist < bank_w {
                let channel_t = smoothstep(bank_w, channel_w * 0.42, river_dist);
                let river_bed = f64::from(SEA_LEVEL) - 11.5 + (1.0 - channel_t) * 4.5;
                height = lerp(height, river_bed, channel_t);
                if height < f64::from(SEA_LEVEL) - 0.25 {
                    is_river = true;
                }
            }
        }

        let beach_var = 0.5 + 0.5 * noise2(fx / 780.0, fz / 780.0, self.detail_seed ^ 0x4C0A);
        let beach_band = 0.012 + 0.022 * beach_var;
        if !is_ocean && continent < beach_band && height <= f64::from(SEA_LEVEL) + 5.5 {
            let coast_prox = smoothstep(beach_band, 0.0, continent) as f32;
            bank_factor = bank_factor.max(coast_prox);
        }

        let surface_y = (height.round() as i32).clamp(-56, 940);
        let altitude_drop = ((surface_y - 165).max(0) as f64) * 0.0038;
        let effective_temp = (temp_base - altitude_drop) as f32;
        let moisture_f32 = moisture as f32;
        let badlands_f32 = badlands_w as f32;
        let desert_f32 = desert_w as f32;

        let biome = choose_biome(
            surface_y,
            is_ocean,
            is_river,
            bank_factor,
            badlands_f32,
            desert_f32,
            effective_temp,
            moisture_f32,
            continent as f32,
        );

        ColumnSample {
            surface_y,
            is_ocean,
            is_river,
            bank_factor,
            badlands_weight: badlands_f32,
            desert_weight: desert_f32,
            effective_temp,
            biome,
        }
    }
}

/// Thread-safe far-LOD source generating PunyPumpkin's Titanic Continental Overworld on the fly.
pub struct ContinentalLodSource {
    seeds: ContinentalSeeds,
    blocks: PaletteBlocks,
    biome_ids: [u16; 40],
}

impl ContinentalLodSource {
    #[must_use]
    pub fn new(seed: u64, registry: &BlockRegistry, biomes: &Biomes) -> Arc<Self> {
        let fallback_biome = biomes.index.get("minecraft:plains").copied().unwrap_or(0);
        let mut biome_ids = [fallback_biome; 40];
        for (i, name) in BIOME_NAMES.iter().enumerate() {
            if let Some(&id) = biomes.index.get(*name) {
                biome_ids[i] = id;
            }
        }
        Arc::new(Self {
            seeds: ContinentalSeeds::new(seed),
            blocks: PaletteBlocks::from_registry(registry),
            biome_ids,
        })
    }

    fn sample_surface(&self, x: i32, z: i32, slope_step: i32) -> Surface {
        let col = self.seeds.sample_column(x, z);
        let biome = self.biome_ids[col.biome as usize];

        let state = if col.badlands_weight > 0.28
            || matches!(
                col.biome,
                BiomeKind::Badlands | BiomeKind::ErodedBadlands | BiomeKind::WoodedBadlands
            ) {
            self.blocks.badlands_strata(x, col.surface_y, z)
        } else if col.is_ocean || col.is_river {
            if col.desert_weight > 0.30 || col.effective_temp > 0.32 {
                self.blocks.sand
            } else if fast_pos_hash(x >> 2, 0, z >> 2).trailing_zeros() >= 3 && col.is_river {
                self.blocks.clay
            } else if col.surface_y > 52 {
                self.blocks.sand
            } else {
                self.blocks.gravel
            }
        } else {
            let step = slope_step.max(1);
            let hx = self.seeds.sample_column(x + step, z).surface_y;
            let hz = self.seeds.sample_column(x, z + step).surface_y;
            let slope =
                ((hx - col.surface_y).abs().max((hz - col.surface_y).abs()) as f32) / (step as f32);

            if slope >= 2.05 {
                if col.desert_weight > 0.38 {
                    self.blocks.sandstone
                } else if ((col.surface_y + ((x ^ z) & 3)) & 7) < 2 {
                    self.blocks.andesite
                } else {
                    self.blocks.stone
                }
            } else if col.surface_y >= 285 && col.effective_temp < 0.08 {
                if slope >= 1.55 {
                    self.blocks.stone
                } else {
                    self.blocks.snow_block
                }
            } else if col.desert_weight > 0.32 || col.biome == BiomeKind::Desert {
                self.blocks.sand
            } else if col.bank_factor > 0.42 && col.surface_y <= SEA_LEVEL + 6 && slope < 1.25 {
                if col.effective_temp < -0.35 {
                    self.blocks.gravel
                } else {
                    self.blocks.sand
                }
            } else if col.surface_y >= 220 && slope >= 1.60 {
                self.blocks.gravel
            } else if matches!(
                col.biome,
                BiomeKind::OldGrowthPineTaiga | BiomeKind::OldGrowthSpruceTaiga
            ) {
                self.blocks.podzol
            } else if col.biome == BiomeKind::MangroveSwamp {
                self.blocks.mud
            } else if matches!(
                col.biome,
                BiomeKind::SnowySlopes | BiomeKind::FrozenPeaks | BiomeKind::Grove
            ) {
                self.blocks.snow_block
            } else if matches!(
                col.biome,
                BiomeKind::JaggedPeaks | BiomeKind::StonyPeaks | BiomeKind::StonyShore
            ) {
                self.blocks.stone
            } else {
                self.blocks.grass
            }
        };

        let solid_top = col.surface_y + 1;
        let water = (col.surface_y < SEA_LEVEL).then_some((SEA_LEVEL + 1, self.blocks.water));
        Surface {
            height: solid_top,
            state,
            water,
            biome,
        }
    }
}

impl LodSource for ContinentalLodSource {
    fn sampler(self: Arc<Self>) -> Box<dyn LodSampler> {
        Box::new(ContinentalLodSampler { source: self })
    }
}

struct ContinentalLodSampler {
    source: Arc<ContinentalLodSource>,
}

impl LodSampler for ContinentalLodSampler {
    fn fork(&self) -> Option<Box<dyn LodSampler>> {
        Some(Box::new(Self {
            source: self.source.clone(),
        }))
    }

    fn sample(&mut self, x: i32, z: i32) -> Option<Surface> {
        Some(self.source.sample_surface(x, z, 1))
    }

    fn reduced_column(&mut self, x: i32, z: i32, width: i32) -> Column {
        let half = width >> 1;
        let step = (width >> 2).clamp(1, 8);
        Column::from_surface(Some(self.source.sample_surface(x + half, z + half, step)))
    }
}

#[allow(clippy::too_many_arguments)]
fn choose_biome(
    surface_y: i32,
    is_ocean: bool,
    is_river: bool,
    bank_factor: f32,
    badlands_w: f32,
    desert_w: f32,
    effective_temp: f32,
    moisture: f32,
    continent: f32,
) -> BiomeKind {
    if is_ocean {
        let deep = surface_y < 42;
        return if effective_temp < -0.45 {
            if deep {
                BiomeKind::DeepFrozenOcean
            } else {
                BiomeKind::FrozenOcean
            }
        } else if effective_temp < -0.10 {
            if deep {
                BiomeKind::DeepColdOcean
            } else {
                BiomeKind::ColdOcean
            }
        } else if effective_temp < 0.25 {
            if deep {
                BiomeKind::DeepOcean
            } else {
                BiomeKind::Ocean
            }
        } else if effective_temp < 0.48 {
            if deep {
                BiomeKind::DeepLukewarmOcean
            } else {
                BiomeKind::LukewarmOcean
            }
        } else {
            BiomeKind::WarmOcean
        };
    }

    if is_river {
        return if effective_temp < -0.45 {
            BiomeKind::FrozenRiver
        } else {
            BiomeKind::River
        };
    }

    if badlands_w > 0.28 {
        return if surface_y > 220 {
            BiomeKind::ErodedBadlands
        } else if moisture > -0.12 && surface_y > 160 {
            BiomeKind::WoodedBadlands
        } else {
            BiomeKind::Badlands
        };
    }

    if surface_y >= 310 {
        return if effective_temp < -0.15 {
            if surface_y >= 420 {
                BiomeKind::FrozenPeaks
            } else {
                BiomeKind::JaggedPeaks
            }
        } else if effective_temp < 0.12 {
            BiomeKind::JaggedPeaks
        } else {
            BiomeKind::StonyPeaks
        };
    }

    if surface_y >= 230 {
        return if effective_temp < -0.05 {
            BiomeKind::SnowySlopes
        } else if effective_temp < 0.14 {
            BiomeKind::Grove
        } else if moisture > 0.22 {
            BiomeKind::CherryGrove
        } else {
            BiomeKind::Meadow
        };
    }

    if bank_factor > 0.42 && surface_y <= SEA_LEVEL + 6 {
        return if effective_temp < -0.35 {
            BiomeKind::SnowyBeach
        } else if continent < 0.014 && surface_y > SEA_LEVEL + 4 {
            BiomeKind::StonyShore
        } else {
            BiomeKind::Beach
        };
    }

    if desert_w > 0.32 {
        return BiomeKind::Desert;
    }

    if effective_temp < -0.38 {
        if moisture > 0.15 {
            BiomeKind::SnowyTaiga
        } else {
            BiomeKind::SnowyPlains
        }
    } else if effective_temp < -0.05 {
        if moisture > 0.32 {
            BiomeKind::OldGrowthSpruceTaiga
        } else if moisture > 0.05 {
            BiomeKind::OldGrowthPineTaiga
        } else {
            BiomeKind::Taiga
        }
    } else if effective_temp < 0.25 {
        if moisture > 0.42 {
            BiomeKind::DarkForest
        } else if moisture > 0.22 {
            BiomeKind::Forest
        } else if moisture > 0.02 {
            BiomeKind::BirchForest
        } else if moisture > -0.18 {
            if surface_y > 140 {
                BiomeKind::Meadow
            } else {
                BiomeKind::Plains
            }
        } else {
            BiomeKind::FlowerForest
        }
    } else if moisture > 0.42 {
        if surface_y <= SEA_LEVEL + 8 {
            BiomeKind::MangroveSwamp
        } else {
            BiomeKind::Jungle
        }
    } else if moisture > 0.18 {
        BiomeKind::SparseJungle
    } else if moisture > -0.06 {
        BiomeKind::Savanna
    } else {
        BiomeKind::SavannaPlateau
    }
}

#[inline]
const fn fast_pos_hash(x: i32, y: i32, z: i32) -> u32 {
    let h = (x as u32).wrapping_mul(374_761_393)
        ^ (y as u32).wrapping_mul(668_265_263)
        ^ (z as u32).wrapping_mul(2_147_483_647);
    let h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    h ^ (h >> 16)
}

#[inline]
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

#[inline]
fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn terrace(h: f64, step: f64, sharpness: f64) -> f64 {
    let scaled = h / step;
    let base = scaled.floor();
    let frac = scaled - base;
    let s = smoothstep(
        0.5 - (1.0 - sharpness) * 0.5,
        0.5 + (1.0 - sharpness) * 0.5,
        frac,
    );
    (base + lerp(frac, s, sharpness)) * step
}

#[inline]
const fn hash2(ix: i32, iz: i32, seed: u64) -> u64 {
    let mut h = seed
        ^ (ix as i64 as u64).wrapping_mul(0x517C_C1B7_2722_0A95)
        ^ (iz as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^ (h >> 27)
}

#[inline]
fn grad2(ix: i32, iz: i32, dx: f64, dz: f64, seed: u64) -> f64 {
    const INV_SQRT2: f64 = std::f64::consts::FRAC_1_SQRT_2;
    match (hash2(ix, iz, seed) & 7) as u8 {
        0 => dx,
        1 => -dx,
        2 => dz,
        3 => -dz,
        4 => (dx + dz) * INV_SQRT2,
        5 => (dx - dz) * INV_SQRT2,
        6 => (-dx + dz) * INV_SQRT2,
        _ => (-dx - dz) * INV_SQRT2,
    }
}

#[inline]
fn noise2(x: f64, z: f64, seed: u64) -> f64 {
    let x0 = x.floor();
    let z0 = z.floor();
    let ix = x0 as i32;
    let iz = z0 as i32;
    let fx = x - x0;
    let fz = z - z0;
    let u = fade(fx);
    let v = fade(fz);

    let n00 = grad2(ix, iz, fx, fz, seed);
    let n10 = grad2(ix + 1, iz, fx - 1.0, fz, seed);
    let n01 = grad2(ix, iz + 1, fx, fz - 1.0, seed);
    let n11 = grad2(ix + 1, iz + 1, fx - 1.0, fz - 1.0, seed);

    lerp(lerp(n00, n10, u), lerp(n01, n11, u), v) * 1.414
}

fn fbm2(mut x: f64, mut z: f64, seed: u64, octaves: u8) -> f64 {
    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut norm = 0.0;
    let mut s = seed;
    for _ in 0..octaves {
        sum += noise2(x, z, s) * amp;
        norm += amp;
        x = x * 2.03 + 17.3;
        z = z * 2.03 - 11.7;
        amp *= 0.5;
        s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
    }
    sum / norm
}

fn ridged_fbm2(mut x: f64, mut z: f64, seed: u64, octaves: u8) -> f64 {
    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut norm = 0.0;
    let mut s = seed;
    for _ in 0..octaves {
        let r = 1.0 - noise2(x, z, s).abs().min(1.0);
        sum += r * r * amp;
        norm += amp;
        x = x * 2.07 + 23.1;
        z = z * 2.07 - 19.4;
        amp *= 0.5;
        s = s.wrapping_add(0x517C_C1B7_2722_0A95);
    }
    sum / norm
}

fn eroded_ridged_fbm2(mut x: f64, mut z: f64, seed: u64, octaves: u8) -> f64 {
    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut norm = 0.0;
    let mut weight = 1.0;
    let mut s = seed;
    for _ in 0..octaves {
        let mut signal = 1.0 - noise2(x, z, s).abs().min(1.0);
        signal = signal * signal * weight;
        weight = (signal * 1.85).clamp(0.15, 1.0);
        sum += signal * amp;
        norm += amp;
        x = x * 2.11 + 31.7;
        z = z * 2.11 - 27.3;
        amp *= 0.48;
        s = s.wrapping_add(0xBF58_476D_1CE4_E5B9);
    }
    (sum / norm).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_roundtrips() {
        let mut payload = [0u8; 17];
        payload[0] = 1;
        payload[1..9].copy_from_slice(&12_345_678u64.to_le_bytes());
        payload[9..13].copy_from_slice(&(-64i32).to_le_bytes());
        payload[13..17].copy_from_slice(&1024i32.to_le_bytes());
        assert_eq!(
            parse_handshake(&payload),
            Some(ContinentalLodInfo {
                seed: 12_345_678,
                min_y: -64,
                height: 1024,
            })
        );
        assert_eq!(parse_handshake(&payload[..16]), None);
        payload[0] = 2;
        assert_eq!(parse_handshake(&payload), None);
    }

    #[test]
    fn matches_punypumpkin_titanic_heights() {
        let seeds = ContinentalSeeds::new(12_345_678);
        let col = seeds.sample_column(-48, -48);
        assert!(!col.is_ocean && !col.is_river);
        assert_eq!(col.surface_y, 77);
    }
}
