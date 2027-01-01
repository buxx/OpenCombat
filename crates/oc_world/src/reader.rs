use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    place::{Place, PlaceName},
    spawn::{SpawnZoneName, duplicated_spawn_zone},
    tile::Tile,
};
use oc_geo::tile::WorldTileIndex;
use oc_mod::Mod;
use oc_mod::nature::NatureIndex;
use oc_root::{
    DEFAULT_DECOR_DESTRUCTION_RESISTANCE, DEFAULT_INTERIOR_DESTRUCTION_RESISTANCE,
    DEFAULT_INTERIOR_FLOOR_HEIGHT, DEFAULT_INTERIOR_FLOORS, DEFAULT_INTERIOR_PENETRATION_PROTECT,
    REGION_SIZE, WorldConfig, geo::WorldVec2, physics::Meters,
};
use oc_utils::tileset::TILE_ID_PROPERTY_KEY;
use rustc_hash::FxHashMap;
use tiled::{
    FiniteTileLayer, Image, Layer, LayerType, Loader, Map as TiledMap, ObjectLayer, TileLayer,
    Tileset,
};

use crate::flag::{Flag, FlagName};
use crate::{decor::Decor, interior::Interior, map::Map, spawn::SpawnZone};

const BACKGROUND_IMAGE_LAYER_NAME: &str = "background_image";
const INTERIORS_IMAGE_LAYER_NAME: &str = "interiors_image";
const PENETRATION_PROTECT_KEY: &str = "PENETRATION_PROTECT";
const DESTRUCTION_ALTER_NATURES_KEY: &str = "DESTRUCTION_ALTER_NATURES";
const DESTRUCTION_RESISTANCE_KEY: &str = "DESTRUCTION_RESISTANCE";
const FLOORS_KEY: &str = "FLOORS";
const FLOOR_HEIGHT_KEY: &str = "FLOOR_HEIGHT";
const INTERIORS_ZONES_LAYER_NAME: &str = "interiors_zones";
const SPAWN_ZONES_LAYER_NAME: &str = "spawn_zones";
const PLACES_LAYER_NAME: &str = "places";
const FLAGS_LAYER_NAME: &str = "flags";
const DECOR_LAYER_NAME: &str = "decor";
const TERRAIN_LAYER_NAME: &str = "terrain";
const HEIGHT_LAYER_NAME: &str = "height";
const TERRAIN_TILESET_NAME: &str = "terrain";
const DECOR_TILESET_NAME: &str = "decor";

#[derive(Debug, thiserror::Error)]
pub enum MapReaderError {
    #[error("Map not found: {0}")]
    MapNotFound(String),
    #[error("Layer not found: {0}")]
    LayerNotFound(String),
    #[error("Invalid layer: {0}")]
    InvalidLayer(String),
    #[error("Tile set not found: {0}")]
    TileSetNotFound(String),
    #[error("Invalid tile set: {0}")]
    InvalidTileSet(String),
    #[error("More than one spawn zone named '{0}'")]
    DuplicatedSpawnZone(String),
    #[error("Tile error: {0}")]
    TileError(String),
    #[error("Terrain tile error: {0}")]
    TerrainTileError(String),
    #[error("Map layout: {0}")]
    Layout(String),
}

// TODO: simplify
/// Map chunks layout (Tiled world file) of the map `folder`, named after the folder
/// (`maps/dieppe/dieppe.world`), see [`MapReader`]
pub fn world_file(folder: &Path) -> PathBuf {
    let name = match folder.file_name() {
        Some(name) => name.to_owned(),
        // Folder given as "." or ".."
        None => folder
            .canonicalize()
            .ok()
            .and_then(|folder| folder.file_name().map(|name| name.to_owned()))
            .unwrap_or_default(),
    };
    folder.join(format!("{}.world", name.to_string_lossy()))
}
/// Single file map: one chunk, holding object layers too
pub const SINGLE_MAP_FILE: &str = "world.tmx";
/// Object layers of a chunked map (spawn zones, flags, places, interiors zones)
pub const OBJECTS_FILE: &str = "objects.tmx";

/// A map is made of chunks: Tiled maps of [`REGION_SIZE`] tiles (smaller on borders), each one
/// holding the tile layers and the background/interiors images of one region. Chunks are laid out
/// by a Tiled world file ([`world_file`]), with an [`OBJECTS_FILE`] map holding the object layers
/// of the whole map. A single [`SINGLE_MAP_FILE`] map is read as one chunk holding its object
/// layers (it must fit in one region).
#[derive(Debug, Clone)]
pub struct MapReader {
    /// Sorted by rows then columns: chunk of region (x, y) is `y * columns + x`
    chunks: Vec<Chunk>,
    columns: u32,
    objects: TiledMap,
    width: u32,
    height: u32,
}

#[derive(Debug, Clone)]
struct Chunk {
    /// Position in tiles
    x: u32,
    y: u32,
    map: TiledMap,
}

/// Images of a map chunk (a region in game), paths are relative to the map folder parent
#[derive(Debug, Clone)]
pub struct ChunkImages {
    /// Position in tiles
    pub x: u32,
    pub y: u32,
    /// Size in tiles
    pub width: u32,
    pub height: u32,
    pub background: PathBuf,
    pub interiors: PathBuf,
}

impl MapReader {
    pub fn new(path: &Path) -> Result<Self, MapReaderError> {
        let mut loader = Loader::new();
        let load = |loader: &mut Loader, file: &Path| {
            loader.load_tmx_map(file).map_err(|error| {
                MapReaderError::MapNotFound(format!(
                    "Failed to load map {} : {}",
                    file.display(),
                    error
                ))
            })
        };

        let world_file = world_file(path);
        let (chunks, objects) = if world_file.exists() {
            let world = loader.load_world(&world_file).map_err(|error| {
                MapReaderError::MapNotFound(format!(
                    "Failed to load world {} : {}",
                    world_file.display(),
                    error
                ))
            })?;
            if !world.patterns.is_empty() {
                return Err(MapReaderError::Layout(format!(
                    "{}: world patterns are not supported, list maps instead",
                    world_file.display()
                )));
            }

            let mut chunks = vec![];
            let mut objects = None;
            for world_map in &world.maps {
                let file = path.join(&world_map.filename);
                let map = load(&mut loader, &file)?;
                if file.file_name().and_then(|n| n.to_str()) == Some(OBJECTS_FILE) {
                    objects = Some(map);
                    continue;
                }

                let (x, y) = (world_map.x, world_map.y);
                let (tile_width, tile_height) = (map.tile_width as i32, map.tile_height as i32);
                if x < 0 || y < 0 || x % tile_width != 0 || y % tile_height != 0 {
                    return Err(MapReaderError::Layout(format!(
                        "{}: position {x},{y} is not a positive multiple of tile size",
                        world_map.filename
                    )));
                }
                chunks.push(Chunk {
                    x: (x / tile_width) as u32,
                    y: (y / tile_height) as u32,
                    map,
                });
            }

            let objects = objects.ok_or_else(|| {
                MapReaderError::Layout(format!(
                    "{}: no {OBJECTS_FILE} map found",
                    world_file.display()
                ))
            })?;
            (chunks, objects)
        } else {
            let map = load(&mut loader, &path.join(SINGLE_MAP_FILE))?;
            (
                vec![Chunk {
                    x: 0,
                    y: 0,
                    map: map.clone(),
                }],
                map,
            )
        };

        Self::from_chunks(chunks, objects)
    }

    fn from_chunks(mut chunks: Vec<Chunk>, objects: TiledMap) -> Result<Self, MapReaderError> {
        let Some(first) = chunks.first() else {
            return Err(MapReaderError::Layout("Map contains no chunk".to_string()));
        };
        let tile_size = (first.map.tile_width, first.map.tile_height);
        let width = chunks.iter().map(|c| c.x + c.map.width).max().unwrap_or(0);
        let height = chunks.iter().map(|c| c.y + c.map.height).max().unwrap_or(0);
        let region = REGION_SIZE as u32;
        let columns = width.div_ceil(region);
        let rows = height.div_ceil(region);

        chunks.sort_by_key(|c| (c.y, c.x));
        if chunks.len() != (columns * rows) as usize {
            return Err(MapReaderError::Layout(format!(
                "Map of {width}x{height} tiles needs {columns}x{rows} chunks of {region} tiles, \
                found {} (bigger maps must be cut with the `world_split` command)",
                chunks.len()
            )));
        }

        for (i, chunk) in chunks.iter().enumerate() {
            let (column, row) = (i as u32 % columns, i as u32 / columns);
            let expected_width = region.min(width - column * region);
            let expected_height = region.min(height - row * region);
            if (chunk.x, chunk.y) != (column * region, row * region)
                || (chunk.map.width, chunk.map.height) != (expected_width, expected_height)
            {
                return Err(MapReaderError::Layout(format!(
                    "Chunk at {},{} of {}x{} tiles, expected at {},{} of {expected_width}x\
                    {expected_height} tiles (chunks are {region} tiles regions, bigger maps \
                    must be cut with the `world_split` command)",
                    chunk.x,
                    chunk.y,
                    chunk.map.width,
                    chunk.map.height,
                    column * region,
                    row * region,
                )));
            }
            if (chunk.map.tile_width, chunk.map.tile_height) != tile_size {
                return Err(MapReaderError::Layout(format!(
                    "Chunk at {},{} tile size differs from other chunks",
                    chunk.x, chunk.y
                )));
            }
        }

        Ok(Self {
            chunks,
            columns,
            objects,
            width,
            height,
        })
    }

    /// Chunk index and position in this chunk of the given map tile
    fn locate(&self, x: u32, y: u32) -> (usize, i32, i32) {
        let region = REGION_SIZE as u32;
        let i = (y / region) * self.columns + x / region;
        (i as usize, (x % region) as i32, (y % region) as i32)
    }

    fn layer<'a>(&'a self, name: &str) -> Result<Layer<'a>, MapReaderError> {
        layer(&self.objects, name)
    }

    fn object_layer(&self, name: &str) -> Result<ObjectLayer<'_>, MapReaderError> {
        match self.layer(name)?.layer_type() {
            LayerType::Objects(layer) => Ok(layer),
            _ => Err(MapReaderError::InvalidLayer(format!(
                "Layer '{}' in map is not an object layer",
                name,
            ))),
        }
    }

    /// Background and interiors images of each chunk
    pub fn chunks_images(&self) -> Result<Vec<ChunkImages>, MapReaderError> {
        self.chunks
            .iter()
            .map(|chunk| {
                Ok(ChunkImages {
                    x: chunk.x,
                    y: chunk.y,
                    width: chunk.map.width,
                    height: chunk.map.height,
                    background: layer_image(&chunk.map, BACKGROUND_IMAGE_LAYER_NAME)?.source,
                    interiors: layer_image(&chunk.map, INTERIORS_IMAGE_LAYER_NAME)?.source,
                })
            })
            .collect()
    }

    fn interiors_zones_layer(&self) -> Result<ObjectLayer<'_>, MapReaderError> {
        self.object_layer(INTERIORS_ZONES_LAYER_NAME)
    }

    fn spawn_zones_layer(&self) -> Result<ObjectLayer<'_>, MapReaderError> {
        self.object_layer(SPAWN_ZONES_LAYER_NAME)
    }

    fn places_layer(&self) -> Result<ObjectLayer<'_>, MapReaderError> {
        self.object_layer(PLACES_LAYER_NAME)
    }

    fn flags_layer(&self) -> Result<ObjectLayer<'_>, MapReaderError> {
        self.object_layer(FLAGS_LAYER_NAME)
    }

    pub fn interiors(&self) -> Result<Vec<Interior>, MapReaderError> {
        let mut interiors = vec![];

        for object in self.interiors_zones_layer()?.objects() {
            interiors.push({
                let (x, y) = (object.x, object.y);
                let points: Vec<WorldVec2> = match &object.shape {
                    tiled::ObjectShape::Polygon { points } => points
                        .iter()
                        .map(|(px, py)| WorldVec2::new(x + px, y + py))
                        .collect(),
                    tiled::ObjectShape::Rect { width, height } => vec![
                        WorldVec2::new(x, y),
                        WorldVec2::new(x + width, y),
                        WorldVec2::new(x + width, y + height),
                        WorldVec2::new(x, y + height),
                    ],
                    _ => {
                        return Result::Err(MapReaderError::InvalidLayer(format!(
                            "Layer '{}' in map contains non Rect/Polygon shapes, this is not supported now",
                            INTERIORS_ZONES_LAYER_NAME,
                        )));
                    }
                };
                {
                    // Warning: image crop must fit with this start point to be correctly displayed
                    let min_x = points.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
                    let min_y = points.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
                    let start = WorldVec2::new(min_x, min_y);

                    let penetration_protect = match object.properties.get(PENETRATION_PROTECT_KEY) {
                        Some(tiled::PropertyValue::FloatValue(v)) => *v,
                        Some(tiled::PropertyValue::IntValue(v)) => *v as f32,
                        _ => DEFAULT_INTERIOR_PENETRATION_PROTECT,
                    };

                    let destruction_resistance =
                        match object.properties.get(DESTRUCTION_RESISTANCE_KEY) {
                            Some(tiled::PropertyValue::FloatValue(v)) => *v,
                            Some(tiled::PropertyValue::IntValue(v)) => *v as f32,
                            _ => DEFAULT_INTERIOR_DESTRUCTION_RESISTANCE,
                        };

                    // Comma separated names
                    let destruction_alter_natures =
                        match object.properties.get(DESTRUCTION_ALTER_NATURES_KEY) {
                            Some(tiled::PropertyValue::StringValue(v)) => Some(
                                v.split(',')
                                    .map(str::trim)
                                    .filter(|name| !name.is_empty())
                                    .map(String::from)
                                    .collect(),
                            ),
                            _ => None,
                        };

                    let floors = match object.properties.get(FLOORS_KEY) {
                        Some(tiled::PropertyValue::IntValue(v)) => (*v).clamp(1, u8::MAX as i32) as u8,
                        Some(tiled::PropertyValue::FloatValue(v)) => v.clamp(1., u8::MAX as f32) as u8,
                        _ => DEFAULT_INTERIOR_FLOORS,
                    };

                    let floor_height = match object.properties.get(FLOOR_HEIGHT_KEY) {
                        Some(tiled::PropertyValue::FloatValue(v)) => Meters(*v),
                        Some(tiled::PropertyValue::IntValue(v)) => Meters(*v as f32),
                        _ => DEFAULT_INTERIOR_FLOOR_HEIGHT,
                    };

                    Interior::new(
                        object.id(),
                        start,
                        points,
                        penetration_protect,
                        destruction_resistance,
                        destruction_alter_natures,
                    )
                    .with_floors(floors, floor_height)
                }
            });
        }

        Ok(interiors)
    }

    pub fn spawn_zones(&self) -> Result<Vec<SpawnZone>, MapReaderError> {
        let mut spawn_zones = vec![];

        for object in self.spawn_zones_layer()?.objects() {
            let start = WorldVec2::new(object.x, object.y);
            let point = |x: f32, y: f32| WorldVec2::new(start.x + x, start.y + y);
            let points = match &object.shape {
                tiled::ObjectShape::Rect { width, height } => vec![
                    start,
                    point(*width, 0.),
                    point(*width, *height),
                    point(0., *height),
                ],
                tiled::ObjectShape::Polygon { points } => {
                    points.iter().map(|(x, y)| point(*x, *y)).collect()
                }
                _ => {
                    return Result::Err(MapReaderError::InvalidLayer(format!(
                        "Layer '{}' in map contains non Rect/Polygon shapes, this is not supported now",
                        SPAWN_ZONES_LAYER_NAME,
                    )));
                }
            };

            spawn_zones.push(SpawnZone {
                name: SpawnZoneName::new(&object.name),
                start,
                points,
            })
        }

        if let Some(name) = duplicated_spawn_zone(&spawn_zones) {
            return Err(MapReaderError::DuplicatedSpawnZone(name.0.clone()));
        }

        Ok(spawn_zones)
    }

    pub fn places(&self) -> Result<Vec<Place>, MapReaderError> {
        let mut places = vec![];

        // Places layer is optional: maps without named places simply have none
        let layer = match self.places_layer() {
            Ok(layer) => layer,
            Err(MapReaderError::LayerNotFound(_)) => return Ok(places),
            Err(error) => return Err(error),
        };

        for object in layer.objects() {
            let name = PlaceName(if object.name.trim().is_empty() {
                object.id().to_string()
            } else {
                object.name.clone()
            });

            places.push(match object.shape {
                tiled::ObjectShape::Point(..) => Place::new(name, object.x, object.y),
                _ => {
                    return Result::Err(MapReaderError::InvalidLayer(format!(
                        "Layer '{}' in map contains non point shape, this is not supported now",
                        PLACES_LAYER_NAME,
                    )));
                }
            })
        }

        Ok(places)
    }

    pub fn flags(&self) -> Result<Vec<Flag>, MapReaderError> {
        let mut flags = vec![];

        for object in self.flags_layer()?.objects() {
            let flag_name = FlagName(object.name.clone());

            flags.push(match object.shape {
                tiled::ObjectShape::Rect { width, height } => {
                    let start = WorldVec2::new(object.x, object.y);
                    Flag::new(flag_name, start, width, height)
                }
                _ => {
                    return Result::Err(MapReaderError::InvalidLayer(format!(
                        "Layer '{}' in map contains non Rect shapes, this is not supported now",
                        FLAGS_LAYER_NAME,
                    )));
                }
            })
        }

        Ok(flags)
    }

    pub fn width(&self) -> Result<u32, MapReaderError> {
        Ok(self.width)
    }

    pub fn height(&self) -> Result<u32, MapReaderError> {
        Ok(self.height)
    }

    pub fn size_pixels(&self) -> (f32, f32) {
        let map = &self.chunks[0].map;
        (
            (self.width * map.tile_width) as f32,
            (self.height * map.tile_height) as f32,
        )
    }

    /// Map tiles, with interiors floors (see [`crate::tile::apply_floors`])
    pub fn tiles(&self, w: &WorldConfig, mod_: &Mod) -> Result<Vec<Tile>, MapReaderError> {
        let layers = self
            .chunks
            .iter()
            .map(|chunk| {
                Ok((
                    finite_tile_layer(&chunk.map, TERRAIN_LAYER_NAME)?,
                    finite_tile_layer(&chunk.map, HEIGHT_LAYER_NAME)?,
                    terrain_tileset(&chunk.map)?,
                ))
            })
            .collect::<Result<Vec<_>, MapReaderError>>()?;
        // Nature of terrain tiles ids, by chunk (tilesets may differ)
        let mut natures: Vec<FxHashMap<u32, NatureIndex>> = vec![Default::default(); layers.len()];
        let mut tiles = Vec::with_capacity((self.width * self.height) as usize);

        let mut tile_id: u64 = 0;
        for y in 0..self.height {
            for x in 0..self.width {
                let (chunk, cx, cy) = self.locate(x, y);
                let (terrain_layer, height_layer, terrain_tileset) = &layers[chunk];
                let terrain_layer_tile_data =
                    terrain_layer.get_tile_data(cx, cy).ok_or_else(|| {
                        MapReaderError::TileError(format!(
                            "Tile at '{}'x'{}' in terrain layer in map must exist but is not found",
                            x, y,
                        ))
                    })?;
                let height_layer_tile_data =
                    height_layer.get_tile_data(cx, cy).ok_or_else(|| {
                        MapReaderError::TileError(format!(
                            "Tile at '{}'x'{}' in height layer in map must exist but is not found",
                            x, y,
                        ))
                    })?;

                let terrain_id = terrain_layer_tile_data.id();
                let nature = match natures[chunk].get(&terrain_id) {
                    Some(nature) => *nature,
                    None => {
                        let nature = terrain_nature(terrain_tileset, terrain_id, mod_)?;
                        natures[chunk].insert(terrain_id, nature);
                        nature
                    }
                };

                let z = height_layer_tile_data.id() as u8;
                let i = WorldTileIndex(tile_id);
                let prohibe = mod_.nature(nature).traversability.clone();
                tiles.push(Tile::new(i, nature, z, prohibe));
                tile_id += 1;
            }
        }
        crate::tile::apply_floors(w, &mut tiles, &self.interiors()?);
        Ok(tiles)
    }

    /// Decor of each tile of the map (same order than `tiles`)
    pub fn decor(&self) -> Result<Vec<Option<Decor>>, MapReaderError> {
        let layers = self
            .chunks
            .iter()
            .map(|chunk| {
                let (tileset_index, tileset) = decor_tileset(&chunk.map)?;
                Ok((
                    finite_tile_layer(&chunk.map, DECOR_LAYER_NAME)?,
                    tileset_index,
                    tileset,
                ))
            })
            .collect::<Result<Vec<_>, MapReaderError>>()?;
        let mut decor_tiles = Vec::with_capacity((self.width * self.height) as usize);

        let mut tile_id: u64 = 0;
        for y in 0..self.height {
            for x in 0..self.width {
                let (chunk, cx, cy) = self.locate(x, y);
                let (decor_layer, decor_tileset_index, decor_tileset) = &layers[chunk];
                let tile = match decor_layer.get_tile_data(cx, cy) {
                    Some(data) if data.tileset_index() == *decor_tileset_index => {
                        let tile_data = decor_tileset.get_tile(data.id());
                        let property = tile_data
                            .as_ref()
                            .and_then(|tile| tile.properties.get(DESTRUCTION_RESISTANCE_KEY));
                        let destruction_resistance = match property {
                            Some(tiled::PropertyValue::FloatValue(v)) => *v,
                            Some(tiled::PropertyValue::IntValue(v)) => *v as f32,
                            _ => DEFAULT_DECOR_DESTRUCTION_RESISTANCE,
                        };
                        Some(Decor::new(
                            WorldTileIndex(tile_id),
                            data.id(),
                            destruction_resistance,
                        ))
                    }
                    Some(data) => {
                        return Result::Err(MapReaderError::TileError(format!(
                            "Tile at '{}'x'{}' in decor layer in map must be from '{}' tileset (found tileset {})",
                            x,
                            y,
                            DECOR_TILESET_NAME,
                            data.tileset_index(),
                        )));
                    }
                    None => None,
                };
                decor_tiles.push(tile);
                tile_id += 1;
            }
        }

        Ok(decor_tiles)
    }

    pub fn build(&self) -> Result<Map, MapReaderError> {
        let terrain_image_path = terrain_image(&self.chunks[0].map)?.source;
        self.chunks_images()?;

        let interiors = self.interiors()?;
        let spawn_zones = self.spawn_zones()?;
        let width = self.width()?;
        let height = self.height()?;
        let decor = self.decor()?;
        let flags = self.flags()?;
        let places = self.places()?;

        Ok(Map::new(
            terrain_image_path,
            interiors,
            spawn_zones,
            width,
            height,
            decor,
            flags,
            places,
        ))
    }
}

fn layer<'a>(map: &'a TiledMap, name: &str) -> Result<Layer<'a>, MapReaderError> {
    map.layers()
        .find(|layer| layer.name == name)
        .ok_or_else(|| {
            MapReaderError::LayerNotFound(format!("Failed to find layer '{}' in map", name))
        })
}

fn layer_image(map: &TiledMap, name: &str) -> Result<Image, MapReaderError> {
    let layer = match layer(map, name)?.layer_type() {
        LayerType::Image(layer) => layer,
        _ => {
            return Err(MapReaderError::InvalidLayer(format!(
                "Layer '{}' in map is not an image layer",
                name,
            )));
        }
    };
    layer.image.clone().ok_or_else(|| {
        MapReaderError::InvalidLayer(format!("Layer '{}' in map must contains image", name))
    })
}

fn finite_tile_layer<'a>(
    map: &'a TiledMap,
    name: &str,
) -> Result<FiniteTileLayer<'a>, MapReaderError> {
    match layer(map, name)?.layer_type() {
        LayerType::Tiles(TileLayer::Finite(layer)) => Ok(layer),
        LayerType::Tiles(TileLayer::Infinite(_)) => Err(MapReaderError::InvalidLayer(format!(
            "Layer '{}' in map is an infinite tile layer, but on finite layer is supported",
            name,
        ))),
        _ => Err(MapReaderError::InvalidLayer(format!(
            "Layer '{}' in map is not an tile layer",
            name,
        ))),
    }
}

fn terrain_tileset(map: &TiledMap) -> Result<&Arc<Tileset>, MapReaderError> {
    map.tilesets()
        .iter()
        .find(|tileset| tileset.name == TERRAIN_TILESET_NAME)
        .ok_or_else(|| {
            MapReaderError::TileSetNotFound(
                "Can't found terrain tileset in map must exist but is not found".to_string(),
            )
        })
}

fn terrain_image(map: &TiledMap) -> Result<Image, MapReaderError> {
    terrain_tileset(map)?.image.clone().ok_or_else(|| {
        MapReaderError::InvalidTileSet("Terrain tileset in map should contains image".to_string())
    })
}

fn decor_tileset(map: &TiledMap) -> Result<(usize, &Arc<Tileset>), MapReaderError> {
    map.tilesets()
        .iter()
        .enumerate()
        .find(|(_, tileset)| tileset.name == DECOR_TILESET_NAME)
        .ok_or(MapReaderError::TileSetNotFound(
            "Can't found decor tileset in map must exist but is not found".to_string(),
        ))
}

/// Mod nature of a terrain tileset tile
fn terrain_nature(tileset: &Tileset, id: u32, mod_: &Mod) -> Result<NatureIndex, MapReaderError> {
    let tile = tileset.get_tile(id).ok_or_else(|| {
        MapReaderError::TileError(format!(
            "Tile '{id}' in terrain layer in map is not found in tilesets",
        ))
    })?;

    let nature_id = match tile.properties.get(TILE_ID_PROPERTY_KEY) {
        Some(tiled::PropertyValue::StringValue(nature_id)) => nature_id,
        Some(_) => {
            return Err(MapReaderError::TileError(format!(
                "Tile '{id}' in terrain layer in map should contains {TILE_ID_PROPERTY_KEY} \
                string property but it is not",
            )));
        }
        None => {
            return Err(MapReaderError::TileError(format!(
                "Tile '{id}' in terrain layer in map should contains {TILE_ID_PROPERTY_KEY} property",
            )));
        }
    };

    mod_.nature_index(nature_id)
        .ok_or(MapReaderError::TerrainTileError(format!(
            "Terrain nature ID '{nature_id}' unknown from mod"
        )))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reader of a fake single file map (its folder is kept while the reader is used)
    fn reader() -> (tempfile::TempDir, MapReader) {
        let folder = tempfile::tempdir().unwrap();
        crate::split::tests_utils::single_map(folder.path(), 10, 10);
        let reader = MapReader::new(folder.path()).unwrap();
        (folder, reader)
    }

    #[test]
    fn test_missing_layer_error() {
        let error = reader().1.object_layer("does_not_exist").unwrap_err();
        assert_eq!(
            error.to_string(),
            "Layer not found: Failed to find layer 'does_not_exist' in map"
        );
    }

    #[test]
    fn test_wrong_layer_type_error() {
        let error = reader().1.object_layer(TERRAIN_LAYER_NAME).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Invalid layer: Layer 'terrain' in map is not an object layer"
        );
    }

    #[test]
    fn test_interiors_floors() {
        // Given: test map with a 3 floors building (H3), a 1 floor one (H1) and another 3 floors
        // one (T2), on a ground at 2 meters
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../maps/interiors_floors");
        let reader = MapReader::new(&path).unwrap();
        let mod_ = Mod::load(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/tests1"),
            None,
        )
        .unwrap();
        let w = WorldConfig::new(
            reader.width().unwrap() as u64,
            reader.height().unwrap() as u64,
        );

        // When
        let interiors = reader.interiors().unwrap();
        let tiles = reader.tiles(&w, &mod_).unwrap();

        // Then
        let floors: Vec<_> = interiors
            .iter()
            .map(|i| (i.floors, i.floor_height))
            .collect();
        assert_eq!(
            floors,
            vec![(3, Meters(3.)), (1, Meters(3.)), (3, Meters(3.))]
        );
        let floor_z = |x: u64, y: u64| tiles[(y * w.world_width() + x) as usize].floor_z;
        // H3 inside and wall
        assert_eq!(floor_z(25, 25), Meters(6.));
        assert_eq!(floor_z(29, 25), Meters(6.));
        // H1
        assert_eq!(floor_z(35, 17), Meters(0.));
        // Outside
        assert_eq!(floor_z(30, 25), Meters(0.));
        assert_eq!(floor_z(19, 25), Meters(0.));
    }

    #[test]
    fn test_build_all_maps() {
        let maps = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../maps");
        for entry in std::fs::read_dir(maps).unwrap() {
            let path = entry.unwrap().path();
            if path.join(SINGLE_MAP_FILE).exists() || world_file(&path).exists() {
                MapReader::new(&path)
                    .and_then(|reader| reader.build())
                    .unwrap_or_else(|e| panic!("{}: {}", path.display(), e));
            }
        }
    }
}
