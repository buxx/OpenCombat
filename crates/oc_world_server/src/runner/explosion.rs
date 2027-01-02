use oc_utils::index::AtIndex;
use oc_utils::percent::Percent;
use std::time::Instant;

use line_drawing::Bresenham3d;
use oc_geo::region::WorldRegionIndex;
use oc_geo::tile::{TileXy, WorldTileIndex};
use oc_individual::{IndividualIndex, Status, Update as IndividualUpdate};
use oc_mod::Mod;
use oc_mod::nature::NatureIndex;
use oc_mod::vehicle::VehicleSide;
use oc_physics::fx;
use oc_root::alter::Alter;
use oc_root::explosion::Explosion;
use oc_root::geo::{WorldVec2, WorldVec3};
use oc_root::physics::{Meters, Seconds};
use oc_root::{Client, TILE_SALT_INTERIOR_DESTRUCTION, WcfgFrom, WcfgInto, WorldConfig};
use oc_utils::let_some;
use oc_utils::polygon::Polygon;
use oc_world::World;
use oc_world::crater::Crater;
use oc_world::interior::{Interior, in_interior};
use oc_world::smoke::SmokeCloud;
use oc_world::tile::AlteredTile;
use rustc_hash::{FxHashMap, FxHashSet};

use super::update::{ExplosionOrigin, Update};
use crate::index::Indexes;
use crate::individual::death::die;
use crate::routing::Listening;
use oc_network::ToClient;

/// Alters used when an interior no define `destruction_alter_natures`
const DEFAULT_INTERIOR_DESTRUCTION_ALTERS: [Alter; 4] = [
    Alter::BrickDebris,
    Alter::MixedDebris,
    Alter::StoneDebris,
    Alter::WoodDebris,
];

/// Rayon of the smoke cloud made by a smoke grenade
const SMOKE_RAYON: Meters = Meters(6.0);
/// Smoke opacity at the center of the cloud
const SMOKE_CENTER_OPACITY: Percent = Percent(100.0);
/// Smoke opacity at the edge of the cloud
const SMOKE_EDGE_OPACITY: Percent = Percent(43.0);

/// Suppress value added to survivors in the explosion suppress rayon
const EXPLOSION_SUPPRESS_INCREASE: oc_root::behavior::Suppress = oc_root::behavior::Suppress(75.0);

/// Tolerance to consider hit point in chassis. Required because projectile collision by oc_physics stop
/// and consider hit point just before the object (here chassis).
const VEHICLE_CHASSIS_HIT_TOLERANCE: Meters = Meters(0.5);

// FIXME: dynamic count
/// Number of crater sprites available per crater type in the crater sprites
const CRATER_SPRITES_COUNT: usize = 5;

impl<E: Client> super::State<E> {
    pub fn spawn_explosion(
        &self,
        explosion: Explosion,
        position: WorldVec2,
        origin: ExplosionOrigin,
    ) -> Vec<(Listening, Vec<ToClient>)> {
        let (updates, region, messages) = {
            let world = self.world();
            let indexes = self.indexes();
            let w = &world.w;
            let mod_ = world.mod_();

            let_some!(
                tile = WorldTileIndex::try_from_pixels(position, w),
                return vec![]
            );
            let_some!(tile_ = world.tile(tile), return vec![]);
            let region: WorldRegionIndex = tile.into_(w);
            let start = WorldVec3::new(position.x, position.y, tile_.z_pixels(w));
            tracing::trace!(name="runner-explosion", position=?position);

            let individuals = individuals_around(&world, &indexes, &explosion, tile);
            let mut updates = vec![];

            // Crew of vehicles hit by a shell (explosion on their chassis): killed if the shell
            // penetrates the chassis, else stunned.
            let hit = vehicles_hit(&world, mod_, &explosion, position, origin);
            let crew = vehicles_crew(&world, &hit);
            let mut killed = crew_updates(&world, mod_, &crew, &mut updates);

            // Vehicles penetrated by the shell are destroyed, others have their hit side dstructure damaged
            for (i, hit) in &hit {
                if world.vehicle(*i).destroyed {
                    continue;
                }
                let update = match hit.damaged {
                    // Not damaged means destroyed
                    None => oc_vehicle::Update::SetDestroyed(true),
                    // New damaged structure
                    Some(structure) => oc_vehicle::Update::SetStructure(structure),
                };
                updates.push(Update::UpdateVehicle(*i, update));
            }

            let individuals: Vec<IndividualIndex> = individuals
                .into_iter()
                .filter(|i| !crew.contains_key(i))
                .collect();
            killed.extend(blast_updates(
                &world,
                mod_,
                &explosion,
                position,
                &individuals,
                &mut updates,
            ));

            let destruction_rayon = explosion.destruction_rayon.pixels(w);
            let destruction_tiles: Vec<WorldTileIndex> =
                tiles_in_rayon(w, position, destruction_rayon)
                    .map(|(i, _)| i)
                    .collect();
            let destructed = destructed_tiles(&world, mod_, &explosion, &destruction_tiles);
            if !destructed.is_empty() {
                updates.push(Update::AlterTiles(destructed));
            }
            let removed_decor = destructed_decor(&world, &explosion, &destruction_tiles);
            if !removed_decor.is_empty() {
                updates.push(Update::RemoveDecor(removed_decor));
            }
            updates.extend(crater_update(&world, &explosion, position, tile));
            let (smoke_update, smoke_fx) = smoke_update(&world, origin, position);
            updates.extend(smoke_update);

            // Shrapnels
            let candidates: Vec<IndividualIndex> = individuals
                .iter()
                .copied()
                .filter(|i| !killed.contains(i))
                .collect();
            let (shrapnel_killed, shrapnel_lines) =
                shrapnels(&world, mod_, &explosion, start, &candidates);
            for i in shrapnel_killed {
                kill(&world, mod_, i, KillCause::Shrapnel, &mut updates);
            }

            let messages = fx_messages(mod_, &explosion, origin, start, smoke_fx, shrapnel_lines);
            (updates, region, messages)
        };

        let now = Instant::now();
        for update in updates {
            self.schedule(now, update);
        }

        vec![(Listening::Regions(vec![region]), messages)]
    }
}

/// Not dead individuals on tiles around explosion `tile` (in its largest rayon)
fn individuals_around(
    world: &World,
    indexes: &Indexes,
    explosion: &Explosion,
    tile: WorldTileIndex,
) -> Vec<IndividualIndex> {
    let w = &world.w;
    let largest_rayon = [
        explosion.kill_rayon,
        explosion.stunned_rayon,
        explosion.shrapnel_rayon,
        explosion.suppress_rayon,
    ]
    .map(|rayon| rayon.pixels(w))
    .into_iter()
    .fold(0., f32::max);
    let tiles_rayon = (largest_rayon / w.geo_pixels_per_tile() as f32).ceil() as u64;

    let mut seen = FxHashSet::default();
    crate::utils::d2::shape_from_tile(tile, tiles_rayon, w)
        .into_iter()
        .flat_map(|tile| indexes.tile_individuals(tile).iter().copied())
        .filter(|i| seen.insert(*i))
        .filter(|i| !matches!(world.individual(*i).status, Status::Dead))
        .collect()
}

/// What killed an individual (for battle log when instrumented)
#[derive(Clone, Copy)]
enum KillCause {
    /// Explosion kill rayon (or penetrated vehicle crew)
    Explosion,
    Shrapnel,
}

/// Kill individual `i`
fn kill(
    world: &World,
    mod_: &Mod,
    i: IndividualIndex,
    _cause: KillCause,
    updates: &mut Vec<Update>,
) {
    #[cfg(feature = "battle_instrument")]
    crate::battle_log::kill(
        world,
        i,
        match _cause {
            KillCause::Explosion => crate::battle_log::Cause::Explosion,
            KillCause::Shrapnel => crate::battle_log::Cause::Shrapnel,
        },
    );
    updates.extend(die(world, mod_, i));
}

/// Hit vehicles `crew` is killed when its vehicle is penetrated, else stunned. Returns killed.
fn crew_updates(
    world: &World,
    mod_: &Mod,
    crew: &FxHashMap<IndividualIndex, bool>,
    updates: &mut Vec<Update>,
) -> FxHashSet<IndividualIndex> {
    let mut killed = FxHashSet::default();
    for (i, penetrated) in crew {
        match penetrated {
            true => {
                killed.insert(*i);
                kill(world, mod_, *i, KillCause::Explosion, updates);
            }
            false => updates.push(Update::UpdateIndividual(
                *i,
                IndividualUpdate::SetStatus(Status::Stunned(world.w.vehicle_crew_stunned_value())),
            )),
        }
    }
    killed
}

/// Blast effects on `individuals`: in kill rayon they die (unless in vehicle, protected by an
/// interior or their tile nature, or saved by tiles around them), survivors in stunned rayon are
/// stunned, survivors in suppress rayon are suppressed (except in vehicle, which protects them).
/// Returns killed. Crew of a vehicle hit by a shell is handled by [`crew_updates`].
fn blast_updates(
    world: &World,
    mod_: &Mod,
    explosion: &Explosion,
    position: WorldVec2,
    individuals: &[IndividualIndex],
    updates: &mut Vec<Update>,
) -> FxHashSet<IndividualIndex> {
    let w = &world.w;
    let kill_rayon = explosion.kill_rayon.pixels(w);
    let stunned_rayon = explosion.stunned_rayon.pixels(w);
    let suppress_rayon = explosion.suppress_rayon.pixels(w);
    let mut killed = FxHashSet::default();

    for i in individuals {
        let individual = world.individual(*i);
        let individual_position: WorldVec2 = individual.position.into();
        let distance = individual_position.distance(position);

        if distance <= kill_rayon
            && !world.is_embarked(*i)
            && !protected_by_interior(world, mod_, explosion, individual_position, position)
            && !protected_by_nature(world, mod_, explosion, individual_position, position)
            && !saved(world, mod_, *i, position)
        {
            killed.insert(*i);
            kill(world, mod_, *i, KillCause::Explosion, updates);
            continue;
        }

        if distance <= stunned_rayon {
            updates.push(Update::UpdateIndividual(
                *i,
                IndividualUpdate::SetStatus(Status::Stunned(w.explosion_stunned_value())),
            ));
        }
        if distance <= suppress_rayon && !world.is_embarked(*i) {
            updates.push(Update::UpdateIndividual(
                *i,
                IndividualUpdate::SetSuppress(
                    individual.suppress.increase(EXPLOSION_SUPPRESS_INCREASE),
                ),
            ));
        }
    }

    killed
}

/// Crater left by the explosion on explosion `tile` nature (none in interiors)
fn crater_update(
    world: &World,
    explosion: &Explosion,
    position: WorldVec2,
    tile: WorldTileIndex,
) -> Option<Update> {
    let w = &world.w;
    let factor = w.crater_destruction_rayon_factor();
    let crater_size = explosion.destruction_rayon.pixels(w) * factor;
    if crater_size <= 0. || in_interior(&world.interiors, position) {
        return None;
    }
    let crater_type = world
        .tile_nature(tile)
        .and_then(|n| world.mod_().nature(n).crater)?;
    let sprite = fastrand::usize(0..CRATER_SPRITES_COUNT);
    Some(Update::AddCrater(Crater::new(
        position,
        crater_type,
        sprite,
        crater_size,
    )))
}

/// Smoke cloud made by a smoke grenade, with its (hold, fade) real time durations for the fx
fn smoke_update(
    world: &World,
    origin: ExplosionOrigin,
    position: WorldVec2,
) -> (Option<Update>, Option<(Seconds, Seconds)>) {
    let ExplosionOrigin::Grenade(grenade) = origin else {
        return (None, None);
    };
    if !origin.is_smoke(world.mod_()) {
        return (None, None);
    }
    let w = &world.w;
    let grenade = world.mod_().grenade(grenade);
    // Durations are in game time: shorter in real time when speed is higher
    let hold = grenade.smoke_duration / w.speed();
    let fade = grenade.smoke_fade_duration / w.speed();
    let tiles = smoke_tiles(world, position);
    let update = (!tiles.is_empty()).then(|| {
        Update::AddSmokeCloud(SmokeCloud::new(
            Instant::now(),
            hold.duration(),
            fade.duration(),
            tiles,
        ))
    });
    (update, Some((hold, fade)))
}

/// Messages for clients: smoke (`smoke_fx`) or explosion visuals, explosion sound, and debug
/// visual (with `shrapnel_lines`) when debug feature enabled
fn fx_messages(
    mod_: &Mod,
    explosion: &Explosion,
    origin: ExplosionOrigin,
    start: WorldVec3,
    smoke_fx: Option<(Seconds, Seconds)>,
    _shrapnel_lines: Vec<(WorldVec2, WorldVec2)>,
) -> Vec<ToClient> {
    let position = start.to_vec2();
    let sprite = match origin {
        ExplosionOrigin::Shell(shell) => mod_.shell(shell).pick_explosion_sprite(),
        ExplosionOrigin::Grenade(grenade) => mod_.grenade(grenade).explosion_sprite,
    };
    let mut messages = match smoke_fx {
        Some((hold, fade)) => vec![ToClient::Fx(fx::Fx::Visual(fx::Visual::Smoke(
            position, hold, fade,
        )))],
        None => vec![
            ToClient::Fx(fx::Fx::Visual(fx::Visual::Explosion(
                position,
                explosion.stunned_rayon,
                sprite,
            ))),
            ToClient::Fx(fx::Fx::Visual(fx::Visual::Flash(
                position,
                Meters(explosion.largest_rayon()),
            ))),
        ],
    };

    // Smoke grenade makes no explosion (no sound, sprite nor flash)
    let sound = match origin {
        _ if smoke_fx.is_some() => None,
        ExplosionOrigin::Shell(shell) => mod_.shell(shell).pick_sound(),
        ExplosionOrigin::Grenade(grenade) => mod_.grenade(grenade).pick_sound(),
    };
    messages.extend(sound.map(|sound| {
        ToClient::Fx(fx::Fx::Audio(fx::Audio::PlayWithGeo(
            sound,
            start,
            fx::SoundBus::Explosion,
        )))
    }));

    #[cfg(feature = "debug")]
    messages.push(ToClient::Fx(fx::Fx::Visual(fx::Visual::ExplosionDebug(
        fx::ExplosionDebug {
            position,
            kill_rayon: explosion.kill_rayon,
            stunned_rayon: explosion.stunned_rayon,
            shrapnel_rayon: explosion.shrapnel_rayon,
            destruction_rayon: explosion.destruction_rayon,
            shrapnels: _shrapnel_lines,
        },
    ))));

    messages
}

/// Shell hit on a vehicle chassis
#[derive(Debug, Clone, Copy, PartialEq)]
struct VehicleHit {
    /// Hit chassis side
    side: VehicleSide,
    /// Vehicle structure after the hit, `None` when the shell penetrates it (vehicle destroyed)
    damaged: Option<oc_vehicle::VehicleStructure>,
}

impl VehicleHit {
    fn penetrated(&self) -> bool {
        self.damaged.is_none()
    }
}

fn vehicles_hit(
    world: &World,
    mod_: &Mod,
    explosion: &Explosion,
    position: WorldVec2,
    origin: ExplosionOrigin,
) -> FxHashMap<oc_vehicle::VehicleIndex, VehicleHit> {
    if !matches!(origin, ExplosionOrigin::Shell(_)) {
        return FxHashMap::default();
    }

    let w = &world.w;
    let tolerance = VEHICLE_CHASSIS_HIT_TOLERANCE.pixels(w);
    world
        .vehicles()
        .iter()
        .enumerate()
        .filter_map(|(i, vehicle)| {
            let type_ = mod_.vehicle(vehicle.type_);
            vehicle
                .chassis_contains(type_, w, position, tolerance)
                .then(|| vehicle_hit(explosion, position, w, i, vehicle, type_))
        })
        .collect()
}

fn vehicle_hit(
    explosion: &Explosion,
    position: WorldVec2,
    w: &WorldConfig,
    i: usize,
    vehicle: &oc_vehicle::Vehicle,
    type_: &oc_mod::indexed::Indexed<oc_mod::vehicle::VehicleIndex, oc_mod::vehicle::Vehicle>,
) -> (oc_vehicle::VehicleIndex, VehicleHit) {
    let side = vehicle.hit_side(type_, w, position);
    let penetrated = explosion.penetration_force >= vehicle.structure.get(side);
    let damaged = (!penetrated).then(|| {
        let damage = explosion.penetration_force / w.vehicle_structure_damage_divisor();
        vehicle.structure.damaged(side, damage)
    });
    (
        oc_vehicle::VehicleIndex(i as u64),
        VehicleHit { side, damaged },
    )
}

/// Not dead crew of `hit` vehicles, with whether their vehicle is penetrated
fn vehicles_crew(
    world: &World,
    hit: &FxHashMap<oc_vehicle::VehicleIndex, VehicleHit>,
) -> FxHashMap<IndividualIndex, bool> {
    if hit.is_empty() {
        return FxHashMap::default();
    }

    world
        .individuals()
        .iter()
        .enumerate()
        .filter(|(_, individual)| !matches!(individual.status, Status::Dead))
        .filter_map(|(i, individual)| {
            let (vehicle, _) = individual.embarked?;
            hit.get(&vehicle)
                .map(|hit| (IndividualIndex(i as u64), hit.penetrated()))
        })
        .collect()
}

fn destructed_tiles(
    world: &World,
    mod_: &Mod,
    explosion: &Explosion,
    tiles: &[WorldTileIndex],
) -> Vec<AlteredTile> {
    tiles
        .iter()
        .filter_map(|i| destructed_tile(world, mod_, explosion, *i))
        .collect()
}

/// Initial opacities of tiles in the smoke cloud
fn smoke_tiles(world: &World, position: WorldVec2) -> Vec<(WorldTileIndex, Percent)> {
    let rayon = SMOKE_RAYON.pixels(&world.w);
    let (center, edge) = (SMOKE_CENTER_OPACITY.ratio(), SMOKE_EDGE_OPACITY.ratio());

    tiles_in_rayon(&world.w, position, rayon)
        .map(|(i, distance)| {
            let ratio = distance / rayon;
            (i, Percent::from_ratio(center + (edge - center) * ratio))
        })
        .collect()
}

/// `tiles` (in the explosion destruction rayon) with a decor which resists less than the
/// explosion destruction force
fn destructed_decor(
    world: &World,
    explosion: &Explosion,
    tiles: &[WorldTileIndex],
) -> Vec<WorldTileIndex> {
    tiles
        .iter()
        .copied()
        .filter(|i| {
            world
                .decor
                .at(*i)
                .as_ref()
                .is_some_and(|decor| decor.destruction_resistance < explosion.destruction_force)
        })
        .collect()
}

/// Tiles whose center is in `rayon` (pixels) around `position`, with the distance of their center
/// to `position`
fn tiles_in_rayon(
    w: &WorldConfig,
    position: WorldVec2,
    rayon: f32,
) -> impl Iterator<Item = (WorldTileIndex, f32)> + '_ {
    let center = WorldTileIndex::from_(position, w);
    let tiles_rayon = (rayon / w.geo_pixels_per_tile() as f32).ceil() as u64;

    crate::utils::d2::shape_from_tile(center, tiles_rayon, w)
        .into_iter()
        .map(move |i| (i, tile_center(w, i).distance(position)))
        .filter(move |(_, distance)| *distance <= rayon)
}

/// Alteration of tile if the explosion destroys it
fn destructed_tile(
    world: &World,
    mod_: &Mod,
    explosion: &Explosion,
    i: WorldTileIndex,
) -> Option<AlteredTile> {
    let nature = mod_.nature(world.tile_nature(i)?);
    let center = tile_center(&world.w, i);

    // If in interior, Interior properties apply
    match world
        .interiors
        .iter()
        .find(|interior| interior.contains(center))
    {
        // Tile in an interior is destructed according to the interior, whatever its own
        // nature (a floor has no `destruction_alter`)
        Some(interior) => (interior.destruction_resistance < explosion.destruction_force)
            .then(|| interior_destruction_alter(mod_, interior, i))
            .flatten()
            .map(|alter| AlteredTile::new(i, alter)),
        None => {
            let alter = nature.destruction_alter?;
            (nature.destruction_resistance < explosion.destruction_force)
                .then_some(AlteredTile::new(i, alter))
        }
    }
}

/// Individual inside an interior is protected when:
/// - explosion is inside this interior and the interior penetration protection superior to explosion destruction force
/// - explosion is outside this interior and a tile on the line between individual and explosion center resists to the
///   explosion destruction force
///
/// An interior is considered as penetrated when explosion is on an altered (destroyed) tile.
fn protected_by_interior(
    world: &World,
    mod_: &Mod,
    explosion: &Explosion,
    individual: WorldVec2,
    position: WorldVec2,
) -> bool {
    let Some(interior) = world.interiors.iter().find(|i| i.contains(individual)) else {
        return false;
    };

    // Penetrated if explosion position is on already destructed tile of this interior. A tile
    // outside the interior (like a wall one) can be destructed without penetrating the interior.
    let explosion_tile = WorldTileIndex::from_(position, &world.w);
    if world.altered_tiles.at(explosion_tile).is_some()
        && interior.contains(tile_center(&world.w, explosion_tile))
    {
        return false;
    }

    // Individual is protected if interior resist to explosion penetration
    if interior.contains(position) {
        return !interior.penetrated(position, explosion.penetration_force);
    }

    // Test if line between explosion and individual stopped by tile with enough destruction_resistance
    let resistance = |i| tile_destruction_resistance(world, mod_, i).unwrap_or(0.0);
    line_tiles(&world.w, position, individual, resistance)
        .into_iter()
        .any(|i| resistance(i) >= explosion.destruction_force)
}

/// Individual saved from the explosion (or one of its shrapnels) at `position` by the nature of
/// tiles around it, like from a gunshot (see [`crate::physics::collision::gunshot::save`])
fn saved(world: &World, mod_: &Mod, i: IndividualIndex, position: WorldVec2) -> bool {
    let save = crate::physics::collision::gunshot::save(world, mod_, world.individual(i), position);
    fastrand::f32() < save
}

/// Individual on a tile whose nature has `explosion_protection` (like a trench) is protected when:
/// - explosion is on a tile with an `explosion_protection` nature and this nature
///   `penetration_resistance` is superior or equal to explosion penetration force
/// - explosion is on a tile without `explosion_protection` nature (outside)
fn protected_by_nature(
    world: &World,
    mod_: &Mod,
    explosion: &Explosion,
    individual: WorldVec2,
    position: WorldVec2,
) -> bool {
    let w = &world.w;
    let protecting = |at: WorldVec2| {
        world
            .tile_nature(WorldTileIndex::from_(at, w))
            .map(|n| mod_.nature(n))
            .filter(|n| n.explosion_protection)
    };

    if protecting(individual).is_none() {
        return false;
    }

    match protecting(position) {
        // Explosion inside: protected if nature resists to explosion penetration
        Some(nature) => nature.penetration_resistance >= explosion.penetration_force,
        // Explosion outside
        None => true,
    }
}

/// Nature given to tile destructed in interior: one of the interior ones, else the first nature of
/// one of the default alters (picked by tile index)
fn interior_destruction_alter(
    mod_: &Mod,
    interior: &Interior,
    i: WorldTileIndex,
) -> Option<NatureIndex> {
    match &interior.destruction_alter_natures {
        Some(names) => i
            .pick(names, TILE_SALT_INTERIOR_DESTRUCTION)
            .and_then(|name| mod_.nature_index(name)),
        None => {
            let natures: Vec<NatureIndex> = DEFAULT_INTERIOR_DESTRUCTION_ALTERS
                .iter()
                .map(|alter| mod_.alter_nature(*alter))
                .collect();
            i.pick(&natures, TILE_SALT_INTERIOR_DESTRUCTION).copied()
        }
    }
}

/// Center of tile
fn tile_center(w: &WorldConfig, i: WorldTileIndex) -> WorldVec2 {
    TileXy::from_(i, w).center(w)
}

/// Destruction resistance of tile: the strongest of its nature one (a wall) and the one of the
/// interior containing it
fn tile_destruction_resistance(world: &World, mod_: &Mod, i: WorldTileIndex) -> Option<f32> {
    let center = tile_center(&world.w, i);
    let nature = mod_.nature(world.tile_nature(i)?).destruction_resistance;

    Some(
        match world
            .interiors
            .iter()
            .find(|interior| interior.contains(center))
        {
            Some(interior) => nature.max(interior.destruction_resistance),
            None => nature,
        },
    )
}

/// Tiles crossed by line from `a` to `b`. When the line jumps diagonally from a tile to a
/// corner-touching one, the least `stopping` of the two other tiles sharing this corner is
/// inserted when it stops more than the entered one: like line of view and projectiles, a
/// diagonal wall (tiles only touching by their corners) is not crossed for free, while uniform
/// areas keep one tile by step.
fn line_tiles(
    w: &WorldConfig,
    a: WorldVec2,
    b: WorldVec2,
    stopping: impl Fn(WorldTileIndex) -> f32,
) -> Vec<WorldTileIndex> {
    let start = (a.x.round() as isize, a.y.round() as isize, 0);
    let end = (b.x.round() as isize, b.y.round() as isize, 0);

    let mut tiles: Vec<WorldTileIndex> = vec![];
    for (x, y, _) in Bresenham3d::new(start, end) {
        let xy = TileXy::from_(WorldVec2::new(x as f32, y as f32), w);
        let tile = WorldTileIndex::from_(xy, w);
        let Some(&previous) = tiles.last() else {
            tiles.push(tile);
            continue;
        };
        if previous == tile {
            continue;
        }

        if let Some([c1, c2]) = xy.0.diagonal_corners(previous.into_(w)) {
            let (c1, c2) = (
                WorldTileIndex::from_(TileXy(c1), w),
                WorldTileIndex::from_(TileXy(c2), w),
            );
            let (s1, s2) = (stopping(c1), stopping(c2));
            let (corner, corner_stopping) = match s1 <= s2 {
                true => (c1, s1),
                false => (c2, s2),
            };
            if corner_stopping > 0.0 && corner_stopping > stopping(tile) {
                tiles.push(corner);
            }
        }

        tiles.push(tile);
    }

    tiles
}

// WARNING: AI generated
// TODO: verify this code
/// Individuals killed by explosion's shrapnels. Individuals inside an interior or a vehicle are
/// not concerned.
fn shrapnels(
    world: &World,
    mod_: &Mod,
    explosion: &Explosion,
    start: WorldVec3,
    candidates: &[IndividualIndex],
) -> (FxHashSet<IndividualIndex>, Vec<(WorldVec2, WorldVec2)>) {
    let w = &world.w;
    let shrapnel_rayon = explosion.shrapnel_rayon.pixels(w);
    let distance = |i: IndividualIndex| {
        world
            .individual(i)
            .position
            .to_vec2()
            .distance(start.to_vec2())
    };
    // Candidates with their tile
    let candidates: Vec<(IndividualIndex, WorldTileIndex)> = candidates
        .iter()
        .copied()
        .filter(|i| distance(*i) <= shrapnel_rayon)
        // Individuals in vehicle are protected against shrapnels
        .filter(|i| !world.is_embarked(*i))
        .filter(|i| !in_interior(&world.interiors, world.individual(*i).position.into()))
        // Individuals protected by their tile nature (like trench) are not concerned
        .filter(|i| {
            let p = world.individual(*i).position.into();
            !protected_by_nature(world, mod_, explosion, p, start.to_vec2())
        })
        .map(|i| {
            let p = world.individual(i).position;
            (i, WorldTileIndex::from_(p.to_vec2(), w))
        })
        .collect();
    let mut killed = FxHashSet::default();
    let mut lines = Vec::with_capacity(explosion.shrapnel_quantity as usize);

    for _ in 0..explosion.shrapnel_quantity {
        let angle = fastrand::f32() * std::f32::consts::TAU;
        let length = shrapnel_rayon * fastrand::f32();
        let end = WorldVec3::new(
            start.x + length * angle.cos(),
            start.y + length * angle.sin(),
            start.z,
        );

        lines.push((start.to_vec2(), end.to_vec2()));

        // Individual is killed only if on the line of shrapnel and no tile stop it before
        let stop_chance = |i| shrapnel_stop_chance(world, mod_, start, i);
        let tiles = line_tiles(w, start.to_vec2(), end.to_vec2(), stop_chance);
        let stop_chances: Vec<f32> = tiles.iter().map(|i| stop_chance(*i)).collect();
        for (i, tile) in &candidates {
            let Some(reached) = tiles.iter().position(|t| t == tile) else {
                continue;
            };

            if !shrapnel_stopped(&stop_chances[..reached])
                && !saved(world, mod_, *i, start.to_vec2())
            {
                killed.insert(*i);
            }
        }
    }

    (killed, lines)
}

fn shrapnel_stopped(stop_chances: &[f32]) -> bool {
    stop_chances
        .iter()
        .skip(1)
        .any(|chance| fastrand::f32() < *chance)
}

/// Chance of tile `i` to stop a shrapnel flying at `start` height (1.0: always stopped)
fn shrapnel_stop_chance(world: &World, mod_: &Mod, start: WorldVec3, i: WorldTileIndex) -> f32 {
    let w = &world.w;
    let Some(tile) = world.tile(i) else {
        return 0.0;
    };
    let Some(nature) = world.tile_nature(i).map(|n| mod_.nature(n)) else {
        return 0.0;
    };

    let ground = tile.z_pixels(w);
    if start.z < ground {
        return 1.0;
    }

    let top = ground + nature.z.pixels(w);
    if start.z > top {
        return 0.0;
    }

    match nature.traversability.projectile {
        true => nature.intercept.projectile.probability(),
        false => 1.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Explosion with only kill, stunned and suppress rayons
    fn blast(kill: f32, stunned: f32, suppress: f32) -> Explosion {
        Explosion {
            kill_rayon: Meters(kill),
            stunned_rayon: Meters(stunned),
            shrapnel_rayon: Meters(0.),
            suppress_rayon: Meters(suppress),
            destruction_rayon: Meters(0.),
            destruction_force: 0.,
            shrapnel_quantity: 0,
            penetration_force: 0.,
        }
    }

    fn is_stun(update: &Update, i: IndividualIndex) -> bool {
        matches!(update, Update::UpdateIndividual(i_, IndividualUpdate::SetStatus(Status::Stunned(_))) if *i_ == i)
    }

    fn is_suppress(update: &Update, i: IndividualIndex) -> bool {
        matches!(update, Update::UpdateIndividual(i_, IndividualUpdate::SetSuppress(_)) if *i_ == i)
    }

    #[test]
    fn test_kill_not_also_stunned() {
        // Given: individual 0 in kill rayon, individual 1 only in stunned rayon
        let w = WorldConfig::new(100, 100);
        let position = WorldVec2::new(250., 250.);
        let individuals = [250., 255. + Meters(3.).pixels(&w)]
            .map(|x| {
                ::tests::individual::TestIndividual::builder()
                    .position(WorldVec3::new(x, 250., 0.))
                    .build()
                    .make(&w)
            })
            .to_vec();
        let world = ::tests::world::TestWorld::builder()
            .individuals(individuals)
            .build()
            .make(&w);
        let (killer, stunned) = (IndividualIndex(0), IndividualIndex(1));

        // When
        let mut updates = vec![];
        let killed = blast_updates(
            &world,
            world.mod_(),
            &blast(2., 10., 20.),
            position,
            &[killer, stunned],
            &mut updates,
        );

        // Then
        assert!(killed.contains(&killer));
        assert!(
            !updates
                .iter()
                .any(|u| is_stun(u, killer) || is_suppress(u, killer))
        );
        assert!(!killed.contains(&stunned));
        assert!(updates.iter().any(|u| is_stun(u, stunned)));
        // Stunned survivors are suppressed too
        assert!(updates.iter().any(|u| is_suppress(u, stunned)));
    }

    #[test]
    fn test_kill_rayon_spares_individuals_in_vehicle() {
        // Given: two individuals in kill rayon, one of them embarked in a vehicle (not hit)
        let w = WorldConfig::new(100, 100);
        let position = WorldVec3::new(250., 250., 0.);
        let individual = ::tests::individual::TestIndividual::builder()
            .position(position)
            .build()
            .make(&w);
        let embarked = ::tests::individual::TestIndividual::builder()
            .position(position)
            .build()
            .make(&w)
            .with_embarked(Some((
                oc_vehicle::VehicleIndex(0),
                oc_mod::vehicle::CrewRole::Driver,
            )));
        let world = ::tests::world::TestWorld::builder()
            .individuals(vec![individual, embarked])
            .build()
            .make(&w);
        let (outside, inside) = (IndividualIndex(0), IndividualIndex(1));

        // When
        let mut updates = vec![];
        let killed = blast_updates(
            &world,
            world.mod_(),
            &blast(5., 10., 20.),
            position.to_vec2(),
            &[outside, inside],
            &mut updates,
        );

        // Then
        assert!(killed.contains(&outside));
        assert!(!killed.contains(&inside));
        assert!(updates.iter().any(|u| is_stun(u, inside)));
    }

    /// World with `count` individuals at `position`, on a tile of `nature`
    fn individuals_on_nature(
        w: &WorldConfig,
        position: WorldVec3,
        count: usize,
        nature: &str,
    ) -> World {
        let individuals = (0..count)
            .map(|_| {
                ::tests::individual::TestIndividual::builder()
                    .position(position)
                    .build()
                    .make(w)
            })
            .collect();
        let mut world = ::tests::world::TestWorld::builder()
            .individuals(individuals)
            .build()
            .make(w);
        let tile = WorldTileIndex::from_(position.to_vec2(), w);
        let nature = world
            .mod_()
            .nature_index(nature)
            .expect("Nature must exist");
        *world.altered_tiles.at_mut(tile) = Some(AlteredTile::new(tile, nature));
        world
    }

    #[test]
    fn test_kill_rayon_spares_some_individuals_saved_by_tile() {
        // Given: individuals in kill rayon, on a tile which saves (not always) from projectiles
        fastrand::seed(42);
        let w = WorldConfig::new(100, 100);
        let position = WorldVec3::new(250., 250., 0.);
        let world = individuals_on_nature(&w, position, 50, "MiddleStoneWall");
        let individuals: Vec<_> = (0..50).map(|i| IndividualIndex(i as u64)).collect();

        // When
        let mut updates = vec![];
        let killed = blast_updates(
            &world,
            world.mod_(),
            &blast(5., 10., 20.),
            position.to_vec2(),
            &individuals,
            &mut updates,
        );

        // Then
        assert!(!killed.is_empty());
        assert!(killed.len() < individuals.len());
    }

    #[test]
    fn test_shrapnels_spare_some_individuals_saved_by_tile() {
        // Given: individuals near explosion, on a tile which saves (not always) from projectiles
        fastrand::seed(42);
        let w = WorldConfig::new(100, 100);
        let world =
            individuals_on_nature(&w, WorldVec3::new(260., 250., 0.), 50, "MiddleStoneWall");
        let explosion = Explosion {
            kill_rayon: Meters(0.),
            stunned_rayon: Meters(0.),
            shrapnel_rayon: Meters(10.),
            suppress_rayon: Meters(0.),
            destruction_rayon: Meters(0.),
            destruction_force: 0.,
            shrapnel_quantity: 1,
            penetration_force: 0.,
        };
        let start = WorldVec3::new(250., 250., 0.);
        let candidates: Vec<_> = (0..50).map(|i| IndividualIndex(i as u64)).collect();

        // When: shrapnels until one reaches individuals tile
        let mut killed = FxHashSet::default();
        for _ in 0..10_000 {
            killed = shrapnels(&world, world.mod_(), &explosion, start, &candidates).0;
            if !killed.is_empty() {
                break;
            }
        }

        // Then
        assert!(!killed.is_empty());
        assert!(killed.len() < candidates.len());
    }

    #[test]
    fn test_shrapnels_spare_individuals_in_vehicle() {
        // Given: two individuals near explosion, one of them embarked in a vehicle
        let w = WorldConfig::new(100, 100);
        let position = WorldVec3::new(260., 250., 0.);
        let individual = ::tests::individual::TestIndividual::builder()
            .position(position)
            .build();
        let embarked = ::tests::individual::TestIndividual::builder()
            .position(position)
            .build()
            .make(&w)
            .with_embarked(Some((
                oc_vehicle::VehicleIndex(0),
                oc_mod::vehicle::CrewRole::Driver,
            )));
        let world = ::tests::world::TestWorld::builder()
            .individuals(vec![individual.make(&w), embarked])
            .build()
            .make(&w);
        let explosion = Explosion {
            kill_rayon: Meters(0.),
            stunned_rayon: Meters(0.),
            shrapnel_rayon: Meters(10.),
            suppress_rayon: Meters(0.),
            destruction_rayon: Meters(0.),
            destruction_force: 0.,
            shrapnel_quantity: 5000,
            penetration_force: 0.,
        };
        let start = WorldVec3::new(250., 250., 0.);
        let candidates = [IndividualIndex(0), IndividualIndex(1)];

        // When
        let (killed, _) = shrapnels(&world, world.mod_(), &explosion, start, &candidates);

        // Then
        assert!(killed.contains(&IndividualIndex(0)));
        assert!(!killed.contains(&IndividualIndex(1)));
    }

    #[test]
    fn test_vehicles_hit_by_side() {
        // Given: tank facing north at (250, 250), with known side resistances
        let w = WorldConfig::new(100, 100);
        let mod_ = ::tests::world::TestWorld::builder().build().make(&w).mod_;
        let mut vehicle = oc_vehicle::Vehicle::new(
            &mod_,
            oc_root::side::Side::A,
            mod_.vehicle_from_name("Tank1").unwrap().index(),
            oc_mod::illustration::IllustrationIndex(0),
            WorldVec3::new(250., 250., 0.),
            vec![],
            oc_utils::d2::Direction::NORTH,
            None,
        );
        vehicle.structure = oc_vehicle::VehicleStructure {
            front: 1.0,
            left: 0.6,
            right: 0.6,
            rear: 0.3,
        };
        let world = ::tests::world::TestWorld::builder()
            .vehicles(vec![vehicle])
            .build()
            .make(&w);
        let mod_ = world.mod_();
        let shell = ExplosionOrigin::Shell(oc_mod::shell::ShellIndex(0));
        let explosion = |penetration_force: f32| Explosion {
            kill_rayon: Meters(0.),
            stunned_rayon: Meters(0.),
            shrapnel_rayon: Meters(0.),
            suppress_rayon: Meters(0.),
            destruction_rayon: Meters(0.),
            destruction_force: 0.,
            shrapnel_quantity: 0,
            penetration_force,
        };
        let (half_width, half_length) = {
            let (width, length) = mod_.vehicle_from_name("Tank1").unwrap().size;
            (width.pixels(&w) / 2., length.pixels(&w) / 2.)
        };
        let front = WorldVec2::new(250., 250. - half_length);
        let rear = WorldVec2::new(250., 250. + half_length);
        let left = WorldVec2::new(250. - half_width, 250.);
        let hit = |force: f32, position: WorldVec2| {
            vehicles_hit(&world, mod_, &explosion(force), position, shell)
                .remove(&oc_vehicle::VehicleIndex(0))
                .unwrap()
        };

        // Front resists, its resistance is reduced by force / 3
        let front_hit = hit(0.6, front);
        assert_eq!(front_hit.side, VehicleSide::Front);
        let damaged = front_hit.damaged.unwrap();
        assert!((damaged.front - 0.8).abs() < 1e-5);
        assert_eq!((damaged.left, damaged.right, damaged.rear), (0.6, 0.6, 0.3));

        // Rear and left are penetrated with the same shell (force >= current resistance)
        let rear_hit = hit(0.6, rear);
        assert_eq!(rear_hit.side, VehicleSide::Rear);
        assert!(rear_hit.penetrated());
        let left_hit = hit(0.6, left);
        assert_eq!(left_hit.side, VehicleSide::Left);
        assert!(left_hit.penetrated());

        // Grenades don't hit vehicles
        let grenade = ExplosionOrigin::Grenade(oc_mod::grenade::GrenadeIndex(0));
        assert!(vehicles_hit(&world, mod_, &explosion(1.), front, grenade).is_empty());
    }

    #[test]
    fn test_protected_by_nature() {
        // Given: two adjacent trench tiles, individual in the first one
        let w = WorldConfig::new(100, 100);
        let ppt = w.geo_pixels_per_tile() as f32;
        let tile_at = |x: f32, y: f32| WorldTileIndex::from_(WorldVec2::new(x, y), &w);
        let individual = WorldVec2::new(ppt * 10.5, ppt * 10.5);
        let in_trench = WorldVec2::new(ppt * 11.5, ppt * 10.5);
        let outside = WorldVec2::new(ppt * 12.5, ppt * 10.5);
        let off_trench = WorldVec2::new(ppt * 20.5, ppt * 20.5);
        let world = ::tests::world::TestWorld::builder().build().make(&w);
        let trench = world.mod_().nature_index("Trench").unwrap();
        let world = ::tests::world::TestWorld::builder()
            .altered_tiles(vec![
                AlteredTile::new(tile_at(individual.x, individual.y), trench),
                AlteredTile::new(tile_at(in_trench.x, in_trench.y), trench),
            ])
            .build()
            .make(&w);
        let mod_ = world.mod_();
        let explosion = |penetration_force: f32| Explosion {
            kill_rayon: Meters(10.),
            stunned_rayon: Meters(0.),
            shrapnel_rayon: Meters(0.),
            suppress_rayon: Meters(0.),
            destruction_rayon: Meters(0.),
            destruction_force: 0.,
            shrapnel_quantity: 0,
            penetration_force,
        };

        // Explosion outside trench: protected
        assert!(protected_by_nature(
            &world,
            mod_,
            &explosion(1.),
            individual,
            outside
        ));
        // Explosion inside trench: protected only if trench resists penetration (0.0)
        assert!(protected_by_nature(
            &world,
            mod_,
            &explosion(0.),
            individual,
            in_trench
        ));
        assert!(!protected_by_nature(
            &world,
            mod_,
            &explosion(0.5),
            individual,
            in_trench
        ));
        // Individual not in trench: not protected
        assert!(!protected_by_nature(
            &world,
            mod_,
            &explosion(0.),
            off_trench,
            outside
        ));
    }

    /// Diagonal wall made of tiles only touching by their corners (like map buildings walls)
    /// must be on the tiles of every line crossing it
    #[test]
    fn test_line_tiles_cross_diagonal_wall() {
        // Given: wall tiles where x + y == 20
        let w = WorldConfig::new(40, 40);
        let ppt = w.geo_pixels_per_tile() as f32;
        let wall = |i: WorldTileIndex| {
            let xy: oc_utils::d2::Xy = i.into_(&w);
            match xy.0 + xy.1 == 20 {
                true => 1.0,
                false => 0.0,
            }
        };

        // When: lines cross the wall in various directions
        let lines: Vec<(WorldVec2, WorldVec2)> = (0..20)
            .flat_map(|sx| (50..70).map(move |ex| (sx, ex)))
            .map(|(sx, ex)| {
                let a = WorldVec2::new(sx as f32 * 2. * ppt / 5., 10. * ppt / 5.);
                let b = WorldVec2::new((ex as f32 + 20.) * ppt / 5., 80. * ppt / 5.);
                (a, b)
            })
            .collect();
        let leaks: Vec<&(WorldVec2, WorldVec2)> = lines
            .iter()
            .filter(|(a, b)| {
                !line_tiles(&w, *a, *b, wall)
                    .into_iter()
                    .any(|i| wall(i) > 0.0)
            })
            .collect();

        // Then
        assert!(
            leaks.is_empty(),
            "{} leaks / {}: {:?}",
            leaks.len(),
            lines.len(),
            &leaks[..leaks.len().min(5)]
        );
    }

    #[test]
    fn test_line_tiles() {
        let w = WorldConfig::new(100, 100);
        let ppt = w.geo_pixels_per_tile() as f32;
        let tile_at = |x: f32, y: f32| WorldTileIndex::from_(WorldVec2::new(x, y), &w);

        // Horizontal line crosses 4 consecutive tiles, without duplicates
        let tiles = line_tiles(
            &w,
            WorldVec2::new(ppt * 0.5, ppt * 0.5),
            WorldVec2::new(ppt * 3.5, ppt * 0.5),
            |_| 0.0,
        );
        assert_eq!(
            tiles,
            (0..4)
                .map(|x| tile_at(ppt * (x as f32 + 0.5), ppt * 0.5))
                .collect::<Vec<_>>()
        );

        // Same position: only one tile
        let p = WorldVec2::new(ppt * 2.5, ppt * 2.5);
        assert_eq!(line_tiles(&w, p, p, |_| 0.0), vec![tile_at(p.x, p.y)]);

        // Line starts and ends on given tiles
        let (a, b) = (WorldVec2::new(1., 1.), WorldVec2::new(ppt * 5., ppt * 3.));
        let tiles = line_tiles(&w, a, b, |_| 0.0);
        assert_eq!(tiles.first(), Some(&tile_at(a.x, a.y)));
        assert_eq!(tiles.last(), Some(&tile_at(b.x, b.y)));
    }
}
