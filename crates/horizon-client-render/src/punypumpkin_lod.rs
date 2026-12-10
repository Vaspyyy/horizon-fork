//! Pure-Rust `ReTerraForged` 0.0.36 far-LOD sampler for `PunyPumpkin` servers.
//!
//! Runs the EXACT SAME `pumpkin-reterraforged` crate as `PunyPumpkin` so Horizon
//! renders unvisited far-distance Vulkan LODs (128-512+ chunks) matching
//! PunyPumpkin's 1,024-tall Overworld 1-to-1 from the first frame of login, while
//! observed/edited chunks from [`crate::server_terrain::ServerTerrain`] always
//! take priority over procedural LODs.

use crate::biome::Biomes;
use crate::lod::{Column, Surface};
use crate::streaming::{LodSampler, LodSource};
use horizon_world::registry::{BlockRegistry, BlockStateId};
use pumpkin_reterraforged::cell::{BiomeType, TerrainType};
use pumpkin_reterraforged::strata::{RockKind, SurfaceKind};
use pumpkin_reterraforged::{RtfColumn, RtfWorld};
use std::sync::Arc;

/// Standard Java play `custom_payload` channel sent by PunyPumpkin on Overworld login.
pub const CHANNEL: &str = "punypumpkin:continental_lod";

/// Overworld sea level (matches PunyPumpkin `continental::SEA_LEVEL`).
pub const SEA_LEVEL: i32 = 63;

/// Protocol version for the shared `pumpkin-reterraforged` 0.0.36 engine.
pub const HANDSHAKE_VERSION: u8 = 2;

/// Decoded `punypumpkin:continental_lod` handshake payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContinentalLodInfo {
    pub seed: u64,
    pub min_y: i32,
    pub height: i32,
}

/// Parses a `punypumpkin:continental_lod` custom payload (`[version=2, seed: u64 LE, min_y: i32 LE, height: i32 LE]`).
#[must_use]
pub fn parse_handshake(data: &[u8]) -> Option<ContinentalLodInfo> {
    if data.len() < 17 || data[0] != HANDSHAKE_VERSION {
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
    Swamp,
    MangroveSwamp,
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
    SunflowerPlains,
    FlowerForest,
    WindsweptHills,
    Jungle,
    BambooJungle,
    SparseJungle,
    Savanna,
    SavannaPlateau,
}

const BIOME_NAMES: [&str; 44] = [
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
    "minecraft:swamp",
    "minecraft:mangrove_swamp",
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
    "minecraft:sunflower_plains",
    "minecraft:flower_forest",
    "minecraft:windswept_hills",
    "minecraft:jungle",
    "minecraft:bamboo_jungle",
    "minecraft:sparse_jungle",
    "minecraft:savanna",
    "minecraft:savanna_plateau",
];

#[derive(Clone, Copy, Debug)]
struct PaletteBlocks {
    stone: BlockStateId,
    andesite: BlockStateId,
    diorite: BlockStateId,
    granite: BlockStateId,
    tuff: BlockStateId,
    calcite: BlockStateId,
    deepslate: BlockStateId,
    basalt: BlockStateId,
    blackstone: BlockStateId,
    magma: BlockStateId,
    grass: BlockStateId,
    podzol: BlockStateId,
    mycelium: BlockStateId,
    dirt: BlockStateId,
    coarse_dirt: BlockStateId,
    sand: BlockStateId,
    red_sand: BlockStateId,
    sandstone: BlockStateId,
    smooth_sandstone: BlockStateId,
    red_sandstone: BlockStateId,
    smooth_red_sandstone: BlockStateId,
    gravel: BlockStateId,
    clay: BlockStateId,
    snow_block: BlockStateId,
    water: BlockStateId,
    terracotta: BlockStateId,
    orange_terracotta: BlockStateId,
    yellow_terracotta: BlockStateId,
    brown_terracotta: BlockStateId,
    red_terracotta: BlockStateId,
    white_terracotta: BlockStateId,
    light_gray_terracotta: BlockStateId,
}

impl PaletteBlocks {
    fn from_registry(registry: &BlockRegistry) -> Self {
        let stone = registry
            .default_state("minecraft:stone")
            .unwrap_or(BlockStateId(1));
        let get = |name: &str| registry.default_state(name).unwrap_or(stone);
        Self {
            stone,
            andesite: get("minecraft:andesite"),
            diorite: get("minecraft:diorite"),
            granite: get("minecraft:granite"),
            tuff: get("minecraft:tuff"),
            calcite: get("minecraft:calcite"),
            deepslate: get("minecraft:deepslate"),
            basalt: get("minecraft:basalt"),
            blackstone: get("minecraft:blackstone"),
            magma: get("minecraft:magma_block"),
            grass: get("minecraft:grass_block"),
            podzol: get("minecraft:podzol"),
            mycelium: get("minecraft:mycelium"),
            dirt: get("minecraft:dirt"),
            coarse_dirt: get("minecraft:coarse_dirt"),
            sand: get("minecraft:sand"),
            red_sand: get("minecraft:red_sand"),
            sandstone: get("minecraft:sandstone"),
            smooth_sandstone: get("minecraft:smooth_sandstone"),
            red_sandstone: get("minecraft:red_sandstone"),
            smooth_red_sandstone: get("minecraft:smooth_red_sandstone"),
            gravel: get("minecraft:gravel"),
            clay: get("minecraft:clay"),
            snow_block: get("minecraft:snow_block"),
            water: get("minecraft:water"),
            terracotta: get("minecraft:terracotta"),
            orange_terracotta: get("minecraft:orange_terracotta"),
            yellow_terracotta: get("minecraft:yellow_terracotta"),
            brown_terracotta: get("minecraft:brown_terracotta"),
            red_terracotta: get("minecraft:red_terracotta"),
            white_terracotta: get("minecraft:white_terracotta"),
            light_gray_terracotta: get("minecraft:light_gray_terracotta"),
        }
    }

    #[inline]
    fn rock_state(&self, rock: RockKind) -> BlockStateId {
        match rock {
            RockKind::Stone => self.stone,
            RockKind::Andesite => self.andesite,
            RockKind::Diorite => self.diorite,
            RockKind::Granite => self.granite,
            RockKind::Tuff => self.tuff,
            RockKind::Calcite => self.calcite,
            RockKind::Deepslate => self.deepslate,
            RockKind::Sandstone => self.sandstone,
            RockKind::RedSandstone => self.red_sandstone,
            RockKind::Terracotta => self.terracotta,
            RockKind::OrangeTerracotta => self.orange_terracotta,
            RockKind::YellowTerracotta => self.yellow_terracotta,
            RockKind::BrownTerracotta => self.brown_terracotta,
            RockKind::RedTerracotta => self.red_terracotta,
            RockKind::WhiteTerracotta => self.white_terracotta,
            RockKind::LightGrayTerracotta => self.light_gray_terracotta,
            RockKind::Basalt => self.basalt,
            RockKind::Blackstone => self.blackstone,
            RockKind::Magma => self.magma,
            RockKind::Gravel => self.gravel,
            RockKind::Clay => self.clay,
            RockKind::Dirt => self.dirt,
            RockKind::CoarseDirt => self.coarse_dirt,
        }
    }
}

/// Shared `ReTerraForged` 0.0.36 far-LOD source for Horizon Client.
pub struct ContinentalLodSource {
    world: Arc<RtfWorld>,
    blocks: PaletteBlocks,
    biome_ids: [u16; 44],
}

impl ContinentalLodSource {
    #[must_use]
    pub fn new(seed: u64, registry: &BlockRegistry, biomes: &Biomes) -> Arc<Self> {
        let fallback_biome = biomes.index.get("minecraft:plains").copied().unwrap_or(0);
        let mut biome_ids = [fallback_biome; 44];
        for (i, name) in BIOME_NAMES.iter().enumerate() {
            if let Some(&id) = biomes.index.get(*name) {
                biome_ids[i] = id;
            }
        }
        Arc::new(Self {
            world: Arc::new(RtfWorld::new_titanic_1024(seed as i64)),
            blocks: PaletteBlocks::from_registry(registry),
            biome_ids,
        })
    }

    fn sample_surface(&self, x: i32, z: i32, width: i32) -> Surface {
        // Use exact post-erosion tiles for near/mid LODs (zero chunk walls at render distance!),
        // and fast un-tiled evaluation for coarse far LODs (>= 32 blocks/quad) where 1-block
        // hydraulic droplets are sub-pixel.
        let col = if width <= 16 {
            self.world.sample_column(x, z)
        } else {
            self.world.sample_column_fast_lod(x, z)
        };
        let biome_kind = choose_biome(&col, x, z);
        let biome = self.biome_ids[biome_kind as usize];

        let state = if col.has_snow && col.surface_y >= SEA_LEVEL {
            self.blocks.snow_block
        } else {
            match col.surface {
                SurfaceKind::Grass => self.blocks.grass,
                SurfaceKind::Podzol => self.blocks.podzol,
                SurfaceKind::Mycelium => self.blocks.mycelium,
                SurfaceKind::Sand => self.blocks.sand,
                SurfaceKind::RedSand => self.blocks.red_sand,
                SurfaceKind::Gravel => self.blocks.gravel,
                SurfaceKind::Clay => self.blocks.clay,
                SurfaceKind::CoarseDirt => self.blocks.coarse_dirt,
                SurfaceKind::SmoothSandstone => self.blocks.smooth_sandstone,
                SurfaceKind::SmoothRedSandstone => self.blocks.smooth_red_sandstone,
                SurfaceKind::SnowBlock => self.blocks.snow_block,
                SurfaceKind::Rock(r) => self.blocks.rock_state(r),
                SurfaceKind::VolcanoMagma => self.blocks.magma,
                SurfaceKind::VolcanoBlackstone => self.blocks.blackstone,
                SurfaceKind::BadlandsTerracotta => {
                    let rock = self
                        .world
                        .rock_at(x, col.surface_y, z, col.surface_y, col.terrain);
                    self.blocks.rock_state(rock)
                }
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
        Column::from_surface(Some(self.source.sample_surface(x + half, z + half, width)))
    }
}

fn choose_biome(col: &RtfColumn, x: i32, z: i32) -> BiomeKind {
    let temp = col.temperature;
    let moist = col.moisture;
    let y = col.surface_y;

    if col.terrain.is_ocean()
        || (y < SEA_LEVEL - 1 && !col.terrain.is_river() && !col.terrain.is_lake())
    {
        let deep = col.terrain.is_deep_ocean() || y < 44;
        return if temp < 0.20 {
            if deep {
                BiomeKind::DeepFrozenOcean
            } else {
                BiomeKind::FrozenOcean
            }
        } else if temp < 0.38 {
            if deep {
                BiomeKind::DeepColdOcean
            } else {
                BiomeKind::ColdOcean
            }
        } else if temp < 0.65 {
            if deep {
                BiomeKind::DeepOcean
            } else {
                BiomeKind::Ocean
            }
        } else if temp < 0.80 {
            if deep {
                BiomeKind::DeepLukewarmOcean
            } else {
                BiomeKind::LukewarmOcean
            }
        } else {
            BiomeKind::WarmOcean
        };
    }

    if col.terrain.is_river() || col.terrain.is_lake() {
        return if temp < 0.20 {
            BiomeKind::FrozenRiver
        } else {
            BiomeKind::River
        };
    }

    if col.terrain.is_wetland() {
        return if temp > 0.68 {
            BiomeKind::MangroveSwamp
        } else {
            BiomeKind::Swamp
        };
    }

    if col.terrain == TerrainType::Badlands {
        return if y > 200 {
            BiomeKind::ErodedBadlands
        } else if moist > 0.35 && y > 130 {
            BiomeKind::WoodedBadlands
        } else {
            BiomeKind::Badlands
        };
    }

    if col.terrain == TerrainType::Beach && y <= SEA_LEVEL + 6 {
        return if col.erosion <= -0.85 {
            BiomeKind::StonyShore
        } else if temp < 0.24 {
            BiomeKind::SnowyBeach
        } else {
            BiomeKind::Beach
        };
    }

    if matches!(col.terrain, TerrainType::Volcano | TerrainType::VolcanoPipe) && y >= 190 {
        return BiomeKind::StonyPeaks;
    }

    if y >= 310 {
        return if temp < 0.38 {
            BiomeKind::FrozenPeaks
        } else if temp < 0.62 {
            BiomeKind::JaggedPeaks
        } else {
            BiomeKind::StonyPeaks
        };
    }
    if y >= 235 {
        return if col.has_snow || temp < 0.35 {
            BiomeKind::SnowySlopes
        } else if temp < 0.50 {
            BiomeKind::Grove
        } else if moist > 0.58 {
            BiomeKind::CherryGrove
        } else {
            BiomeKind::Meadow
        };
    }

    let sub = fast_pos_hash(x >> 7, 13, z >> 7) & 3;
    match col.biome {
        BiomeType::TropicalRainforest => {
            if moist > 0.72 {
                BiomeKind::Jungle
            } else if sub == 0 {
                BiomeKind::BambooJungle
            } else {
                BiomeKind::SparseJungle
            }
        }
        BiomeType::Savanna => {
            if y > 135 {
                BiomeKind::SavannaPlateau
            } else {
                BiomeKind::Savanna
            }
        }
        BiomeType::Desert => BiomeKind::Desert,
        BiomeType::TemperateRainforest => {
            if moist > 0.68 {
                BiomeKind::DarkForest
            } else {
                BiomeKind::OldGrowthSpruceTaiga
            }
        }
        BiomeType::TemperateForest => match sub {
            0 => BiomeKind::BirchForest,
            1 if moist > 0.52 => BiomeKind::FlowerForest,
            _ => BiomeKind::Forest,
        },
        BiomeType::Grassland => {
            if y > 140 {
                BiomeKind::Meadow
            } else if sub == 0 {
                BiomeKind::SunflowerPlains
            } else {
                BiomeKind::Plains
            }
        }
        BiomeType::Steppe => {
            if temp > 0.58 {
                BiomeKind::Savanna
            } else {
                BiomeKind::Plains
            }
        }
        BiomeType::ColdSteppe => {
            if y > 135 {
                BiomeKind::WindsweptHills
            } else {
                BiomeKind::Taiga
            }
        }
        BiomeType::Taiga => {
            if temp < 0.24 {
                BiomeKind::SnowyTaiga
            } else if sub == 0 {
                BiomeKind::OldGrowthPineTaiga
            } else {
                BiomeKind::Taiga
            }
        }
        BiomeType::Tundra => BiomeKind::SnowyPlains,
        BiomeType::Alpine => {
            if y > 190 {
                BiomeKind::SnowySlopes
            } else {
                BiomeKind::Grove
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_roundtrips() {
        let mut payload = [0u8; 17];
        payload[0] = HANDSHAKE_VERSION;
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
        payload[0] = 1;
        assert_eq!(parse_handshake(&payload), None);
    }

    #[test]
    fn matches_punypumpkin_rtf_spawn_exact() {
        let world = RtfWorld::new_titanic_1024(12_345_678);
        assert_eq!(world.sample_column(-48, -48).surface_y, 82);
        let (sx, sy, sz) = world.find_spawn_position();
        let col = world.sample_column(sx, sz);
        assert_eq!(col.surface_y + 1, sy);
    }
}
