//! Build a big map from a single file map ([`SINGLE_MAP_FILE`]) repeated in a grid, each copy
//! mirrored from its neighbors so that borders connect (test maps of huge size). The result is
//! written in chunks, see [`crate::split`]: the whole map image is never built.
//!
//! Copy at column `c` and row `r` is mirrored horizontally if `c` is odd, vertically if `r` is
//! odd. Its objects are mirrored too, renamed with a `_c<c>r<r>` suffix (except the first copy)
//! and get unique ids.

use std::{fmt::Write as _, path::Path};

use anyhow::{Context, bail};
use image::{DynamicImage, GenericImageView, RgbaImage, imageops::FilterType};
use oc_root::HUD_MINIMAP_SIZE;
use quick_xml::{
    Reader,
    escape::escape,
    events::{BytesStart, Event},
};

use crate::{
    load::{HUD_MINIMAP_FILE, MINIMAP_FILE},
    reader::SINGLE_MAP_FILE,
    split::{
        Attributes, Layer, Source, attribute, attributes, copy_files, decode, parse, tag,
        write_chunks,
    },
};

/// Write in `target` (must not exist, or be empty) the map of `source` folder repeated
/// `columns`x`rows` times
pub fn mosaic(source: &Path, target: &Path, columns: u32, rows: u32) -> anyhow::Result<()> {
    if columns == 0 || rows == 0 {
        bail!("Columns and rows must be positive");
    }
    let tmx = source.join(SINGLE_MAP_FILE);
    let content = std::fs::read_to_string(&tmx).context(format!("Read {}", tmx.display()))?;
    let map = parse(&content).context(format!("Parse {}", tmx.display()))?;
    let grid = Grid {
        columns,
        rows,
        width: map.attribute("width")?,
        height: map.attribute("height")?,
        tile_width: map.attribute("tilewidth")?,
        tile_height: map.attribute("tileheight")?,
    };
    let mosaic = grid.source(&map)?;

    let images = map.images(source)?;
    // Decoded source image of the layer being written (chunks are written layer by layer)
    let mut decoded: Option<(String, RgbaImage)> = None;
    write_chunks(&mosaic, target, &mut |name, x, y, width, height| {
        if decoded.as_ref().map(|(name_, _)| name_.as_str()) != Some(name) {
            decoded = None;
            let path = &images
                .iter()
                .find(|(name_, _)| name_ == name)
                .context(format!("Image layer '{name}' not found"))?
                .1;
            let image = decode(path)?.to_rgba8();
            if image.dimensions() != grid.size_pixels() {
                bail!("{} size differs from map size", path.display());
            }
            decoded = Some((name.to_string(), image));
        }
        let (_, image) = decoded.as_ref().expect("Decoded just before");
        let (source_width, source_height) = grid.size_pixels();
        Ok(DynamicImage::ImageRgba8(RgbaImage::from_fn(
            width,
            height,
            |x_, y_| {
                let x = mirror(x + x_, source_width);
                let y = mirror(y + y_, source_height);
                *image.get_pixel(x, y)
            },
        )))
    })?;

    for (file, size) in [
        (MINIMAP_FILE, None),
        (HUD_MINIMAP_FILE, Some(HUD_MINIMAP_SIZE)),
    ] {
        let path = source.join(file);
        let minimap = decode(&path)?;
        let (width, height) = size.map(|s| (s, s)).unwrap_or(minimap.dimensions());
        let output = target.join(file);
        tracing::info!("Write {}", output.display());
        grid.minimap(&minimap, width, height)
            .save(&output)
            .context(format!("Write {}", output.display()))?;
    }

    let mut skip: Vec<_> = images.into_iter().map(|(_, path)| path).collect();
    skip.extend([
        tmx,
        source.join(MINIMAP_FILE),
        source.join(HUD_MINIMAP_FILE),
    ]);
    copy_files(source, target, &skip)
}

/// Position in source of a position in mosaic, along one axis (`size` is the source size)
fn mirror(value: u32, size: u32) -> u32 {
    let (copy, local) = (value / size, value % size);
    match copy % 2 {
        0 => local,
        _ => size - 1 - local,
    }
}

struct Grid {
    columns: u32,
    rows: u32,
    /// Source size, in tiles
    width: u32,
    height: u32,
    tile_width: u32,
    tile_height: u32,
}

impl Grid {
    fn size_pixels(&self) -> (u32, u32) {
        (self.width * self.tile_width, self.height * self.tile_height)
    }

    /// Mosaic map (without image sources: images are made from source ones)
    fn source(&self, map: &Source) -> anyhow::Result<Source> {
        let (width, height) = (self.width * self.columns, self.height * self.rows);
        let next_object_id: u32 = map.attribute("nextobjectid")?;
        let copies = self.columns * self.rows;

        let layers = map
            .layers
            .iter()
            .map(|layer| match layer {
                Layer::Tiles { attributes, gids } => {
                    if gids.len() != (self.width * self.height) as usize {
                        bail!(
                            "Layer '{}' size differs from map size",
                            attribute(attributes, "name")?
                        );
                    }
                    let gids = (0..height)
                        .flat_map(|y| (0..width).map(move |x| (x, y)))
                        .map(|(x, y)| {
                            let (x, y) = (mirror(x, self.width), mirror(y, self.height));
                            gids[(y * self.width + x) as usize]
                        })
                        .collect();
                    Ok(Layer::Tiles {
                        attributes: attributes.clone(),
                        gids,
                    })
                }
                Layer::Image { attributes, .. } => Ok(Layer::Image {
                    attributes: attributes.clone(),
                    source: String::new(),
                }),
            })
            .collect::<anyhow::Result<Vec<_>>>()?;

        let objects = map
            .objects
            .iter()
            .map(|group| self.objects(group, next_object_id))
            .collect::<anyhow::Result<Vec<_>>>()?;

        let mut map_ = map.map.clone();
        for (key, value) in [
            ("width", width),
            ("height", height),
            ("nextobjectid", next_object_id * copies),
        ] {
            if let Some((_, value_)) = map_.iter_mut().find(|(key_, _)| key_ == key) {
                *value_ = value.to_string();
            }
        }

        Ok(Source {
            map: map_,
            tilesets: map.tilesets.clone(),
            layers,
            objects,
        })
    }

    /// Object layer (as written in source) with objects of each copy
    fn objects(&self, group: &str, next_object_id: u32) -> anyhow::Result<String> {
        let (attributes_, objects) = parse_objects(group)?;
        let (width, height) = self.size_pixels();
        let (width, height) = (width as f32, height as f32);
        let mut content = format!("<{}>\n", tag("objectgroup", &attributes_, &[]));

        for row in 0..self.rows {
            for column in 0..self.columns {
                let copy = row * self.columns + column;
                let (flip_x, flip_y) = (column % 2 == 1, row % 2 == 1);
                let (offset_x, offset_y) = (column as f32 * width, row as f32 * height);
                let point = |x: f32, y: f32| {
                    (
                        offset_x + if flip_x { width - x } else { x },
                        offset_y + if flip_y { height - y } else { y },
                    )
                };

                for object in &objects {
                    let number = |key: &str| -> anyhow::Result<f32> {
                        attribute(&object.attributes, key)
                            .unwrap_or("0")
                            .parse()
                            .context(format!("Object attribute '{key}'"))
                    };
                    let (x, y) = (number("x")?, number("y")?);
                    let (x, y) = match object.shape {
                        // Rectangle position is its top left corner
                        Shape::Rect => {
                            let (w, h) = (number("width")?, number("height")?);
                            let (x, y) = point(x, y);
                            (
                                if flip_x { x - w } else { x },
                                if flip_y { y - h } else { y },
                            )
                        }
                        _ => point(x, y),
                    };
                    let id: u32 = attribute(&object.attributes, "id")?
                        .parse()
                        .context("Object id")?;
                    let mut replace = vec![
                        ("id", (id + copy * next_object_id).to_string()),
                        ("x", x.to_string()),
                        ("y", y.to_string()),
                    ];
                    if copy != 0
                        && let Ok(name) = attribute(&object.attributes, "name")
                        && !name.is_empty()
                    {
                        replace.push(("name", format!("{name}_c{column}r{row}")));
                    }
                    let tag = tag("object", &object.attributes, &replace);
                    writeln!(content, "  <{tag}>")?;
                    if let Some(properties) = &object.properties {
                        writeln!(content, "   {properties}")?;
                    }
                    match &object.shape {
                        Shape::Rect => {}
                        Shape::Point => writeln!(content, "   <point/>")?,
                        Shape::Polygon(points) => {
                            let points: Vec<String> = points
                                .iter()
                                .map(|(px, py)| {
                                    let px = if flip_x { -px } else { *px };
                                    let py = if flip_y { -py } else { *py };
                                    format!("{px},{py}")
                                })
                                .collect();
                            writeln!(
                                content,
                                "   <polygon points=\"{}\"/>",
                                escape(points.join(" "))
                            )?;
                        }
                    }
                    writeln!(content, "  </object>")?;
                }
            }
        }

        content.push_str(" </objectgroup>");
        Ok(content)
    }

    /// Mosaic of mirrored copies of `minimap`, resized to `width`x`height`
    fn minimap(&self, minimap: &DynamicImage, width: u32, height: u32) -> RgbaImage {
        let (cell_width, cell_height) = (
            width.div_ceil(self.columns).max(1),
            height.div_ceil(self.rows).max(1),
        );
        let cell = minimap
            .resize_exact(cell_width, cell_height, FilterType::Triangle)
            .to_rgba8();
        RgbaImage::from_fn(width, height, |x, y| {
            *cell.get_pixel(mirror(x, cell_width), mirror(y, cell_height))
        })
    }
}

#[derive(Debug)]
enum Shape {
    Rect,
    Point,
    /// Points relative to object position
    Polygon(Vec<(f32, f32)>),
}

#[derive(Debug)]
struct Object {
    attributes: Attributes,
    shape: Shape,
    /// `<properties>` element, as written in source
    properties: Option<String>,
}

/// Object layer attributes and objects
fn parse_objects(group: &str) -> anyhow::Result<(Attributes, Vec<Object>)> {
    let mut reader = Reader::from_str(group);
    let mut group_attributes = vec![];
    let mut objects = vec![];
    let mut object: Option<Object> = None;
    let mut properties: Option<usize> = None;

    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event()?;
        if let Some(properties_start) = properties {
            if let Event::End(element) = &event
                && element.name().as_ref() == b"properties"
            {
                let end = reader.buffer_position() as usize;
                if let Some(object) = &mut object {
                    object.properties = Some(group[properties_start..end].to_string());
                }
                properties = None;
            }
            continue;
        }

        let (element, empty): (BytesStart, bool) = match event {
            Event::Start(element) => (element, false),
            Event::Empty(element) => (element, true),
            Event::End(element) => {
                if element.name().as_ref() == b"object" {
                    objects.push(object.take().context("Object end without start")?);
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };

        match element.name().as_ref() {
            b"objectgroup" => group_attributes = attributes(&element)?,
            b"object" => {
                let attributes = attributes(&element)?;
                if attribute(&attributes, "rotation").is_ok_and(|r| r != "0") {
                    bail!("Rotated objects are not supported");
                }
                if attribute(&attributes, "gid").is_ok() {
                    bail!("Tile objects are not supported");
                }
                let object_ = Object {
                    attributes,
                    shape: Shape::Rect,
                    properties: None,
                };
                match empty {
                    true => objects.push(object_),
                    false => object = Some(object_),
                }
            }
            b"properties" if !empty => properties = Some(start),
            b"point" => {
                if let Some(object) = &mut object {
                    object.shape = Shape::Point;
                }
            }
            b"polygon" => {
                if let Some(object) = &mut object {
                    let points = attribute(&attributes(&element)?, "points")?
                        .split_whitespace()
                        .map(|point| {
                            let (x, y) = point.split_once(',').context("Polygon point")?;
                            Ok((x.parse()?, y.parse()?))
                        })
                        .collect::<anyhow::Result<Vec<(f32, f32)>>>()?;
                    object.shape = Shape::Polygon(points);
                }
            }
            b"ellipse" | b"polyline" | b"text" => {
                bail!("Ellipse, polyline and text objects are not supported")
            }
            _ => {}
        }
    }

    Ok((group_attributes, objects))
}

#[cfg(test)]
mod tests {
    use oc_mod::Mod;
    use oc_root::WorldConfig;

    use super::*;
    use crate::{reader::MapReader, split::tests_utils::single_map};

    #[test]
    fn test_mosaic_mirrors_copies() {
        // Given: a single file map of 1200x3 tiles, repeated twice horizontally
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let (width, height) = (1200, 3);
        single_map(source.path(), width, height);
        let mod_ = Mod::load(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/tests1"),
            None,
        )
        .unwrap();

        // When
        mosaic(source.path(), target.path(), 2, 1).unwrap();

        // Then: tiles of second copy are mirrored
        let map = MapReader::new(target.path()).unwrap();
        let (width_, height_) = (map.width().unwrap(), map.height().unwrap());
        assert_eq!((width_, height_), (2 * width, height));
        let w = WorldConfig::new(width_ as u64, height_ as u64);
        let tiles = map.tiles(&w, &mod_).unwrap();
        let tile = |x: u32, y: u32| &tiles[(y * width_ + x) as usize];
        for (x, y) in [(0, 0), (1, 0), (7, 1), (1199, 2)] {
            let mirrored = 2 * width - 1 - x;
            assert_eq!(tile(x, y).nature, tile(mirrored, y).nature);
            assert_eq!(tile(x, y).z, tile(mirrored, y).z);
        }
        let decor = map.decor().unwrap();
        for x in 0..width {
            let mirrored = 2 * width - 1 - x;
            assert_eq!(
                decor[x as usize].is_some(),
                decor[mirrored as usize].is_some()
            );
        }

        // Objects are mirrored, renamed and get unique ids
        let zones = map.spawn_zones().unwrap();
        let zones: Vec<_> = zones
            .iter()
            .map(|z| (z.name.0.clone(), z.start.x))
            .collect();
        assert_eq!(
            zones,
            vec![("West".to_string(), 0.), ("West_c1r0".to_string(), 11900.)]
        );
        let interiors = map.interiors().unwrap();
        assert_eq!(interiors.len(), 2);
        assert_ne!(interiors[0].id, interiors[1].id);
        assert_eq!(interiors[1].start.x, 6990.);
        assert_eq!(map.flags().unwrap()[1].name.0, "Across_c1r0");

        // Images are mirrored: green is source tile column (modulo 256)
        let background = image::open(target.path().join("chunks/1_0_background_image.png"))
            .unwrap()
            .to_rgba8();
        // Mosaic pixel 7000 is source pixel 6000 - 1 - 1000, tile column 999
        assert_eq!(
            background.get_pixel(2000, 0).0,
            [10, (999 % 256) as u8, 0, 255]
        );
        let hud = image::open(target.path().join(HUD_MINIMAP_FILE)).unwrap();
        assert_eq!(hud.dimensions(), (HUD_MINIMAP_SIZE, HUD_MINIMAP_SIZE));
        assert!(target.path().join(MINIMAP_FILE).exists());
        assert!(target.path().join("meta.toml").exists());
    }
}
