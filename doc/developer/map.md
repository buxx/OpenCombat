# Map

## Files

Maps of `maps/` are chunked maps (see [Big maps (chunks)](#big-maps-chunks)). A single file map,
as made with Tiled or a map generator, is a folder composed of:

- `background.png`: map background image
- `height.png`: tileset image of height gradients
- `height.tsx`: [Tiled](https://doc.mapeditor.org/en/stable/reference/tmx-map-format/) tileset file of height tileset
- `interiors.png`: map background image containing only building interiors
- `meta.toml`: map configurations
- `terrain.png`: tileset image of terrain types
- `terrain.tsx`: [Tiled](https://doc.mapeditor.org/en/stable/reference/tmx-map-format/) tileset file of terrain types
- `decor.png`: tileset image of "on the top" vegetation
- `decor.tsx`: [Tiled](https://doc.mapeditor.org/en/stable/reference/tmx-map-format/) tileset file of "on the top" vegetation
- `world.tmx`: [Tiled](https://doc.mapeditor.org/en/stable/reference/tmx-map-format/) map file of the map

## Resume

A map is based on the [Tiled](https://doc.mapeditor.org/en/stable/reference/tmx-map-format/) map format and use tileset mechanisms. It is not the most appropriate format but permit "quick" map creation and edition using the Tiled software.

A map is composed by:

- A background image, which is draw at the bottom
- A grid of "terrain" tile, composed by `terrain` tileset, to specify terrain nature
- A grid of "height" tile, composed by `height` tileset, to specify the z axis of terrain
- A grid of "decor" tile, composed by `decor` tileset, to specify the "on the top" vegetation / decor
- A decor tile (in `decor.tsx`) can own a `DESTRUCTION_RESISTANCE` float property (default `0.5`): it is removed by an explosion in whose destruction rayon the destruction force is greater
- An objet layer "interior_zones", to indicate which zone must display "interiors.png" part when soldier in it
- An objet layer "spawn_zones", to indicate map split and enable/disable zones in deployment phase
- An objet layer "flags", tu indicate placement of flags to capture

## Big maps (chunks)

The world is split in regions of `REGION_SIZE` (1000) tiles, border regions are smaller. A single
`world.tmx` map must fit in one region. A bigger map is cut in chunks, one per region, laid out
by a [Tiled world](https://doc.mapeditor.org/en/stable/manual/worlds/) file:

- `<map folder name>.world` (for example `dieppe/dieppe.world`): Tiled world, listing chunks and `objects.tmx` (open it in Tiled to edit the map)
- `chunks/<x>_<y>.tmx`: tile layers of region `x`,`y`, with its background and interiors images
- `chunks/<x>_<y>_background_image.png`, `chunks/<x>_<y>_interiors_image.png`: images of the region
- `objects.tmx`: object layers (spawn zones, flags, places, interiors zones) of the whole map
- other files (tilesets, `meta.toml`, minimaps) as for a single file map

The server never decodes the whole background: region images are the chunks ones. To cut a single
file map (for example made with Tiled or a map generator):

```
cargo run --release --bin world_split -- <map folder> <new map folder>
```

To make a huge test map, repeat a single file map in a grid (copies mirrored so that borders
connect, objects renamed with a `_c<column>r<row>` suffix):

```
cargo run --release --bin world_mosaic -- <map folder> <new map folder> --columns 3 --rows 3
```

## CLI helpers

To help to initialize or update with recent tileset a map, you can use the `world` command:

```
Usage: world [OPTIONS] <PATH>

Arguments:
  <PATH>  Folder which contain (or already contain) world

Options:
      --mod <MOD>                  Path to the mod folder (required if snapshot used)
      --snapshot <SNAPSHOT>        File path to the snapshot file to initialize
      --width <WIDTH>              World width in tiles (required if initializing new world)
      --height <HEIGHT>            World height in tiles (required if initializing new world)
      --tile-size <TILE_SIZE>      Tile size (in pixel) [default: 5]
      --terrain-tsx <TERRAIN_TSX>  Terrain tsx source file
      --terrain-png <TERRAIN_PNG>  Terrain png source file
      --decor-tsx <DECOR_TSX>      Decor tsx source file
      --decor-png <DECOR_PNG>      Decor png source file
  -v, --verbose                    Print analysis informations
      --replace                    Replace files like terrain.tsx, snaphost, etc
  -h, --help                       Print help
  -V, --version                    Print version
```

## In images

(not finished map ...)

![minidblue](src/minidblue.jpg)
![minidblue_terrain](src/minidblue_terrain.png)
![minidblue_height](src/minidblue_height.png)
![minidblue_height_3d](src/minidblue_height_3d.png)
