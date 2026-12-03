// WARNING: AI generated
//! Fill the `terrain` layer of a map `world.tmx` from its `background.png` and `interiors.png`.
//!
//! Land cover (forest, wheat, crop fields, meadow) is classified from sample rectangles given in a
//! per-map `terrain.toml`. Then paths/roads, tree crowns, trunks and buildings are layered on top.
//!
//! Example of `terrain.toml` (rectangles are `[x0, y0, x1, y1]` in tiles, end excluded):
//!
//! ```toml
//! [samples]
//! forest = [[200, 620, 340, 840]]
//! wheat = [[5, 5, 90, 90]]
//! crop = [[210, 5, 340, 80]]
//! meadow = [[230, 450, 330, 540]]
//!
//! [roads]
//! # Paved (Concrete) pieces smaller than this become Dirt
//! min_size = 100
//! # Zones where no Concrete road can be produced (Dirt instead)
//! no_paved = [[124, 0, 139, 11]]
//! # Zones where detected paths are paved (Concrete), even in woods
//! paved = [[290, 687, 350, 844]]
//! ```
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
};

use anyhow::{Context, bail};
use clap::Parser;
use serde::Deserialize;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug, Clone)]
#[command(version, about = "Fill world.tmx terrain layer from background image", long_about = None)]
struct Args {
    /// Map folder (containing world.tmx, terrain.tsx, background.png and interiors.png)
    #[clap()]
    path: PathBuf,

    /// Configuration file (default: <path>/terrain.toml)
    #[clap(long)]
    config: Option<PathBuf>,

    /// Write the result in this tmx file instead of <path>/world.tmx
    #[clap(long)]
    output: Option<PathBuf>,

    /// Keep tiles already painted in world.tmx terrain layer (all tiles which are not ShortGrass)
    #[clap(long, action)]
    keep_painted: bool,

    /// Write a preview png (background tile colors on the left, generated terrain on the right)
    #[clap(long)]
    preview: Option<PathBuf>,

    /// Tile size (in pixel)
    #[clap(long, default_value = "5")]
    tile_size: usize,
}

type Rect = [usize; 4];

#[derive(Debug, Deserialize)]
struct Config {
    samples: Samples,
    #[serde(default)]
    roads: Roads,
}

#[derive(Debug, Deserialize)]
struct Samples {
    forest: Vec<Rect>,
    wheat: Vec<Rect>,
    crop: Vec<Rect>,
    meadow: Vec<Rect>,
}

#[derive(Debug, Deserialize)]
#[serde(default)]
struct Roads {
    min_size: usize,
    no_paved: Vec<Rect>,
    paved: Vec<Rect>,
}

impl Default for Roads {
    fn default() -> Self {
        Self {
            min_size: 100,
            no_paved: vec![],
            paved: vec![],
        }
    }
}

const FOREST: u8 = 0;
const WHEAT: u8 = 1;
const CROP: u8 = 2;
const MEADOW: u8 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Nature {
    ShortGrass,
    MiddleGrass,
    HighGrass,
    Dirt,
    Concrete,
    BrickWall,
    ConcreteWall,
    Trunk,
    Underbrush,
    LightUnderbrush,
}

impl Nature {
    const ALL: [Nature; 10] = [
        Nature::ShortGrass,
        Nature::MiddleGrass,
        Nature::HighGrass,
        Nature::Dirt,
        Nature::Concrete,
        Nature::BrickWall,
        Nature::ConcreteWall,
        Nature::Trunk,
        Nature::Underbrush,
        Nature::LightUnderbrush,
    ];

    fn name(&self) -> &'static str {
        match self {
            Nature::ShortGrass => "ShortGrass",
            Nature::MiddleGrass => "MiddleGrass",
            Nature::HighGrass => "HighGrass",
            Nature::Dirt => "Dirt",
            Nature::Concrete => "Concrete",
            Nature::BrickWall => "BrickWall",
            Nature::ConcreteWall => "ConcreteWall",
            Nature::Trunk => "Trunk",
            Nature::Underbrush => "Underbrush",
            Nature::LightUnderbrush => "LightUnderbrush",
        }
    }

    fn preview_color(&self) -> [u8; 3] {
        match self {
            Nature::ShortGrass => [120, 200, 80],
            Nature::MiddleGrass => [160, 255, 120],
            Nature::HighGrass => [255, 220, 0],
            Nature::Dirt => [200, 150, 90],
            Nature::Concrete => [170, 170, 170],
            Nature::BrickWall => [220, 0, 0],
            Nature::ConcreteWall => [80, 80, 255],
            Nature::Trunk => [60, 30, 0],
            Nature::Underbrush => [0, 90, 0],
            Nature::LightUnderbrush => [40, 150, 60],
        }
    }
}

/// Tiles grid dimensions
#[derive(Debug, Clone, Copy)]
struct Dim {
    w: usize,
    h: usize,
}

impl Dim {
    fn len(&self) -> usize {
        self.w * self.h
    }

    fn rect(&self, rect: &Rect) -> impl Iterator<Item = usize> + '_ {
        let [x0, y0, x1, y1] = *rect;
        let (x1, y1) = (x1.min(self.w), y1.min(self.h));
        (y0..y1).flat_map(move |y| (x0..x1).map(move |x| y * self.w + x))
    }
}

fn main() -> Result<(), anyhow::Error> {
    let args = Args::parse();
    setup_logging()?;

    let config_path = args
        .config
        .clone()
        .unwrap_or_else(|| args.path.join("terrain.toml"));
    let config: Config = toml::from_str(
        &std::fs::read_to_string(&config_path)
            .context(format!("Read {}", config_path.display()))?,
    )
    .context(format!("Parse {}", config_path.display()))?;

    let world_path = args.path.join("world.tmx");
    let tmx =
        std::fs::read_to_string(&world_path).context(format!("Read {}", world_path.display()))?;
    let gids = gids(&args.path, &tmx)?;

    let ts = args.tile_size;
    let background_path = args.path.join("background.png");
    tracing::info!("Read {}", background_path.display());
    let background = ::image::open(&background_path)
        .context(format!("Open {}", background_path.display()))?
        .to_rgb8();
    let (bw, bh) = (background.width() as usize, background.height() as usize);
    if bw % ts != 0 || bh % ts != 0 {
        bail!("Background size ({bw}x{bh}) is not a multiple of tile size ({ts})");
    }
    let d = Dim {
        w: bw / ts,
        h: bh / ts,
    };
    tracing::info!("World is {}x{} tiles", d.w, d.h);

    let (data_start, data_end) = terrain_data_range(&tmx)?;
    let existing = parse_csv(&tmx[data_start..data_end])?;
    if existing.len() != d.len() {
        bail!(
            "Terrain layer has {} tiles but background gives {}",
            existing.len(),
            d.len()
        );
    }

    let interiors_path = args.path.join("interiors.png");
    let interiors = ::image::open(&interiors_path)
        .context(format!("Open {}", interiors_path.display()))?
        .to_rgba8();
    if interiors.width() as usize != bw || interiors.height() as usize != bh {
        bail!("interiors.png size differs from background.png size");
    }

    tracing::info!("Compute tile statistics");
    let stats = TileStats::new(&background, d, ts);

    tracing::info!("Classify land cover");
    let areal = classify(&stats, d, &config.samples)?;

    tracing::info!("Build terrain");
    let mut out = build(&stats, &areal, d, &config.roads);

    tracing::info!("Place buildings");
    buildings(&mut out, &interiors, d, ts);

    let mut tiles: Vec<u32> = out.iter().map(|n| gids[n]).collect();
    if args.keep_painted {
        let short = gids[&Nature::ShortGrass];
        let mut kept = 0;
        for (tile, previous) in tiles.iter_mut().zip(&existing) {
            if *previous != short {
                *tile = *previous;
                kept += 1;
            }
        }
        tracing::info!("Kept {kept} already painted tiles");
    }

    for nature in Nature::ALL {
        let gid = gids[&nature];
        let count = tiles.iter().filter(|t| **t == gid).count();
        tracing::info!("{:>16}: {count}", nature.name());
    }

    if let Some(preview_path) = &args.preview {
        preview(&stats, &tiles, &gids, d, preview_path)?;
    }

    let csv = tiles
        .chunks(d.w)
        .map(|row| {
            row.iter()
                .map(|t| t.to_string())
                .collect::<Vec<_>>()
                .join(",")
        })
        .collect::<Vec<_>>()
        .join(",\n");
    let mut result = String::with_capacity(tmx.len() + csv.len());
    result.push_str(&tmx[..data_start]);
    result.push('\n');
    result.push_str(&csv);
    result.push('\n');
    result.push_str(&tmx[data_end..]);

    let output = args.output.clone().unwrap_or(world_path);
    tracing::info!("Write {}", output.display());
    std::fs::write(&output, result).context(format!("Write {}", output.display()))?;

    Ok(())
}

fn setup_logging() -> Result<(), anyhow::Error> {
    tracing_subscriber::fmt()
        .with_target(false)
        .with_env_filter(
            EnvFilter::builder()
                .with_default_directive(LevelFilter::INFO.into())
                .from_env()?,
        )
        .init();
    Ok(())
}

/// Gid (firstgid + tile id) of each used nature, from the terrain tileset of world.tmx
fn gids(dir: &Path, tmx: &str) -> Result<rustc_hash::FxHashMap<Nature, u32>, anyhow::Error> {
    let tag = tmx
        .find(r#"source="terrain.tsx""#)
        .and_then(|i| tmx[..i].rfind("<tileset"))
        .context("terrain.tsx tileset not found in world.tmx")?;
    let firstgid: u32 = tmx[tag..]
        .split("firstgid=\"")
        .nth(1)
        .and_then(|s| s.split('"').next())
        .context("terrain.tsx tileset firstgid not found")?
        .parse()
        .context("Parse terrain.tsx tileset firstgid")?;

    let tsx_path = dir.join("terrain.tsx");
    let tileset = tiled::Loader::new()
        .load_tsx_tileset(&tsx_path)
        .context(format!("Load {}", tsx_path.display()))?;
    let mapping = Nature::ALL.iter().map(|n| (*n, n.name())).collect();
    let ids = oc_utils::tileset::extract(mapping, &tileset)
        .map_err(|e| anyhow::anyhow!("Extract natures from {}: {e}", tsx_path.display()))?;

    Ok(ids.into_iter().map(|(n, id)| (n, firstgid + id)).collect())
}

/// Byte range of the terrain layer csv content (between `<data encoding="csv">` and `</data>`)
fn terrain_data_range(tmx: &str) -> Result<(usize, usize), anyhow::Error> {
    let layer = tmx
        .find(r#"name="terrain""#)
        .context("terrain layer not found in world.tmx")?;
    let open = r#"<data encoding="csv">"#;
    let start = tmx[layer..]
        .find(open)
        .context("terrain layer must be csv encoded")?
        + layer
        + open.len();
    let end = tmx[start..]
        .find("</data>")
        .context("terrain layer data end not found")?
        + start;
    Ok((start, end))
}

fn parse_csv(raw: &str) -> Result<Vec<u32>, anyhow::Error> {
    raw.split(',')
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(|v| v.parse::<u32>().context(format!("Parse tile value '{v}'")))
        .collect()
}

/// Color statistics of each tile
struct TileStats {
    /// Mean color, per channel
    rgb: [Vec<f32>; 3],
    /// Color standard deviation inside the tile (mean of channels)
    std: Vec<f32>,
}

impl TileStats {
    fn new(image: &::image::RgbImage, d: Dim, ts: usize) -> Self {
        let mut rgb = [vec![0.; d.len()], vec![0.; d.len()], vec![0.; d.len()]];
        let mut std = vec![0.; d.len()];
        let n = (ts * ts) as f32;

        for ty in 0..d.h {
            for tx in 0..d.w {
                let mut sum = [0f32; 3];
                let mut sum2 = [0f32; 3];
                for py in 0..ts {
                    for px in 0..ts {
                        let p = image.get_pixel((tx * ts + px) as u32, (ty * ts + py) as u32);
                        for c in 0..3 {
                            let v = p.0[c] as f32;
                            sum[c] += v;
                            sum2[c] += v * v;
                        }
                    }
                }
                let i = ty * d.w + tx;
                let mut s = 0.;
                for c in 0..3 {
                    let mean = sum[c] / n;
                    rgb[c][i] = mean;
                    s += (sum2[c] / n - mean * mean).max(0.).sqrt();
                }
                std[i] = s / 3.;
            }
        }

        Self { rgb, std }
    }

    fn value(&self, i: usize) -> f32 {
        self.rgb[0][i].max(self.rgb[1][i]).max(self.rgb[2][i])
    }
}

/// Mean over a (2r+1)x(2r+1) window, with edge replication
fn box_mean(src: &[f32], d: Dim, r: usize) -> Vec<f32> {
    let (pw, ph) = (d.w + 2 * r, d.h + 2 * r);
    let stride = pw + 1;
    let mut ii = vec![0f64; stride * (ph + 1)];
    for py in 0..ph {
        let sy = py.saturating_sub(r).min(d.h - 1);
        let mut row = 0f64;
        for px in 0..pw {
            let sx = px.saturating_sub(r).min(d.w - 1);
            row += src[sy * d.w + sx] as f64;
            ii[(py + 1) * stride + px + 1] = ii[py * stride + px + 1] + row;
        }
    }

    let n = 2 * r + 1;
    let area = (n * n) as f64;
    let mut out = vec![0f32; d.len()];
    for y in 0..d.h {
        for x in 0..d.w {
            let sum =
                ii[(y + n) * stride + x + n] - ii[y * stride + x + n] - ii[(y + n) * stride + x]
                    + ii[y * stride + x];
            out[y * d.w + x] = (sum / area) as f32;
        }
    }
    out
}

fn fraction(mask: &[bool], d: Dim, r: usize) -> Vec<f32> {
    let src: Vec<f32> = mask.iter().map(|m| if *m { 1. } else { 0. }).collect();
    box_mean(&src, d, r)
}

/// Morphological opening with a square of side 2r+1
fn opening(mask: &[bool], d: Dim, r: usize) -> Vec<bool> {
    let eroded: Vec<bool> = fraction(mask, d, r).iter().map(|v| *v > 0.999).collect();
    fraction(&eroded, d, r).iter().map(|v| *v > 0.001).collect()
}

/// Connected components: (label per tile (0 = none), size per label)
fn components(mask: &[bool], d: Dim, conn8: bool) -> (Vec<usize>, Vec<usize>) {
    let mut labels = vec![0usize; d.len()];
    let mut sizes = vec![0usize];
    let mut queue = VecDeque::new();
    let neighbours: &[(isize, isize)] = if conn8 {
        &[
            (-1, 0),
            (1, 0),
            (0, -1),
            (0, 1),
            (-1, -1),
            (-1, 1),
            (1, -1),
            (1, 1),
        ]
    } else {
        &[(-1, 0), (1, 0), (0, -1), (0, 1)]
    };

    for start in 0..d.len() {
        if !mask[start] || labels[start] != 0 {
            continue;
        }
        let label = sizes.len();
        let mut size = 0;
        labels[start] = label;
        queue.push_back(start);
        while let Some(i) = queue.pop_front() {
            size += 1;
            let (x, y) = ((i % d.w) as isize, (i / d.w) as isize);
            for (dx, dy) in neighbours {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= d.w as isize || ny >= d.h as isize {
                    continue;
                }
                let j = ny as usize * d.w + nx as usize;
                if mask[j] && labels[j] == 0 {
                    labels[j] = label;
                    queue.push_back(j);
                }
            }
        }
        sizes.push(size);
    }

    (labels, sizes)
}

/// Keep only tiles of components with size accepted by `keep`
fn filter_components(
    mask: &[bool],
    d: Dim,
    conn8: bool,
    keep: impl Fn(usize) -> bool,
) -> Vec<bool> {
    let (labels, sizes) = components(mask, d, conn8);
    labels.iter().map(|l| *l != 0 && keep(sizes[*l])).collect()
}

/// Land cover class of each tile (FOREST, WHEAT, CROP or MEADOW)
fn classify(stats: &TileStats, d: Dim, samples: &Samples) -> Result<Vec<u8>, anyhow::Error> {
    const R: usize = 5;
    const NF: usize = 5;
    let sm: Vec<Vec<f32>> = (0..3).map(|c| box_mean(&stats.rgb[c], d, R)).collect();
    let sd = box_mean(&stats.std, d, R);
    // Texture: deviation of tiles mean colors inside the window
    let mut tv = vec![0f32; d.len()];
    for (channel, smooth) in stats.rgb.iter().zip(&sm) {
        let sq: Vec<f32> = channel.iter().map(|v| v * v).collect();
        let sm2 = box_mean(&sq, d, R);
        for i in 0..d.len() {
            tv[i] += (sm2[i] - smooth[i] * smooth[i]).max(0.).sqrt() / 3.;
        }
    }
    let feature = |i: usize| -> [f32; NF] {
        [
            sm[0][i] / 255.,
            sm[1][i] / 255.,
            sm[2][i] / 255.,
            sd[i] / 40.,
            tv[i] / 30.,
        ]
    };

    let classes = [
        (FOREST, &samples.forest),
        (WHEAT, &samples.wheat),
        (CROP, &samples.crop),
        (MEADOW, &samples.meadow),
    ];
    let mut per_class: Vec<Vec<[f32; NF]>> = vec![];
    for (class, rects) in classes {
        let features: Vec<[f32; NF]> = rects.iter().flat_map(|r| d.rect(r)).map(&feature).collect();
        if features.is_empty() {
            bail!("No sample (or empty rectangles) for class {class}");
        }
        per_class.push(features);
    }

    // Global normalization
    let all: Vec<&[f32; NF]> = per_class.iter().flatten().collect();
    let (mu, sg) = mean_std(&all);
    let normalize =
        |f: &[f32; NF]| -> [f32; NF] { std::array::from_fn(|k| (f[k] - mu[k]) / sg[k]) };

    // Diagonal gaussian per class
    let models: Vec<([f32; NF], [f32; NF], f32)> = per_class
        .iter()
        .map(|features| {
            let normalized: Vec<[f32; NF]> = features.iter().map(normalize).collect();
            let (m, s) = mean_std(&normalized.iter().collect::<Vec<_>>());
            let s = s.map(|v| v + 0.05);
            let log_det = 2. * s.iter().map(|v| v.ln()).sum::<f32>();
            (m, s, log_det)
        })
        .collect();

    let raw: Vec<u8> = (0..d.len())
        .map(|i| {
            let f = normalize(&feature(i));
            let mut best = (f32::MIN, 0u8);
            for (class, (m, s, log_det)) in models.iter().enumerate() {
                let ll = -(0..NF).map(|k| ((f[k] - m[k]) / s[k]).powi(2)).sum::<f32>() - log_det;
                if ll > best.0 {
                    best = (ll, class as u8);
                }
            }
            best.1
        })
        .collect();

    // Majority filter, then keep only large and solid fields
    let votes: Vec<Vec<f32>> = (0..4u8)
        .map(|k| fraction(&raw.iter().map(|c| *c == k).collect::<Vec<_>>(), d, 4))
        .collect();
    let smooth: Vec<u8> = (0..d.len())
        .map(|i| {
            let mut best = 0u8;
            for k in 1..4u8 {
                if votes[k as usize][i] > votes[best as usize][i] {
                    best = k;
                }
            }
            best
        })
        .collect();
    let solid = |class: u8, r: usize| -> Vec<bool> {
        let mask: Vec<bool> = smooth.iter().map(|c| *c == class).collect();
        let around = fraction(&mask, d, r);
        let mask: Vec<bool> = (0..d.len()).map(|i| mask[i] && around[i] > 0.6).collect();
        opening(&mask, d, 2)
    };
    let wheat = solid(WHEAT, 10);
    let crop = solid(CROP, 8);

    Ok((0..d.len())
        .map(|i| {
            if raw[i] == FOREST {
                FOREST
            } else if wheat[i] {
                WHEAT
            } else if crop[i] {
                CROP
            } else {
                MEADOW
            }
        })
        .collect())
}

fn mean_std<const N: usize>(values: &[&[f32; N]]) -> ([f32; N], [f32; N]) {
    let n = values.len() as f32;
    let mean: [f32; N] = std::array::from_fn(|k| values.iter().map(|v| v[k]).sum::<f32>() / n);
    let std: [f32; N] = std::array::from_fn(|k| {
        (values.iter().map(|v| (v[k] - mean[k]).powi(2)).sum::<f32>() / n).sqrt()
    });
    (mean, std)
}

fn build(stats: &TileStats, areal: &[u8], d: Dim, roads: &Roads) -> Vec<Nature> {
    let mut out: Vec<Nature> = areal
        .iter()
        .map(|c| match *c {
            WHEAT => Nature::HighGrass,
            CROP => Nature::MiddleGrass,
            _ => Nature::ShortGrass,
        })
        .collect();

    // Forest: large woods are Underbrush, small clumps (tree crowns, hedges) LightUnderbrush
    let forest: Vec<bool> = areal.iter().map(|c| *c == FOREST).collect();
    let big_forest = filter_components(&forest, d, false, |s| s >= 3000);
    let small_vegetation: Vec<bool> = (0..d.len()).map(|i| forest[i] && !big_forest[i]).collect();
    for i in 0..d.len() {
        if big_forest[i] {
            out[i] = Nature::Underbrush;
        } else if small_vegetation[i] {
            out[i] = Nature::LightUnderbrush;
        }
    }

    // Paths: low green dominance and bluish (grey/tan) tiles
    let (r, g, b) = (&stats.rgb[0], &stats.rgb[1], &stats.rgb[2]);
    let crop: Vec<bool> = out.iter().map(|n| *n == Nature::MiddleGrass).collect();
    let field: Vec<bool> = out
        .iter()
        .map(|n| matches!(n, Nature::MiddleGrass | Nature::HighGrass))
        .collect();
    let candidate: Vec<bool> = (0..d.len())
        .map(|i| {
            let gr = g[i] - r[i];
            let br = b[i] / r[i].max(1.);
            let min_br = if crop[i] {
                0.68
            } else if field[i] {
                0.66
            } else {
                0.6
            };
            let v = stats.value(i);
            let max_v = if big_forest[i] { 120. } else { f32::MAX };
            gr < 2. && br > min_br && v > 45. && v < max_v
        })
        .collect();
    let density = fraction(&candidate, d, 1);
    let path: Vec<bool> = (0..d.len())
        .map(|i| {
            let min = if crop[i] {
                0.78
            } else if field[i] || big_forest[i] {
                0.67
            } else {
                0.45
            };
            density[i] >= min
        })
        .collect();
    let path = filter_components(&path, d, true, |s| s >= 25);

    // Paved roads are grey (green ~ red), others are dirt
    let grey: Vec<bool> = (0..d.len()).map(|i| g[i] - r[i] > -6.).collect();
    let grey = fraction(&grey, d, 1);
    let mut road: Vec<bool> = (0..d.len())
        .map(|i| path[i] && grey[i] > 0.5 && !big_forest[i])
        .collect();
    for rect in &roads.paved {
        for i in d.rect(rect) {
            road[i] = path[i];
        }
    }
    for rect in &roads.no_paved {
        for i in d.rect(rect) {
            road[i] = false;
        }
    }
    let road = filter_components(&road, d, true, |s| s >= roads.min_size);
    // Remove spurs: road tiles with almost no road neighbour
    let around = fraction(&road, d, 1);
    let road: Vec<bool> = (0..d.len())
        .map(|i| road[i] && around[i] * 9. > 3.5)
        .collect();

    for i in 0..d.len() {
        if road[i] {
            out[i] = Nature::Concrete;
        } else if path[i] {
            out[i] = Nature::Dirt;
        }
    }

    // Small wheat/crop leftovers along paths
    let high: Vec<bool> = out.iter().map(|n| *n == Nature::HighGrass).collect();
    let small_high = filter_components(&high, d, false, |s| s < 800);
    let middle: Vec<bool> = out.iter().map(|n| *n == Nature::MiddleGrass).collect();
    let small_middle = filter_components(&middle, d, false, |s| s < 400);
    for i in 0..d.len() {
        if small_high[i] {
            out[i] = Nature::Dirt;
        } else if small_middle[i] {
            out[i] = Nature::ShortGrass;
        }
    }

    // Trunks: scattered in woods, one at the center of each tree crown
    let mut rng = SplitMix64(42);
    for i in 0..d.len() {
        if big_forest[i] && !path[i] && rng.next_f32() < 0.04 {
            out[i] = Nature::Trunk;
        }
    }
    let crowns: Vec<bool> = (0..d.len())
        .map(|i| small_vegetation[i] && !path[i])
        .collect();
    let (labels, sizes) = components(&crowns, d, false);
    let mut tiles: Vec<Vec<usize>> = vec![vec![]; sizes.len()];
    for (i, label) in labels.iter().enumerate() {
        if *label != 0 {
            tiles[*label].push(i);
        }
    }
    for crown in tiles.iter().filter(|t| t.len() >= 6 && t.len() < 400) {
        let n = crown.len() as f32;
        let cx = crown.iter().map(|i| (i % d.w) as f32).sum::<f32>() / n;
        let cy = crown.iter().map(|i| (i / d.w) as f32).sum::<f32>() / n;
        if let Some(center) = crown.iter().min_by(|a, b| {
            let da = ((**a % d.w) as f32 - cx).powi(2) + ((**a / d.w) as f32 - cy).powi(2);
            let db = ((**b % d.w) as f32 - cx).powi(2) + ((**b / d.w) as f32 - cy).powi(2);
            da.total_cmp(&db)
        }) {
            out[*center] = Nature::Trunk;
        }
    }

    out
}

/// Buildings from interiors.png: walls on footprint border (with doors), concrete floor.
/// Grey interiors are concrete buildings.
fn buildings(out: &mut [Nature], interiors: &::image::RgbaImage, d: Dim, ts: usize) {
    let n = (ts * ts) as f32;
    let mut coverage = vec![0f32; d.len()];
    let mut grey = vec![0f32; d.len()];
    for (x, y, p) in interiors.enumerate_pixels() {
        let [r, _, b, a] = p.0;
        if a == 0 {
            continue;
        }
        let i = (y as usize / ts) * d.w + x as usize / ts;
        coverage[i] += 1. / n;
        if (r as i16 - b as i16).abs() < 20 {
            grey[i] += 1. / n;
        }
    }

    let footprint: Vec<bool> = coverage.iter().map(|c| *c >= 0.5).collect();
    let (labels, sizes) = components(&footprint, d, false);
    let mut tiles: Vec<Vec<usize>> = vec![vec![]; sizes.len()];
    for (i, label) in labels.iter().enumerate() {
        if *label != 0 {
            tiles[*label].push(i);
        }
    }

    for building in tiles.iter().filter(|t| !t.is_empty()) {
        let concrete = building.iter().map(|i| grey[*i]).sum::<f32>() / building.len() as f32 > 0.5;
        let wall = if concrete {
            Nature::ConcreteWall
        } else {
            Nature::BrickWall
        };
        let inside = |x: isize, y: isize| {
            x >= 0
                && y >= 0
                && (x as usize) < d.w
                && (y as usize) < d.h
                && footprint[y as usize * d.w + x as usize]
        };
        let mut edges = vec![];
        for i in building {
            let (x, y) = ((i % d.w) as isize, (i / d.w) as isize);
            let edge =
                !(inside(x - 1, y) && inside(x + 1, y) && inside(x, y - 1) && inside(x, y + 1));
            out[*i] = if edge { wall } else { Nature::Concrete };
            if edge {
                edges.push(*i);
            }
        }

        // Doors: two tiles in the middle of each long side (minor axis extremities)
        let points: Vec<(f32, f32)> = building
            .iter()
            .map(|i| ((i % d.w) as f32, (i / d.w) as f32))
            .collect();
        let count = points.len() as f32;
        let cx = points.iter().map(|p| p.0).sum::<f32>() / count;
        let cy = points.iter().map(|p| p.1).sum::<f32>() / count;
        let (mut sxx, mut syy, mut sxy) = (0f32, 0f32, 0f32);
        for (x, y) in &points {
            sxx += (x - cx) * (x - cx);
            syy += (y - cy) * (y - cy);
            sxy += (x - cx) * (y - cy);
        }
        let minor = if sxy.abs() < 1e-6 {
            if sxx < syy { (1., 0.) } else { (0., 1.) }
        } else {
            let half = (sxx + syy) / 2.;
            let lambda = half - (((sxx - syy) / 2.).powi(2) + sxy * sxy).sqrt();
            let (vx, vy) = (sxy, lambda - sxx);
            let norm = (vx * vx + vy * vy).sqrt();
            (vx / norm, vy / norm)
        };
        let extent = points
            .iter()
            .map(|(x, y)| ((x - cx) * minor.0 + (y - cy) * minor.1).abs())
            .fold(0f32, f32::max);
        for sign in [1f32, -1.] {
            let (tx, ty) = (cx + sign * minor.0 * extent, cy + sign * minor.1 * extent);
            let mut nearest = edges.clone();
            nearest.sort_by(|a, b| {
                let da = ((a % d.w) as f32 - tx).powi(2) + ((a / d.w) as f32 - ty).powi(2);
                let db = ((b % d.w) as f32 - tx).powi(2) + ((b / d.w) as f32 - ty).powi(2);
                da.total_cmp(&db)
            });
            for door in nearest.iter().take(2) {
                out[*door] = Nature::Concrete;
            }
        }
    }
}

fn preview(
    stats: &TileStats,
    tiles: &[u32],
    gids: &rustc_hash::FxHashMap<Nature, u32>,
    d: Dim,
    path: &Path,
) -> Result<(), anyhow::Error> {
    let mut image = ::image::RgbImage::new((d.w * 2) as u32, d.h as u32);
    for y in 0..d.h {
        for x in 0..d.w {
            let i = y * d.w + x;
            let background = [0, 1, 2].map(|c| stats.rgb[c][i] as u8);
            image.put_pixel(x as u32, y as u32, ::image::Rgb(background));
            let color = Nature::ALL
                .iter()
                .find(|n| gids[n] == tiles[i])
                .map(|n| n.preview_color())
                .unwrap_or([255, 0, 255]);
            image.put_pixel((d.w + x) as u32, y as u32, ::image::Rgb(color));
        }
    }
    image
        .save(path)
        .context(format!("Save preview {}", path.display()))?;
    tracing::info!("Preview written in {}", path.display());
    Ok(())
}

/// Small deterministic random generator (stable results between runs)
struct SplitMix64(u64);

impl SplitMix64 {
    fn next_f32(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 40) as f32 / (1u64 << 24) as f32
    }
}
