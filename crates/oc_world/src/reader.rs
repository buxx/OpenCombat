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
use oc_root::{
    DEFAULT_DECOR_DESTRUCTION_RESISTANCE, DEFAULT_INTERIOR_DESTRUCTION_RESISTANCE,
    DEFAULT_INTERIOR_FLOOR_HEIGHT, DEFAULT_INTERIOR_FLOORS, DEFAULT_INTERIOR_PENETRATION_PROTECT,
    WorldConfig, geo::WorldVec2, physics::Meters,
};
use oc_utils::tileset::TILE_ID_PROPERTY_KEY;
use tiled::{
    FiniteTileLayer, Image, ImageLayer, Layer, LayerType, Loader, Map as TiledMap, ObjectLayer,
    TileLayer, Tileset,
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
}

#[derive(Debug, Clone)]
pub struct MapReader {
    folder: PathBuf,
    map: TiledMap,
}

impl MapReader {
    pub fn new(path: &Path) -> Result<Self, MapReaderError> {
        let mut loader = Loader::new();

        let map = match loader.load_tmx_map(path.join("world.tmx")) {
            Ok(map) => map,
            Err(error) => {
                return Result::Err(MapReaderError::MapNotFound(format!(
                    "Failed to load map {} : {}",
                    path.display(),
                    error
                )));
            }
        };

        Ok(Self {
            folder: path.to_path_buf(),
            map,
        })
    }

    fn layer(&self, name: &str) -> Result<Layer<'_>, MapReaderError> {
        self.map
            .layers()
            .find(|layer| layer.name == name)
            .ok_or_else(|| {
                MapReaderError::LayerNotFound(format!("Failed to find layer '{}' in map", name))
            })
    }

    fn image_layer(&self, name: &str) -> Result<ImageLayer<'_>, MapReaderError> {
        match self.layer(name)?.layer_type() {
            LayerType::Image(layer) => Ok(layer),
            _ => Err(MapReaderError::InvalidLayer(format!(
                "Layer '{}' in map is not an image layer",
                name,
            ))),
        }
    }

    fn layer_image(&self, name: &str) -> Result<Image, MapReaderError> {
        self.image_layer(name)?.image.clone().ok_or_else(|| {
            MapReaderError::InvalidLayer(format!("Layer '{}' in map must contains image", name))
        })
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

    fn finite_tile_layer(&self, name: &str) -> Result<FiniteTileLayer<'_>, MapReaderError> {
        match self.layer(name)?.layer_type() {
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

    fn background_image(&self) -> Result<Image, MapReaderError> {
        self.layer_image(BACKGROUND_IMAGE_LAYER_NAME)
    }

    fn interiors_image(&self) -> Result<Image, MapReaderError> {
        self.layer_image(INTERIORS_IMAGE_LAYER_NAME)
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

    fn terrain_layer(&self) -> Result<FiniteTileLayer<'_>, MapReaderError> {
        self.finite_tile_layer(TERRAIN_LAYER_NAME)
    }

    fn height_layer(&self) -> Result<FiniteTileLayer<'_>, MapReaderError> {
        self.finite_tile_layer(HEIGHT_LAYER_NAME)
    }

    fn decor_layer(&self) -> Result<FiniteTileLayer<'_>, MapReaderError> {
        self.finite_tile_layer(DECOR_LAYER_NAME)
    }

    pub fn width(&self) -> Result<u32, MapReaderError> {
        Ok(self.terrain_layer()?.width())
    }

    pub fn height(&self) -> Result<u32, MapReaderError> {
        Ok(self.terrain_layer()?.height())
    }

    pub fn size_pixels(&self) -> (f32, f32) {
        (
            (self.map.width * self.map.tile_width) as f32,
            (self.map.height * self.map.tile_height) as f32,
        )
    }

    fn terrain_tileset(&self) -> Result<&Arc<Tileset>, MapReaderError> {
        match self
            .map
            .tilesets()
            .iter()
            .filter(|tileset| tileset.name == TERRAIN_TILESET_NAME)
            .collect::<Vec<&Arc<Tileset>>>()
            .first()
        {
            Some(tileset) => Ok(tileset),
            None => Result::Err(MapReaderError::TileSetNotFound(
                "Can't found terrain tileset in map must exist but is not found".to_string(),
            )),
        }
    }

    fn terrain_image(&self) -> Result<Image, MapReaderError> {
        match &self.terrain_tileset()?.image {
            Some(image) => Ok(image.clone()),
            None => Result::Err(MapReaderError::InvalidTileSet(
                "Terrain tileset in map should contains image".to_string(),
            )),
        }
    }

    /// Map tiles, with interiors floors (see [`crate::tile::apply_floors`])
    pub fn tiles(&self, w: &WorldConfig, mod_: &Mod) -> Result<Vec<Tile>, MapReaderError> {
        let terrain_layer = self.terrain_layer()?;
        let height_layer = self.height_layer()?;
        let terrain_tileset = self.terrain_tileset()?;
        let mut tiles = vec![];

        let mut tile_id: u64 = 0;
        for y in 0..terrain_layer.height() {
            for x in 0..terrain_layer.width() {
                let terrain_layer_tile_data = match terrain_layer.get_tile_data(x as i32, y as i32)
                {
                    Some(data) => data,
                    None => {
                        return Result::Err(MapReaderError::TileError(format!(
                            "Tile at '{}'x'{}' in terrain layer in map must exist but is not found",
                            x, y,
                        )));
                    }
                };
                let height_layer_tile_data = match height_layer.get_tile_data(x as i32, y as i32) {
                    Some(data) => data,
                    None => {
                        return Result::Err(MapReaderError::TileError(format!(
                            "Tile at '{}'x'{}' in height layer in map must exist but is not found",
                            x, y,
                        )));
                    }
                };
                let terrain_tile_data = match terrain_tileset.get_tile(terrain_layer_tile_data.id())
                {
                    Some(tile) => tile.clone(),
                    None => {
                        return Result::Err(MapReaderError::TileError(format!(
                            "Tile '{}' in terrain layer in map is not found in tilesets",
                            terrain_layer_tile_data.id(),
                        )));
                    }
                };

                let id = match terrain_tile_data.properties.get(TILE_ID_PROPERTY_KEY) {
                    Some(id) => match id {
                        tiled::PropertyValue::StringValue(id) => id,
                        _ => {
                            return Result::Err(MapReaderError::TileError(format!(
                                "Tile '{}' in terrain layer in map should contains {} string property but it is not",
                                terrain_layer_tile_data.id(),
                                TILE_ID_PROPERTY_KEY,
                            )));
                        }
                    },
                    None => {
                        return Result::Err(MapReaderError::TileError(format!(
                            "Tile '{}' in terrain layer in map should contains {} property",
                            terrain_layer_tile_data.id(),
                            TILE_ID_PROPERTY_KEY,
                        )));
                    }
                };

                let z = height_layer_tile_data.id() as u8;
                let nature = mod_
                    .nature_index(id)
                    .ok_or(MapReaderError::TerrainTileError(format!(
                        "Terrain nature ID '{id}' unknown from mod"
                    )))?;
                let i = WorldTileIndex(tile_id);
                let prohibe = mod_.nature(nature).traversability.clone();
                let tile = Tile::new(i, nature, z, prohibe);

                tiles.push(tile);
                tile_id += 1;
            }
        }
        crate::tile::apply_floors(w, &mut tiles, &self.interiors()?);
        Ok(tiles)
    }

    fn decor_tileset(&self) -> Result<(usize, &Arc<Tileset>), MapReaderError> {
        self.map
            .tilesets()
            .iter()
            .enumerate()
            .find(|(_, tileset)| tileset.name == DECOR_TILESET_NAME)
            .ok_or(MapReaderError::TileSetNotFound(
                "Can't found decor tileset in map must exist but is not found".to_string(),
            ))
    }

    /// Decor of each tile of the map (same order than `tiles`)
    pub fn decor(&self) -> Result<Vec<Option<Decor>>, MapReaderError> {
        let decor_layer = self.decor_layer()?;
        let (decor_tileset_index, decor_tileset) = self.decor_tileset()?;
        let mut decor_tiles = vec![];

        let mut tile_id: u64 = 0;
        for y in 0..decor_layer.height() {
            for x in 0..decor_layer.width() {
                let tile = match decor_layer.get_tile_data(x as i32, y as i32) {
                    Some(data) if data.tileset_index() == decor_tileset_index => {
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
        let background_image_path = self.folder.join(&self.background_image()?.source);
        let interiors_image_path = self.folder.join(&self.interiors_image()?.source);
        let terrain_image_path = self.folder.join(&self.terrain_image()?.source);

        let interiors = self.interiors()?;
        let spawn_zones = self.spawn_zones()?;
        let width = self.width()?;
        let height = self.height()?;
        let decor = self.decor()?;
        let flags = self.flags()?;
        let places = self.places()?;

        Ok(Map::new(
            background_image_path,
            interiors_image_path,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn reader() -> MapReader {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../maps/height");
        MapReader::new(&path).unwrap()
    }

    #[test]
    fn test_missing_layer_error() {
        let error = reader().object_layer("does_not_exist").unwrap_err();
        assert_eq!(
            error.to_string(),
            "Layer not found: Failed to find layer 'does_not_exist' in map"
        );
    }

    #[test]
    fn test_wrong_layer_type_error() {
        let error = reader().object_layer(TERRAIN_LAYER_NAME).unwrap_err();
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
            if path.join("world.tmx").exists() {
                MapReader::new(&path)
                    .and_then(|reader| reader.build())
                    .unwrap_or_else(|e| panic!("{}: {}", path.display(), e));
            }
        }
    }
}
