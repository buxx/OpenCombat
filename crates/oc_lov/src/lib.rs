use line_drawing::Bresenham3d;
use oc_geo::tile::TileXy;
use oc_mod::nature::Nature;
use oc_root::{
    WorldConfig,
    geo::WorldVec3,
    opacity::{CumulatedOpacity, FireOpacity, Opacity},
    physics::Meters,
};
use oc_utils::d2::Xy;
use oc_utils::percent::Percent;

/// Obstacles ignored near the ends of a path. Distances are horizontal, measured from the pixel
/// where a tile is entered.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Exclusion {
    /// Every step is ignored on tiles entered within this distance (inclusive) from the start
    pub near_start: Meters,
    /// [`Step::collision_ignorable`] steps are ignored on tiles entered within this distance
    /// (exclusive) from the start, like physics does with projectiles (see
    /// [`oc_root::WorldConfig::ignore_firsts_physics_pixels`])
    pub near_start_ignorable: Meters,
    /// Every step is ignored on tiles entered within this distance (exclusive) before the end
    pub near_end: Meters,
}

impl Exclusion {
    /// Line of view rules: obstacles the watcher stands against are ignored
    pub fn sight(w: &WorldConfig) -> Self {
        Self {
            near_start: w.ignore_firsts_lov(),
            ..Default::default()
        }
    }

    /// Line of fire rules
    pub fn fire(w: &WorldConfig, target_embarked: bool) -> Self {
        Self {
            near_start: w.ignore_firsts_lov(),
            near_start_ignorable: Meters::from_pixels(w.ignore_firsts_physics_pixels() as f32, w),
            near_end: match target_embarked {
                true => w.ignore_lasts_fire_opacity(),
                false => Meters(0.),
            },
        }
    }
}

impl Exclusion {
    fn pixels(&self, w: &WorldConfig) -> PixelExclusion {
        PixelExclusion {
            near_start: self.near_start.pixels(w),
            near_start_ignorable: self.near_start_ignorable.pixels(w),
            near_end: self.near_end.pixels(w),
        }
    }
}

struct PixelExclusion {
    near_start: f32,
    near_start_ignorable: f32,
    near_end: f32,
}

impl PixelExclusion {
    /// Every step of the tile entered at `pixel` is ignored
    fn ignores_tile(&self, pixel: WorldVec3, start: WorldVec3, end: WorldVec3) -> bool {
        let pixel = pixel.to_vec2();
        (self.near_start > 0. && pixel.distance(start.to_vec2()) <= self.near_start)
            || pixel.distance(end.to_vec2()) < self.near_end
    }
}

/// Steps at given tile and z (pixels) are pushed by `at` callback into given buffer (reused across
/// tiles, so no allocation per tile)
#[derive(Debug)]
pub struct PathBuilder<'a, F>
where
    F: Fn(Xy, f32, &mut Vec<Step>),
{
    w: &'a WorldConfig,
    at: F,
    exclusion: Exclusion,
    /// Hiding and crawling bonuses apply even when watcher is closer than
    /// [`oc_root::WorldConfig::hide_opacity_bonus_ends`] (like a watcher in a vehicle)
    bonus_near_watcher: bool,
}

impl<'a, F> PathBuilder<'a, F>
where
    F: Fn(Xy, f32, &mut Vec<Step>),
{
    /// Path builder ignoring nothing (see [`Self::sight`] and [`Self::fire`])
    pub fn new(w: &'a WorldConfig, at: F) -> Self {
        Self {
            w,
            at,
            exclusion: Exclusion::default(),
            bonus_near_watcher: false,
        }
    }

    /// Path builder for line of view (see [`Exclusion::sight`])
    pub fn sight(w: &'a WorldConfig, at: F) -> Self {
        Self::new(w, at).with_exclusion(Exclusion::sight(w))
    }

    /// Path builder for line of fire (see [`Exclusion::fire`])
    pub fn fire(w: &'a WorldConfig, at: F, target_embarked: bool) -> Self {
        Self::new(w, at).with_exclusion(Exclusion::fire(w, target_embarked))
    }

    pub fn with_exclusion(mut self, exclusion: Exclusion) -> Self {
        self.exclusion = exclusion;
        self
    }

    pub fn with_bonus_near_watcher(mut self, value: bool) -> Self {
        self.bonus_near_watcher = value;
        self
    }

    pub fn build(&self, start: WorldVec3, end: WorldVec3, modifier: Modifier) -> Path {
        tracing::trace!(name="lov-path-build", start=?start, end=?end, exclusion=?self.exclusion, modifier=?modifier);
        let mut sections = Sections::new(start);
        let mut buffer: Vec<Step> = Vec::with_capacity(4);

        self.traverse(start, end, modifier, &mut sections, &mut buffer);
        if start != end {
            self.modify(start, end, modifier, &mut sections.opacity, &mut buffer);
            sections.end_section(end);
        }

        sections.into_path()
    }

    /// Cumulate opacity of tiles entered by the pixel line from `start` to `end`, until the path
    /// is opaque, leaves the world, or reaches the last tile when `modifier` handles it
    fn traverse(
        &self,
        start: WorldVec3,
        end: WorldVec3,
        modifier: Modifier,
        sections: &mut Sections,
        buffer: &mut Vec<Step>,
    ) {
        let exclusion = self.exclusion.pixels(self.w);
        let start_pixel = ceil_pixel(start);
        let end_pixel = ceil_pixel(end);
        let stop_xy = match modifier.ignores_end_opacity() {
            true => self.tile_at(pixel_vec(end_pixel)),
            false => None,
        };
        // Pixels outside of the world end the path (see loop), so the placeholder is never read
        // when start is out of the world
        let mut current = self.tile_at(start).unwrap_or(Xy(0, 0));

        tracing::trace!(name="lov-path-build-bresenham3d", start_=?start_pixel, end_=?end_pixel);
        for pixel in Bresenham3d::new(start_pixel, end_pixel).map(pixel_vec) {
            // Out of world pixel (negative or beyond last tile): nothing to traverse anymore
            let Some(xy) = self.tile_at(pixel) else {
                tracing::trace!(name="lov-path-build-bresenham3d-outside", pixel=?pixel);
                break;
            };
            tracing::trace!(name="lov-path-build-bresenham3d-pixel", pixel=?pixel, xy=?xy);

            // Do not compute opacity for last tile, modifier will do it
            if Some(xy) == stop_xy {
                tracing::trace!(name="lov-path-build-bresenham3d-ignore-end-opacity", xy=?xy);
                break;
            }
            if xy == current {
                continue;
            }
            let previous = std::mem::replace(&mut current, xy);

            if exclusion.ignores_tile(pixel, start, end) {
                tracing::trace!(name="lov-path-build-bresenham3d-ignore", pixel=?pixel, xy=?xy);
                continue;
            }

            let skip_ignorable = pixel.near_origin(start, exclusion.near_start_ignorable);
            let entered = self.entered_opacity(xy, previous, pixel.z, skip_ignorable, buffer);
            sections.cumulate(pixel, entered);
            if sections.is_opaque() {
                tracing::trace!(name="lov-path-build-bresenham3d-break", pixel=?pixel, xy=?xy);
                break;
            }
        }
    }

    /// Tile containing `pixel`, if in the world
    fn tile_at(&self, pixel: WorldVec3) -> Option<Xy> {
        TileXy::try_from_pixels(pixel.to_vec2(), self.w).map(|tile| tile.0)
    }

    /// Steps of tile `xy` seen at `z` pixels, pushed into `buffer`
    fn steps_at<'b>(&self, xy: Xy, z: f32, buffer: &'b mut Vec<Step>) -> &'b [Step] {
        buffer.clear();
        (self.at)(xy, z, buffer);
        buffer
    }

    /// Opacity of tile `xy`, without [`Step::collision_ignorable`] steps when `skip_ignorable`
    fn tile_opacity(&self, xy: Xy, z: f32, skip_ignorable: bool, buffer: &mut Vec<Step>) -> f32 {
        self.steps_at(xy, z, buffer)
            .iter()
            .filter(|step| !(skip_ignorable && step.collision_ignorable))
            .map(|step| step.opacity.0)
            .sum()
    }

    /// Opacity of tile `xy` entered from `previous`. A diagonal pixel step also crosses one of
    /// the two tiles sharing their corner: the least opaque of them counts.
    fn entered_opacity(
        &self,
        xy: Xy,
        previous: Xy,
        z: f32,
        skip_ignorable: bool,
        buffer: &mut Vec<Step>,
    ) -> f32 {
        let entered = self.tile_opacity(xy, z, skip_ignorable, buffer);
        let Some([a, b]) = xy.diagonal_corners(previous) else {
            return entered;
        };

        // `entered.max(a.min(b))` is `entered` when `a <= entered`: skip `b` lookup
        let a = self.tile_opacity(a, z, skip_ignorable, buffer);
        if a <= entered {
            return entered;
        }
        let corner = a.min(self.tile_opacity(b, z, skip_ignorable, buffer));
        tracing::trace!(name="lov-path-build-bresenham3d-corner", xy=?xy, previous=?previous, corner=corner);
        entered.max(corner)
    }

    /// Apply some bonus according to "end" tiles
    fn modify(
        &self,
        start: WorldVec3,
        end: WorldVec3,
        modifier: Modifier,
        opacity: &mut CumulatedOpacity,
        buffer: &mut Vec<Step>,
    ) {
        // No bonus can apply: skip the end area scan
        if !modifier.takes_end_bonus() {
            return;
        }
        let distance = Meters::from_pixels(start.distance(end), self.w).0;
        // Bonus is not applicable when watcher is too close (except for some watchers)
        if !self.bonus_near_watcher && distance < self.w.hide_opacity_bonus_ends().0 {
            return;
        }

        let Some(TileXy(end_tile)) = TileXy::try_from_pixels(end.to_vec2(), self.w) else {
            return;
        };
        let radius = self.w.tiles_radius_opacity_picking() as i64;

        let mut best_crawling_bonus: f32 = 0.0;
        let mut best_hiding_bonus: f32 = 0.0;
        let mut best_opacity: f32 = 0.0;

        // Search for best bonuses in "end" area
        for dx in -radius..=radius {
            for dy in -radius..=radius {
                let nx = end_tile.0 as i64 + dx;
                let ny = end_tile.1 as i64 + dy;
                if nx < 0 || ny < 0 {
                    continue;
                }
                let neighbor = TileXy(Xy(nx as u64, ny as u64)).clamped(self.w).0;
                buffer.clear();
                (self.at)(neighbor, end.z, buffer);
                for step in buffer.iter() {
                    best_crawling_bonus = best_crawling_bonus.max(step.crawling_opacity_bonus);
                    best_hiding_bonus = best_hiding_bonus.max(step.hiding_opacity_bonus);
                    best_opacity = best_opacity.max(step.opacity.0);
                }
            }
        }

        let bonus = match modifier {
            Modifier::Hiding => best_hiding_bonus,
            Modifier::Crawling => best_crawling_bonus,
            Modifier::Point | Modifier::LikeStanding => return,
        };

        if bonus > 0.0 {
            // Bonus is applied + bonus per meters
            let bonus = bonus + distance * bonus * self.w.hide_opacity_bonus_meter_factor();
            opacity.0 = (opacity.0 + bonus + best_opacity).min(1.0);
        }
    }
}

/// Ceil pixel coordinates to prevent > 0 been cast to 0
fn ceil_pixel(position: WorldVec3) -> (isize, isize, isize) {
    (
        position.x.ceil() as isize,
        position.y.ceil() as isize,
        position.z.ceil() as isize,
    )
}

fn pixel_vec((x, y, z): (isize, isize, isize)) -> WorldVec3 {
    [x as f32, y as f32, z as f32].into()
}

/// Path sections being built: a section ends each time the cumulated opacity changes
struct Sections {
    sections: Vec<Section>,
    /// Start of the current section
    last: WorldVec3,
    opacity: CumulatedOpacity,
}

impl Sections {
    fn new(start: WorldVec3) -> Self {
        Self {
            sections: vec![],
            last: start,
            opacity: CumulatedOpacity(0.),
        }
    }

    /// Add `entered` opacity at `pixel` (bounded to 1), ending the current section if it changes
    fn cumulate(&mut self, pixel: WorldVec3, entered: f32) {
        let opacity = self.opacity.0 + entered;
        if opacity == self.opacity.0 {
            return;
        }
        self.end_section(pixel);
        self.opacity.0 = opacity.min(1.0);
    }

    fn is_opaque(&self) -> bool {
        self.opacity.0 >= 1.0
    }

    fn end_section(&mut self, stop: WorldVec3) {
        let section = Section {
            start: self.last,
            stop,
            opacity: self.opacity,
        };
        tracing::trace!(name="lov-path-build-bresenham3d-section", section=?section);
        self.sections.push(section);
        self.last = stop;
    }

    fn into_path(self) -> Path {
        Path {
            sections: self.sections,
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Path {
    pub sections: Vec<Section>,
}

impl Path {
    /// Opacity of this path used as a line of fire (see [`FireOpacity`])
    pub fn fire_opacity(&self, w: &WorldConfig) -> FireOpacity {
        FireOpacity::from_sections(self.sections.iter().map(|s| {
            let length = Meters::from_pixels(s.start.distance(s.stop), w);
            (length, s.opacity)
        }))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub start: WorldVec3,
    pub stop: WorldVec3,
    pub opacity: CumulatedOpacity,
}

impl From<(WorldVec3, WorldVec3, CumulatedOpacity)> for Section {
    fn from(value: (WorldVec3, WorldVec3, CumulatedOpacity)) -> Self {
        Section {
            start: value.0,
            stop: value.1,
            opacity: value.2,
        }
    }
}

#[derive(Debug)]
pub struct Step {
    /// Used to compute new opacity
    pub opacity: Opacity,
    /// Tile nature's crawling opacity bonus
    pub crawling_opacity_bonus: f32,
    /// Tile nature's hiding opacity bonus
    pub hiding_opacity_bonus: f32,
    /// Ignored near path start when [`Exclusion::near_start_ignorable`] (like tiles nature,
    /// which projectiles physics ignore near their origin)
    pub collision_ignorable: bool,
}

impl Step {
    pub fn from_nature(w: &WorldConfig, nature: &Nature, relative_z: f32) -> Self {
        let opacity = nature.opacity(w, relative_z);
        Self {
            opacity,
            crawling_opacity_bonus: nature.crawling_opacity_bonus,
            hiding_opacity_bonus: nature.hiding_opacity_bonus,
            collision_ignorable: true,
        }
    }
}

/// Push steps of a tile of given `nature` (its ground at `tile_z` pixels) seen at `z` pixels, and
/// its `smoke` (if any)
pub fn tile_steps(
    w: &WorldConfig,
    nature: &Nature,
    tile_z: f32,
    z: f32,
    smoke: Percent,
    out: &mut impl Extend<Step>,
) {
    out.extend([Step::from_nature(w, nature, z - tile_z)]);
    if !smoke.is_zero() {
        out.extend([Step::from_smoke(smoke)]);
    }
}

impl Step {
    pub fn opaque() -> Self {
        Self {
            opacity: Opacity(1.0),
            crawling_opacity_bonus: 0.0,
            hiding_opacity_bonus: 0.0,
            collision_ignorable: false,
        }
    }

    pub fn from_smoke(opacity: Percent) -> Self {
        Self {
            opacity: Opacity(opacity.ratio()),
            crawling_opacity_bonus: 0.0,
            hiding_opacity_bonus: 0.0,
            collision_ignorable: false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Modifier {
    /// Target is a point: every tile up to it counts
    Point,
    /// Target not hided by its tile (last tile opacity is ignored)
    LikeStanding,
    /// Hiding target: best hiding bonus and best opacity around the target are added
    Hiding,
    /// Crawling target: best crawling bonus and best opacity around the target are added
    Crawling,
}

impl Modifier {
    /// Last tile opacity is left out of the traversed path
    fn ignores_end_opacity(self) -> bool {
        matches!(self, Self::LikeStanding)
    }

    /// A bonus picked around the target can be added
    fn takes_end_bonus(self) -> bool {
        matches!(self, Self::Hiding | Self::Crawling)
    }
}

/// Adapt a closure returning steps to [`PathBuilder`] callback
#[cfg(test)]
fn steps(at: impl Fn(Xy, f32) -> Vec<Step>) -> impl Fn(Xy, f32, &mut Vec<Step>) {
    move |xy, z, out| out.extend(at(xy, z))
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn test_short_path() {
        // Given
        let w = WorldConfig::new(3, 1).with_geo_pixels_per_tile(5);
        let start = [0., 0., 0.];
        let end = [14., 0., 0.];
        let at = |_, _| {
            vec![Step {
                opacity: Opacity(0.1),
                // solid: false,
                crawling_opacity_bonus: 0.0,
                hiding_opacity_bonus: 0.0,
                collision_ignorable: false,
            }]
        };

        // When
        let path =
            PathBuilder::new(&w, steps(&at)).build(start.into(), end.into(), Modifier::Point);

        // Then
        assert_eq!(
            path,
            Path {
                sections: vec![
                    Section {
                        start: [0., 0., 0.].into(),
                        stop: [5., 0., 0.].into(),
                        opacity: CumulatedOpacity(0.),
                    },
                    Section {
                        start: [5., 0., 0.].into(),
                        stop: [10., 0., 0.].into(),
                        opacity: CumulatedOpacity(0.1),
                    },
                    Section {
                        start: [10., 0., 0.].into(),
                        stop: [14., 0., 0.].into(),
                        opacity: CumulatedOpacity(0.2),
                    }
                ]
            }
        )
    }

    #[test]
    fn test_path_with_space() {
        // Given
        let w = WorldConfig::new(6, 1).with_geo_pixels_per_tile(5);
        let start = [0., 0., 0.];
        let end = [29., 0., 0.];
        let at = |xy, _| match xy {
            Xy(1, 0) | Xy(4, 0) => vec![Step {
                opacity: Opacity(0.1),
                // solid: false,
                crawling_opacity_bonus: 0.0,
                hiding_opacity_bonus: 0.0,
                collision_ignorable: false,
            }],
            _ => vec![Step {
                opacity: Opacity(0.0),
                // solid: false,
                crawling_opacity_bonus: 0.0,
                hiding_opacity_bonus: 0.0,
                collision_ignorable: false,
            }],
        };

        // When
        let path =
            PathBuilder::new(&w, steps(&at)).build(start.into(), end.into(), Modifier::Point);

        // Then
        assert_eq!(
            path,
            Path {
                sections: vec![
                    Section {
                        start: [0., 0., 0.].into(),
                        stop: [5., 0., 0.].into(),
                        opacity: CumulatedOpacity(0.),
                    },
                    Section {
                        start: [5., 0., 0.].into(),
                        stop: [20., 0., 0.].into(),
                        opacity: CumulatedOpacity(0.1),
                    },
                    Section {
                        start: [20., 0., 0.].into(),
                        stop: [29., 0., 0.].into(),
                        opacity: CumulatedOpacity(0.2),
                    },
                ]
            }
        )
    }

    #[test]
    fn test_opaque_path() {
        // Given
        let w = WorldConfig::new(3, 1).with_geo_pixels_per_tile(5);
        let start = [0., 0., 0.];
        let end = [14., 0., 0.];
        let at = |_, _| {
            vec![Step {
                opacity: Opacity(0.6),
                // solid: false,
                crawling_opacity_bonus: 0.0,
                hiding_opacity_bonus: 0.0,
                collision_ignorable: false,
            }]
        };

        // When
        let path =
            PathBuilder::new(&w, steps(&at)).build(start.into(), end.into(), Modifier::Point);

        // Then
        assert_eq!(
            path,
            Path {
                sections: vec![
                    Section {
                        start: [0., 0., 0.].into(),
                        stop: [5., 0., 0.].into(),
                        opacity: CumulatedOpacity(0.),
                    },
                    Section {
                        start: [5., 0., 0.].into(),
                        stop: [10., 0., 0.].into(),
                        opacity: CumulatedOpacity(0.6),
                    },
                    Section {
                        start: [10., 0., 0.].into(),
                        stop: [14., 0., 0.].into(),
                        opacity: CumulatedOpacity(1.0),
                    }
                ]
            }
        )
    }

    #[test]
    fn test_opaque_path_but_ignore() {
        // Given
        let w = WorldConfig::new(3, 1).with_geo_pixels_per_tile(5);
        let start = [0., 0., 0.];
        let end = [14., 0., 0.];
        let at = |_, _| {
            vec![Step {
                opacity: Opacity(0.6),
                // solid: false,
                crawling_opacity_bonus: 0.0,
                hiding_opacity_bonus: 0.0,
                collision_ignorable: false,
            }]
        };

        // When
        let path = PathBuilder::new(&w, steps(&at))
            .with_exclusion(Exclusion {
                near_start: Meters(999.),
                ..Default::default()
            })
            .build(start.into(), end.into(), Modifier::Point);

        // Then
        assert_eq!(
            path,
            Path {
                sections: vec![Section {
                    start: WorldVec3 {
                        x: 0.0,
                        y: 0.0,
                        z: 0.0
                    },
                    stop: WorldVec3 {
                        x: 14.0,
                        y: 0.0,
                        z: 0.0
                    },
                    opacity: CumulatedOpacity(0.0),
                }]
            }
        )
    }

    #[test]
    fn test_hiding_bonus_applied_beyond_ends_distance() {
        // Given
        let w = WorldConfig::new(25, 1).with_geo_pixels_per_tile(5);
        let start = [0., 0., 0.];
        let end = [100., 0., 0.]; // 20 meters away (5 pixels per meter)
        let at = |_, _| {
            vec![Step {
                opacity: Opacity(0.0),
                crawling_opacity_bonus: 0.0,
                hiding_opacity_bonus: 0.2,
                collision_ignorable: false,
            }]
        };

        // When
        let path =
            PathBuilder::new(&w, steps(&at)).build(start.into(), end.into(), Modifier::Hiding);

        // Then
        // 0.2 + (20 * 0.2 * 0.005) = 0.22
        assert_eq!(
            path,
            Path {
                sections: vec![Section {
                    start: [0., 0., 0.].into(),
                    stop: [100., 0., 0.].into(),
                    opacity: CumulatedOpacity(0.22),
                }]
            }
        )
    }

    #[test]
    fn test_hiding_bonus_not_applied_below_ends_distance() {
        // Given
        let w = WorldConfig::new(15, 1).with_geo_pixels_per_tile(5);
        let start = [0., 0., 0.];
        let end = [40., 0., 0.]; // 8 meters away, below default hide_opacity_bonus_ends (10 meters)
        let at = |_, _| {
            vec![Step {
                opacity: Opacity(0.0),
                crawling_opacity_bonus: 0.0,
                hiding_opacity_bonus: 0.2,
                collision_ignorable: false,
            }]
        };

        // When (target is hiding)
        let path =
            PathBuilder::new(&w, steps(&at)).build(start.into(), end.into(), Modifier::Hiding);

        // Then
        // Too close, no bonus applied
        assert_eq!(
            path,
            Path {
                sections: vec![Section {
                    start: [0., 0., 0.].into(),
                    stop: [40., 0., 0.].into(),
                    opacity: CumulatedOpacity(0.0),
                }]
            }
        )
    }

    #[test]
    fn test_hiding_bonus_applied_below_ends_distance_when_bonus_near_watcher() {
        // Given
        let w = WorldConfig::new(15, 1).with_geo_pixels_per_tile(5);
        let start = [0., 0., 0.];
        let end = [40., 0., 0.]; // 8 meters away, below default hide_opacity_bonus_ends (10 meters)
        let at = |_, _| {
            vec![Step {
                opacity: Opacity(0.0),
                crawling_opacity_bonus: 0.0,
                hiding_opacity_bonus: 0.2,
                collision_ignorable: false,
            }]
        };

        // When (target is hiding, watcher is in a vehicle)
        let path = PathBuilder::new(&w, steps(&at))
            .with_bonus_near_watcher(true)
            .build(start.into(), end.into(), Modifier::Hiding);

        // Then
        // 0.2 + (8 * 0.2 * 0.005) = 0.208
        let opacity = path.sections.last().expect("A section").opacity.0;
        assert!((opacity - 0.208).abs() < 1e-5, "{opacity}");
    }

    #[test]
    fn test_crawling_bonus_picked_from_neighbor_tile_within_radius() {
        // Given
        let w = WorldConfig::new(30, 1)
            .with_geo_pixels_per_tile(5)
            .with_tiles_radius_opacity_picking(1);
        let start = [0., 0., 0.];
        let end = [100., 0., 0.]; // ends on tile Xy(20, 0), 20 meters away
        let at = |xy: Xy, _| match xy {
            Xy(21, 0) => vec![Step {
                opacity: Opacity(0.0),
                crawling_opacity_bonus: 0.3,
                hiding_opacity_bonus: 0.0,
                collision_ignorable: false,
            }],
            _ => vec![Step {
                opacity: Opacity(0.0),
                crawling_opacity_bonus: 0.0,
                hiding_opacity_bonus: 0.0,
                collision_ignorable: false,
            }],
        };

        // When
        let path =
            PathBuilder::new(&w, steps(&at)).build(start.into(), end.into(), Modifier::Crawling);

        // Then
        // 0.3 + (20 * 0.3 * 0.005) = 0.33
        assert_eq!(
            path,
            Path {
                sections: vec![Section {
                    start: [0., 0., 0.].into(),
                    stop: [100., 0., 0.].into(),
                    opacity: CumulatedOpacity(0.33),
                }]
            }
        )
    }

    #[test]
    fn test_none_modifier_same_path() {
        // Given: 10x10 world, one opaque tile on the ray
        let w = WorldConfig::new(10, 10).with_geo_pixels_per_tile(5);
        let calls = std::cell::Cell::new(0usize);
        let at = |xy: Xy, _| {
            calls.set(calls.get() + 1);
            let opacity = if xy == Xy(5, 2) { 1.0 } else { 0.0 };
            vec![Step {
                opacity: Opacity(opacity),
                crawling_opacity_bonus: 0.0,
                hiding_opacity_bonus: 0.0,
                collision_ignorable: false,
            }]
        };

        // When: straight ray from tile (0, 2) to tile (7, 2)
        let path = PathBuilder::new(&w, steps(&at)).build(
            [1., 11., 0.].into(),
            [36., 11., 0.].into(),
            Modifier::Point,
        );

        // Then
        assert_eq!(
            path,
            Path {
                sections: vec![
                    Section {
                        start: [1., 11., 0.].into(),
                        stop: [25., 11., 0.].into(),
                        opacity: CumulatedOpacity(0.),
                    },
                    Section {
                        start: [25., 11., 0.].into(),
                        stop: [36., 11., 0.].into(),
                        opacity: CumulatedOpacity(1.),
                    },
                ]
            }
        );
        // Only tiles (1, 2) to (5, 2) were entered, no end area scan
        assert_eq!(calls.get(), 5);
    }

    #[test]
    fn test_hiding_too_close_no_bonus() {
        // Given: watcher 1 meter away from target
        let w = WorldConfig::new(10, 1).with_geo_pixels_per_tile(5);
        let at = |_, _| {
            vec![Step {
                opacity: Opacity(0.1),
                crawling_opacity_bonus: 0.0,
                hiding_opacity_bonus: 0.3,
                collision_ignorable: false,
            }]
        };
        let (start, end) = ([2., 0., 0.].into(), [7., 0., 0.].into());

        // When
        let hiding = PathBuilder::new(&w, steps(&at)).build(start, end, Modifier::Hiding);
        let none = PathBuilder::new(&w, steps(&at)).build(start, end, Modifier::Point);

        // Then
        assert_eq!(hiding, none);
    }

    fn opaque_at(opaque: &[Xy]) -> impl Fn(Xy, f32) -> Vec<Step> + '_ {
        move |xy, _| {
            let opacity = if opaque.contains(&xy) { 1.0 } else { 0.0 };
            vec![Step {
                opacity: Opacity(opacity),
                crawling_opacity_bonus: 0.0,
                hiding_opacity_bonus: 0.0,
                collision_ignorable: false,
            }]
        }
    }

    fn near_start(meters: f32) -> Exclusion {
        Exclusion {
            near_start: Meters(meters),
            ..Default::default()
        }
    }

    fn near_end(meters: f32) -> Exclusion {
        Exclusion {
            near_end: Meters(meters),
            ..Default::default()
        }
    }

    #[test]
    fn test_exclusion_near_start_diagonal_equals_straight() {
        // Given: 1 meter tiles, an opaque tile entered ~1.4 meters (straight) and ~1.98 meters
        // (diagonal) from start
        let w = WorldConfig::new(10, 10).with_geo_pixels_per_tile(5);
        let opaque = [Xy(2, 0), Xy(2, 2)];
        let start: WorldVec3 = [3., 3., 0.].into();
        let straight: WorldVec3 = [48., 3., 0.].into();
        let diagonal: WorldVec3 = [48., 48., 0.].into();
        let builder =
            PathBuilder::new(&w, steps(opaque_at(&opaque))).with_exclusion(near_start(2.));
        let opacity = |end| {
            let path = builder.build(start, end, Modifier::Point);
            path.sections.last().unwrap().opacity.0
        };

        // When / Then
        assert_eq!(opacity(straight), 0.);
        assert_eq!(opacity(diagonal), 0.);

        // And without exclusion both are blocked
        let builder = PathBuilder::new(&w, steps(opaque_at(&opaque)));
        let opacity = |end| {
            let path = builder.build(start, end, Modifier::Point);
            path.sections.last().unwrap().opacity.0
        };
        assert_eq!(opacity(straight), 1.);
        assert_eq!(opacity(diagonal), 1.);
    }

    #[test]
    fn test_fire_exclusion_near_end_only_when_target_embarked() {
        let w = WorldConfig::new(10, 10).with_ignore_lasts_fire_opacity(Meters(4.));

        assert_eq!(Exclusion::fire(&w, true).near_end, Meters(4.));
        assert_eq!(Exclusion::fire(&w, false).near_end, Meters(0.));
    }

    #[test]
    fn test_exclusion_near_end() {
        // Given: opaque tile entered 1.4 meters before the end
        let w = WorldConfig::new(10, 1).with_geo_pixels_per_tile(5);
        let opaque = [Xy(8, 0)];
        let (start, end) = ([2., 2., 0.].into(), [47., 2., 0.].into());
        let opacity = |exclusion| {
            let builder = PathBuilder::new(&w, steps(opaque_at(&opaque))).with_exclusion(exclusion);
            let path = builder.build(start, end, Modifier::Point);
            path.sections.last().unwrap().opacity.0
        };

        // When / Then
        assert_eq!(opacity(near_end(2.)), 0.);
        assert_eq!(opacity(near_end(0.)), 1.);
    }

    #[test]
    fn test_start_equals_end() {
        let w = WorldConfig::new(10, 1).with_geo_pixels_per_tile(5);
        let opaque = [Xy(0, 0)];
        let p: WorldVec3 = [2., 2., 0.].into();

        let path = PathBuilder::new(&w, steps(opaque_at(&opaque)))
            .with_exclusion(near_end(2.))
            .build(p, p, Modifier::Point);

        assert!(path.sections.is_empty());
    }

    #[test]
    fn test_tile_steps_nature_and_smoke() {
        // Given: 1 meter high nature with 0.3 opacity, and 50% smoke
        let w = WorldConfig::new(10, 10);
        let nature = oc_mod::nature::Nature {
            name: "test".to_string(),
            opacity: 0.3,
            z: Meters(1.),
            traversability: oc_mod::nature::Traversability::all(),
            crawling_opacity_bonus: 0.0,
            hiding_opacity_bonus: 0.0,
            movement: Default::default(),
            intercept: Default::default(),
            impact: Default::default(),
            ricochet: oc_mod::ricochet::Ricochet::NEVER,
            destruction_alter: None,
            destruction_resistance: 0.0,
            hiding_save: 0.0,
            prone_save: 0.0,
            save: 0.0,
            explosion_protection: false,
            penetration_resistance: 0.0,
            alters: vec![],
            crater: None,
        };
        let mut steps = vec![];

        // When: at 1 pixel above a tile at z 10 pixels
        tile_steps(&w, &nature, 10., 11., Percent(50.0), &mut steps);

        // Then
        let opacities: Vec<_> = steps.iter().map(|s| s.opacity.0).collect();
        assert_eq!(opacities, vec![0.3, 0.5]);
        assert!(steps[0].collision_ignorable);
        assert!(!steps[1].collision_ignorable);

        // And no smoke step without smoke
        steps.clear();
        tile_steps(&w, &nature, 10., 11., Percent(0.0), &mut steps);
        assert_eq!(steps.len(), 1);
    }

    #[test]
    fn test_tile_steps_raised_tile_z() {
        // Given: a transparent nature (like an interior floor) whose tile z is raised to an
        // interior last floor (6 meters, 30 pixels)
        let w = WorldConfig::new(10, 10);
        let nature = oc_mod::nature::Nature {
            opacity: 0.0,
            ..test_nature()
        };
        let mut steps = vec![];

        // When: seen under the floor, then just above it
        tile_steps(&w, &nature, 30., 29., Percent(0.0), &mut steps);
        tile_steps(&w, &nature, 30., 31., Percent(0.0), &mut steps);
        // And from the ground of a not raised tile
        tile_steps(&w, &nature, 0., 1., Percent(0.0), &mut steps);

        // Then: the interior is opaque under its last floor
        let opacities: Vec<_> = steps.iter().map(|s| s.opacity.0).collect();
        assert_eq!(opacities, vec![1.0, 0.0, 0.0]);
    }

    /// 1 meter high nature with 0.3 opacity
    fn test_nature() -> oc_mod::nature::Nature {
        oc_mod::nature::Nature {
            name: "test".to_string(),
            opacity: 0.3,
            z: Meters(1.),
            traversability: oc_mod::nature::Traversability::all(),
            crawling_opacity_bonus: 0.0,
            hiding_opacity_bonus: 0.0,
            movement: Default::default(),
            intercept: Default::default(),
            impact: Default::default(),
            ricochet: oc_mod::ricochet::Ricochet::NEVER,
            destruction_alter: None,
            destruction_resistance: 0.0,
            hiding_save: 0.0,
            prone_save: 0.0,
            save: 0.0,
            explosion_protection: false,
            penetration_resistance: 0.0,
            alters: vec![],
            crater: None,
        }
    }

    #[test]
    fn test_ignorable_pixels() {
        // Given: each tile has an ignorable nature and a not ignorable obstacle
        let w = WorldConfig::new(6, 1).with_geo_pixels_per_tile(5);
        let start = [0., 0., 0.];
        let end = [29., 0., 0.];
        let at = |_, _| {
            vec![
                Step {
                    opacity: Opacity(0.1),
                    crawling_opacity_bonus: 0.0,
                    hiding_opacity_bonus: 0.0,
                    collision_ignorable: true,
                },
                Step {
                    opacity: Opacity(0.05),
                    crawling_opacity_bonus: 0.0,
                    hiding_opacity_bonus: 0.0,
                    collision_ignorable: false,
                },
            ]
        };

        // When: tiles entered at 5, 10 and 15 pixels are in the ignorable range
        let path = PathBuilder::new(&w, steps(&at))
            .with_exclusion(Exclusion {
                near_start_ignorable: Meters::from_pixels(16., &w),
                ..Default::default()
            })
            .build(start.into(), end.into(), Modifier::Point);

        // Then: 3 tiles with only obstacle, 2 tiles with both
        let opacity = path.sections.last().unwrap().opacity.0;
        assert!(
            (opacity - (3. * 0.05 + 2. * 0.15)).abs() < 1e-5,
            "{opacity}"
        );
    }
}

#[cfg(test)]
mod diagonal_wall_test {
    use super::*;

    /// Diagonal wall made of tiles only connected by their corners (like Dieppe buildings walls)
    /// must block every line crossing it
    #[test]
    fn test_diagonal_wall_blocks_all_crossing_lines() {
        let w = WorldConfig::new(20, 20).with_geo_pixels_per_tile(5);
        let wall = |xy: Xy| xy.0 + xy.1 == 20;
        let at = |xy: Xy, _| {
            let opacity = if wall(xy) { 1.0 } else { 0.0 };
            vec![Step {
                opacity: Opacity(opacity),
                crawling_opacity_bonus: 0.0,
                hiding_opacity_bonus: 0.0,
                collision_ignorable: false,
            }]
        };

        let mut leaks = vec![];
        for sx in 0..20 {
            for ex in 50..70 {
                let start = [sx as f32 * 2., 10., 0.];
                let end = [ex as f32 + 20., 80., 0.];
                let path = PathBuilder::new(&w, steps(&at)).build(
                    start.into(),
                    end.into(),
                    Modifier::Point,
                );
                let opacity = path.sections.last().unwrap().opacity;
                if opacity.0 < 1.0 {
                    leaks.push((start, end));
                }
            }
        }

        assert!(
            leaks.is_empty(),
            "{} leaks / 400: {:?}",
            leaks.len(),
            &leaks[..leaks.len().min(5)]
        );
    }
}
