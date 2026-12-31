//! Cut a single file map ([`SINGLE_MAP_FILE`]) into chunks of [`REGION_SIZE`] tiles laid out by
//! a Tiled world file (see [`crate::reader::MapReader`]).
//!
//! Each chunk (`chunks/<x>_<y>.tmx`) holds its part of the tile layers and of the image layers
//! (`chunks/<x>_<y>_<layer>.png`). Object layers go in [`OBJECTS_FILE`], covering the whole map.
//! Other files of the map folder (tilesets, meta, minimaps, …) are copied as is.

use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
};

use anyhow::{Context, bail};
use oc_root::REGION_SIZE;
use quick_xml::{
    Reader, XmlVersion,
    escape::escape,
    events::{BytesStart, Event},
};

use crate::reader::{OBJECTS_FILE, SINGLE_MAP_FILE, WORLD_FILE};

/// Folder of chunks files, in the map folder
pub const CHUNKS_DIR: &str = "chunks";

pub(crate) type Attributes = Vec<(String, String)>;

/// Content of a single file map
#[derive(Debug, Default)]
pub(crate) struct Source {
    pub map: Attributes,
    /// `firstgid` and `source` attributes of (external) tilesets
    pub tilesets: Vec<(String, String)>,
    pub layers: Vec<Layer>,
    /// Object layers, as written in source
    pub objects: Vec<String>,
}

#[derive(Debug)]
pub(crate) enum Layer {
    Tiles {
        attributes: Attributes,
        gids: Vec<u32>,
    },
    Image {
        attributes: Attributes,
        source: String,
    },
}

/// Cut map of `source` folder into chunks, written in `target` folder (must not exist, or be
/// empty)
pub fn split(source: &Path, target: &Path) -> anyhow::Result<()> {
    let tmx = source.join(SINGLE_MAP_FILE);
    let content = std::fs::read_to_string(&tmx).context(format!("Read {}", tmx.display()))?;
    let map = parse(&content).context(format!("Parse {}", tmx.display()))?;
    let width = map.attribute("width")? * map.attribute("tilewidth")?;
    let height = map.attribute("height")? * map.attribute("tileheight")?;
    let images = map.images(source)?;

    // Decoded image of the layer being cut (chunks are written layer by layer)
    let mut decoded: Option<(String, image::DynamicImage)> = None;
    write_chunks(
        &map,
        target,
        &mut |name, x, y, chunk_width, chunk_height| {
            if decoded.as_ref().map(|(name_, _)| name_.as_str()) != Some(name) {
                decoded = None;
                let path = &images
                    .iter()
                    .find(|(name_, _)| name_ == name)
                    .context(format!("Image layer '{name}' not found"))?
                    .1;
                let image = decode(path)?;
                if (image.width(), image.height()) != (width, height) {
                    bail!(
                        "{} is {}x{} pixels but map is {width}x{height} pixels",
                        path.display(),
                        image.width(),
                        image.height(),
                    );
                }
                decoded = Some((name.to_string(), image));
            }
            let (_, image) = decoded.as_ref().expect("Decoded just before");
            Ok(image.crop_imm(x, y, chunk_width, chunk_height))
        },
    )?;

    let mut skip: Vec<PathBuf> = images.into_iter().map(|(_, path)| path).collect();
    skip.push(tmx);
    copy_files(source, target, &skip)
}

/// Decode an image, whatever its size
pub(crate) fn decode(path: &Path) -> anyhow::Result<image::DynamicImage> {
    let mut reader = image::ImageReader::open(path)
        .context(format!("Open {}", path.display()))?
        .with_guessed_format()
        .context(format!("Read {} format", path.display()))?;
    reader.no_limits();
    reader
        .decode()
        .context(format!("Decode {}", path.display()))
}

/// Image area of an image layer: `(layer name, x, y, width, height)`, in pixels
pub(crate) type ImageArea<'a> =
    dyn FnMut(&str, u32, u32, u32, u32) -> anyhow::Result<image::DynamicImage> + 'a;

/// Write `map` as chunks in `target` (must not exist, or be empty), with images given by `image`
pub(crate) fn write_chunks(
    map: &Source,
    target: &Path,
    image: &mut ImageArea,
) -> anyhow::Result<()> {
    let width = map.attribute("width")?;
    let height = map.attribute("height")?;
    let tile_width = map.attribute("tilewidth")?;
    let tile_height = map.attribute("tileheight")?;

    if target.exists()
        && std::fs::read_dir(target)
            .context(format!("Read {}", target.display()))?
            .next()
            .is_some()
    {
        bail!("{} must not exist or be empty", target.display());
    }
    std::fs::create_dir_all(target.join(CHUNKS_DIR))
        .context(format!("Create {}", target.display()))?;

    let region = REGION_SIZE as u32;
    let (columns, rows) = (width.div_ceil(region), height.div_ceil(region));
    let chunk_size = |column: u32, row: u32| {
        (
            region.min(width - column * region),
            region.min(height - row * region),
        )
    };

    // Tile layers
    for row in 0..rows {
        for column in 0..columns {
            let (chunk_width, chunk_height) = chunk_size(column, row);
            let path = target.join(chunk_file(column, row));
            tracing::info!("Write {}", path.display());
            let content = map.chunk(column, row, chunk_width, chunk_height)?;
            std::fs::write(&path, content).context(format!("Write {}", path.display()))?;
        }
    }

    // Image layers
    for layer in &map.layers {
        let Layer::Image { attributes, .. } = layer else {
            continue;
        };
        let name = attribute(attributes, "name")?;
        for row in 0..rows {
            for column in 0..columns {
                let (chunk_width, chunk_height) = chunk_size(column, row);
                let output = target
                    .join(CHUNKS_DIR)
                    .join(chunk_image_file(column, row, name));
                tracing::info!("Write {}", output.display());
                image(
                    name,
                    column * region * tile_width,
                    row * region * tile_height,
                    chunk_width * tile_width,
                    chunk_height * tile_height,
                )?
                .save(&output)
                .context(format!("Write {}", output.display()))?;
            }
        }
    }

    // Object layers
    let objects = target.join(OBJECTS_FILE);
    tracing::info!("Write {}", objects.display());
    std::fs::write(&objects, map.objects()?).context(format!("Write {}", objects.display()))?;

    // World
    let world = target.join(WORLD_FILE);
    tracing::info!("Write {}", world.display());
    let mut maps = vec![];
    for row in 0..rows {
        for column in 0..columns {
            let (chunk_width, chunk_height) = chunk_size(column, row);
            maps.push(serde_json::json!({
                "fileName": chunk_file(column, row),
                "x": column * region * tile_width,
                "y": row * region * tile_height,
                "width": chunk_width * tile_width,
                "height": chunk_height * tile_height,
            }));
        }
    }
    maps.push(serde_json::json!({
        "fileName": OBJECTS_FILE,
        "x": 0,
        "y": 0,
        "width": width * tile_width,
        "height": height * tile_height,
    }));
    let world_ = serde_json::json!({
        "maps": maps,
        "onlyShowAdjacentMaps": false,
        "type": "world",
    });
    std::fs::write(&world, serde_json::to_string_pretty(&world_)?)
        .context(format!("Write {}", world.display()))?;

    Ok(())
}

/// Copy files of `source` folder (not sub folders) in `target` folder, except `skip` ones
pub(crate) fn copy_files(source: &Path, target: &Path, skip: &[PathBuf]) -> anyhow::Result<()> {
    for entry in std::fs::read_dir(source).context(format!("Read {}", source.display()))? {
        let path = entry?.path();
        if !path.is_file() || skip.contains(&path) {
            continue;
        }
        let Some(name) = path.file_name() else {
            continue;
        };
        std::fs::copy(&path, target.join(name)).context(format!("Copy {}", path.display()))?;
    }

    Ok(())
}

/// Chunk file path, relative to the map folder
pub fn chunk_file(column: u32, row: u32) -> String {
    format!("{CHUNKS_DIR}/{column}_{row}.tmx")
}

/// Chunk image file name, relative to the chunks folder
pub fn chunk_image_file(column: u32, row: u32, layer: &str) -> String {
    format!("{column}_{row}_{layer}.png")
}

pub(crate) fn attribute<'a>(attributes: &'a Attributes, name: &str) -> anyhow::Result<&'a str> {
    attributes
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
        .context(format!("Attribute '{name}' not found"))
}

pub(crate) fn attributes(element: &BytesStart) -> anyhow::Result<Attributes> {
    element
        .attributes()
        .map(|attribute| {
            let attribute = attribute?;
            Ok((
                String::from_utf8(attribute.key.as_ref().to_vec())?,
                attribute
                    .normalized_value(XmlVersion::Explicit1_0)?
                    .to_string(),
            ))
        })
        .collect()
}

/// Opening tag content: `name key="value" …`, with replaced attributes
pub(crate) fn tag(name: &str, attributes: &Attributes, replace: &[(&str, String)]) -> String {
    let mut tag = name.to_string();
    for (key, value) in attributes {
        let value = replace
            .iter()
            .find(|(key_, _)| key_ == key)
            .map(|(_, value)| value.as_str())
            .unwrap_or(value);
        write!(tag, " {key}=\"{}\"", escape(value)).expect("Write in a string");
    }
    tag
}

pub(crate) fn parse(content: &str) -> anyhow::Result<Source> {
    let mut reader = Reader::from_str(content);
    let mut source = Source::default();
    // Tile layer being read
    let mut tiles: Option<(Attributes, Option<Vec<u32>>)> = None;
    // Image layer being read
    let mut image: Option<(Attributes, Option<String>)> = None;
    // Start offset of the object layer being read
    let mut objects: Option<usize> = None;

    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event()?;
        if let Some(objects_start) = objects {
            if let Event::End(element) = &event
                && element.name().as_ref() == b"objectgroup"
            {
                let end = reader.buffer_position() as usize;
                source.objects.push(content[objects_start..end].to_string());
                objects = None;
            }
            continue;
        }

        let (element, empty) = match event {
            Event::Start(element) => (element, false),
            Event::Empty(element) => (element, true),
            Event::Text(text) => {
                if let Some((_, gids)) = &mut tiles {
                    let text = std::str::from_utf8(text.as_ref())?;
                    let values = text
                        .split(',')
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(|value| value.parse::<u32>().context(format!("Gid '{value}'")))
                        .collect::<anyhow::Result<Vec<u32>>>()?;
                    gids.get_or_insert_default().extend(values);
                }
                continue;
            }
            Event::End(element) => {
                close(&mut source, element.name().as_ref(), &mut tiles, &mut image)?;
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };

        match element.name().as_ref() {
            b"map" => source.map = attributes(&element)?,
            b"tileset" => {
                if !empty {
                    bail!("Embedded tilesets are not supported, use tsx files");
                }
                let attributes = attributes(&element)?;
                source.tilesets.push((
                    attribute(&attributes, "firstgid")?.to_string(),
                    attribute(&attributes, "source")?.to_string(),
                ));
            }
            b"layer" => tiles = Some((attributes(&element)?, None)),
            b"data" => {
                let attributes = attributes(&element)?;
                if attribute(&attributes, "encoding").ok() != Some("csv")
                    || attribute(&attributes, "compression").is_ok()
                {
                    bail!("Only csv encoded tile layers are supported");
                }
            }
            b"imagelayer" => image = Some((attributes(&element)?, None)),
            b"image" => {
                if let Some((_, source_)) = &mut image {
                    *source_ = Some(attribute(&attributes(&element)?, "source")?.into());
                }
            }
            b"objectgroup" => match empty {
                true => source
                    .objects
                    .push(content[start..reader.buffer_position() as usize].to_string()),
                false => objects = Some(start),
            },
            b"group" => bail!("Group layers are not supported"),
            _ => {}
        }
        if empty {
            close(&mut source, element.name().as_ref(), &mut tiles, &mut image)?;
        }
    }

    Ok(source)
}

/// End of a layer element
fn close(
    source: &mut Source,
    name: &[u8],
    tiles: &mut Option<(Attributes, Option<Vec<u32>>)>,
    image: &mut Option<(Attributes, Option<String>)>,
) -> anyhow::Result<()> {
    match name {
        b"layer" => {
            let (attributes, gids) = tiles.take().context("Layer end without start")?;
            let name = attribute(&attributes, "name")?.to_string();
            let gids = gids.context(format!("Layer '{name}' without data"))?;
            source.layers.push(Layer::Tiles { attributes, gids });
        }
        b"imagelayer" => {
            let (attributes, source_) = image.take().context("Image layer end without start")?;
            let name = attribute(&attributes, "name")?.to_string();
            let source_ = source_.context(format!("Image layer '{name}' without image"))?;
            source.layers.push(Layer::Image {
                attributes,
                source: source_,
            });
        }
        _ => {}
    }
    Ok(())
}

impl Source {
    pub(crate) fn attribute(&self, name: &str) -> anyhow::Result<u32> {
        attribute(&self.map, name)?
            .parse()
            .context(format!("Map attribute '{name}'"))
    }

    /// Image layers names and image paths (in `folder`)
    pub(crate) fn images(&self, folder: &Path) -> anyhow::Result<Vec<(String, PathBuf)>> {
        self.layers
            .iter()
            .filter_map(|layer| match layer {
                Layer::Image { attributes, source } => Some((attributes, source)),
                Layer::Tiles { .. } => None,
            })
            .map(|(attributes, source)| {
                Ok((
                    attribute(attributes, "name")?.to_string(),
                    folder.join(source),
                ))
            })
            .collect()
    }

    /// Map element opening and tilesets, tilesets sources prefixed with `prefix`
    fn header(&self, width: u32, height: u32, prefix: &str) -> String {
        let mut content = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        let map = tag(
            "map",
            &self.map,
            &[("width", width.to_string()), ("height", height.to_string())],
        );
        writeln!(content, "<{map}>").expect("Write in a string");
        for (firstgid, source) in &self.tilesets {
            writeln!(
                content,
                " <tileset firstgid=\"{firstgid}\" source=\"{}\"/>",
                escape(format!("{prefix}{source}"))
            )
            .expect("Write in a string");
        }
        content
    }

    fn chunk(&self, column: u32, row: u32, width: u32, height: u32) -> anyhow::Result<String> {
        let map_width = self.attribute("width")?;
        let map_height = self.attribute("height")?;
        let (tile_width, tile_height) =
            (self.attribute("tilewidth")?, self.attribute("tileheight")?);
        let region = REGION_SIZE as u32;
        let (x0, y0) = (column * region, row * region);
        let mut content = self.header(width, height, "../");

        for layer in &self.layers {
            match layer {
                Layer::Tiles { attributes, gids } => {
                    if gids.len() != (map_width * map_height) as usize {
                        bail!(
                            "Layer '{}' contains {} tiles, expected {}",
                            attribute(attributes, "name")?,
                            gids.len(),
                            map_width * map_height
                        );
                    }
                    let tag = tag(
                        "layer",
                        attributes,
                        &[("width", width.to_string()), ("height", height.to_string())],
                    );
                    let rows: Vec<String> = (y0..y0 + height)
                        .map(|y| {
                            let start = (y * map_width + x0) as usize;
                            gids[start..start + width as usize]
                                .iter()
                                .map(u32::to_string)
                                .collect::<Vec<_>>()
                                .join(",")
                        })
                        .collect();
                    writeln!(
                        content,
                        " <{tag}>\n  <data encoding=\"csv\">\n{}\n</data>\n </layer>",
                        rows.join(",\n")
                    )?;
                }
                Layer::Image { attributes, .. } => {
                    let name = attribute(attributes, "name")?;
                    let tag = tag("imagelayer", attributes, &[]);
                    writeln!(
                        content,
                        " <{tag}>\n  <image source=\"{}\" width=\"{}\" height=\"{}\"/>\n </imagelayer>",
                        escape(chunk_image_file(column, row, name)),
                        width * tile_width,
                        height * tile_height
                    )?;
                }
            }
        }

        content.push_str("</map>\n");
        Ok(content)
    }

    fn objects(&self) -> anyhow::Result<String> {
        let mut content = self.header(self.attribute("width")?, self.attribute("height")?, "");
        for objects in &self.objects {
            writeln!(content, " {objects}")?;
        }
        content.push_str("</map>\n");
        Ok(content)
    }
}

#[cfg(test)]
pub(crate) mod tests_utils {
    use super::*;

    /// Single file map of `width`x`height` tiles (5px), with varying terrain, height and decor
    pub fn single_map(folder: &Path, width: u32, height: u32) {
        let templates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/world");
        for file in [
            "terrain.tsx",
            "terrain.png",
            "decor.tsx",
            "decor.png",
            "height.tsx",
            "height.png",
        ] {
            std::fs::copy(templates.join(file), folder.join(file)).unwrap();
        }
        for (name, value) in [("background.png", 10), ("interiors.png", 20)] {
            let image = image::RgbaImage::from_fn(width * 5, height * 5, |x, _| {
                image::Rgba([value, (x / 5 % 256) as u8, 0, 255])
            });
            image.save(folder.join(name)).unwrap();
        }

        let csv = |gid: &dyn Fn(u32, u32) -> u32| {
            (0..height)
                .map(|y| {
                    (0..width)
                        .map(|x| gid(x, y).to_string())
                        .collect::<Vec<_>>()
                        .join(",")
                })
                .collect::<Vec<_>>()
                .join(",\n")
        };
        let terrain = csv(&|x, _| 1 + x % 2);
        let height_ = csv(&|x, y| 2021 + (x + y) % 3);
        let decor = csv(&|x, y| if (x + y) % 7 == 0 { 2001 } else { 0 });
        let (pw, ph) = (width * 5, height * 5);
        let tmx = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<map version="1.10" tiledversion="1.12.2" orientation="orthogonal" renderorder="right-down" width="{width}" height="{height}" tilewidth="5" tileheight="5" infinite="0" nextlayerid="9" nextobjectid="9">
 <tileset firstgid="1" source="terrain.tsx"/>
 <tileset firstgid="2001" source="decor.tsx"/>
 <tileset firstgid="2021" source="height.tsx"/>
 <layer id="1" name="terrain" width="{width}" height="{height}" opacity="0.55">
  <data encoding="csv">
{terrain}
</data>
 </layer>
 <layer id="2" name="height" width="{width}" height="{height}" visible="0">
  <data encoding="csv">
{height_}
</data>
 </layer>
 <layer id="3" name="decor" width="{width}" height="{height}">
  <data encoding="csv">
{decor}
</data>
 </layer>
 <imagelayer id="4" name="background_image">
  <image source="background.png" width="{pw}" height="{ph}"/>
 </imagelayer>
 <imagelayer id="5" name="interiors_image" visible="0">
  <image source="interiors.png" width="{pw}" height="{ph}"/>
 </imagelayer>
 <objectgroup id="6" name="flags">
  <object id="1" name="Across" x="4900" y="0" width="200" height="10"/>
 </objectgroup>
 <objectgroup id="7" name="spawn_zones">
  <object id="2" name="West" x="0" y="0" width="100" height="10"/>
 </objectgroup>
 <objectgroup id="8" name="interiors_zones">
  <object id="3" x="4990" y="0">
   <polygon points="0,0 20,0 20,10 0,10"/>
  </object>
 </objectgroup>
</map>
"#
        );
        std::fs::write(folder.join(SINGLE_MAP_FILE), tmx).unwrap();
        std::fs::write(folder.join("meta.toml"), "revision = 1\n").unwrap();
        for minimap in ["minimap.png", "hud_minimap.png"] {
            image::RgbaImage::new(4, 4)
                .save(folder.join(minimap))
                .unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use oc_mod::Mod;
    use oc_root::WorldConfig;

    use super::{tests_utils::single_map, *};
    use crate::reader::MapReader;

    #[test]
    fn test_split_map_reads_as_source() {
        // Given: a single file map of two regions wide
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let (width, height) = (REGION_SIZE as u32 + 200, 3);
        single_map(source.path(), width, height);
        let mod_ = Mod::load(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/tests1"),
            None,
        )
        .unwrap();
        let w = WorldConfig::new(width as u64, height as u64);

        // When
        split(source.path(), target.path()).unwrap();

        // Then: source can't be read (bigger than a region), split map reads as source content
        assert!(MapReader::new(source.path()).is_err());
        let split = MapReader::new(target.path()).unwrap();
        assert_eq!(
            (split.width().unwrap(), split.height().unwrap()),
            (width, height)
        );
        let chunks = split.chunks_images().unwrap();
        let chunks: Vec<_> = chunks
            .iter()
            .map(|c| (c.x, c.y, c.width, c.height))
            .collect();
        assert_eq!(chunks, vec![(0, 0, 1000, 3), (1000, 0, 200, 3)]);

        let tiles = split.tiles(&w, &mod_).unwrap();
        assert_eq!(tiles.len(), (width * height) as usize);
        let terrains: Vec<_> = (998..1002).map(|x| tiles[x].nature).collect();
        assert_ne!(terrains[0], terrains[1]);
        assert_eq!(terrains[0], terrains[2]);
        assert_eq!(terrains[1], terrains[3]);
        let z = |x: u32, y: u32| tiles[(y * width + x) as usize].z;
        assert_eq!((z(999, 0), z(1000, 0), z(1000, 1)), (0, 1, 2));

        let decor = split.decor().unwrap();
        let decor: Vec<u64> = decor.iter().flatten().map(|d| d.i.0).collect();
        let expected: Vec<u64> = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .filter(|(x, y)| (x + y) % 7 == 0)
            .map(|(x, y)| (y * width + x) as u64)
            .collect();
        assert_eq!(decor, expected);

        assert_eq!(split.flags().unwrap().len(), 1);
        assert_eq!(split.spawn_zones().unwrap().len(), 1);
        assert_eq!(split.interiors().unwrap().len(), 1);

        let background = image::open(target.path().join("chunks/1_0_background_image.png"))
            .unwrap()
            .to_rgba8();
        assert_eq!(background.dimensions(), (1000, 15));
        // Green is source tile column (modulo 256): 1000 % 256
        assert_eq!(background.get_pixel(0, 0).0, [10, 232, 0, 255]);
        assert!(target.path().join("meta.toml").exists());
        assert!(!target.path().join("background.png").exists());
    }
}

#[cfg(test)]
mod cache_tests {
    use image::GenericImageView;
    use oc_mod::Mod;
    use oc_root::{WorldConfig, files};

    use super::{tests_utils::single_map, *};
    use crate::{load::WorldLoader, reader::MapReader};

    #[test]
    fn test_cache_derived_from_chunks() {
        // Given: a split map of two regions wide, with an interior across both chunks
        let source = tempfile::tempdir().unwrap();
        let target = tempfile::tempdir().unwrap();
        let cache = tempfile::tempdir().unwrap();
        let (width, height) = (REGION_SIZE as u32 + 200, 3);
        single_map(source.path(), width, height);
        split(source.path(), target.path()).unwrap();
        let mod_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/tests1");
        let mod_ = Mod::load(&mod_path, None).unwrap();
        let w = WorldConfig::new(width as u64, height as u64);
        let map = MapReader::new(target.path()).unwrap();
        let roots = files::Roots::in_place(&mod_path, target.path(), cache.path()).unwrap();
        let files = files::Files::derived_only(roots.clone(), "", "world");
        let loader = WorldLoader::new(w.clone(), mod_, target.path().to_path_buf(), roots);

        // When
        loader.cache_derived(&map, &files).unwrap();

        // Then: each region is its chunk background, interior gets pixels of both chunks
        for (index, width) in [(0, 5000), (1, 1000)] {
            let region = files.fs(files::File::Region {
                index,
                width: w.region_width(),
                height: w.region_height(),
            });
            assert_eq!(image::open(region).unwrap().dimensions(), (width, 15));
        }
        let interior = map.interiors().unwrap()[0].id;
        let interior = image::open(files.fs(files::File::Interior(interior)))
            .unwrap()
            .to_rgba8();
        assert_eq!(interior.dimensions(), (20, 10));
        // Green is source tile column: 998 then 1000 (modulo 256)
        assert_eq!(interior.get_pixel(0, 0).0, [20, 230, 0, 255]);
        assert_eq!(interior.get_pixel(19, 0).0, [20, 233, 0, 255]);
    }
}
