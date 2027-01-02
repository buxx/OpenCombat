use std::time::Instant;

use bevy::prelude::*;
use oc_individual::Individual;
use oc_individual::squad::{SquadIndex, SquadStatus};
use oc_mod::illustration::SpriteSheet;
use oc_root::geo::WorldVec2;
use oc_root::side::Side;
use oc_utils::let_some;
use rustc_hash::FxHashMap;
use strum_macros::{Display, EnumString};

use crate::states::GuiFiles;
use crate::world::World;

pub mod drag;
pub mod height;
pub mod world;

const SYMBOLS_SPRITE: &str = "military_symbols.png";
const SYMBOLS_INDEX: &str = "military_symbols.ron";
/// Status bar height, relative to the symbol size
pub const STATUS_BAR_RATIO: f32 = 0.15;
/// Blinks per second of an under fire squad symbol
const UNDER_FIRE_BLINK_HZ: f32 = 4.;
/// Opacity factor of an under fire squad symbol during its blink "off" half
const UNDER_FIRE_BLINK_ALPHA: f32 = 0.15;

pub struct SymbolPlugin;

impl Plugin for SymbolPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<MilitarySymbols>()
            .init_resource::<drag::SymbolDrag>()
            .add_systems(
                Update,
                (
                    load.run_if(|symbols: Res<MilitarySymbols>| !symbols.loaded),
                    // After the click on the map, which ignores drag release
                    world::drag_symbols
                        .after(crate::ingame::camera::move_::move_in_world_map)
                        .run_if(in_state(crate::states::AppState::InGame))
                        .run_if(in_state(crate::ingame::InGameState::World)),
                    world::update
                        .run_if(in_state(crate::states::AppState::InGame))
                        .run_if(in_state(crate::ingame::InGameState::World)),
                )
                    .chain(),
            );
    }
}

#[derive(serde::Deserialize)]
struct RawSymbols {
    military_symbols: SpriteSheet,
}

const EMPTY_SPRITE: &str = "none";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Display, EnumString)]
#[strum(serialize_all = "snake_case")]
pub enum Symbol {
    FriendFrame,
    FriendInfantry,
    FriendRecon,
    FriendArmor,
    FriendMechInfantry,
    FriendMotorizedInfantry,
    FriendAntiTank,
    FriendMortar,
    FriendArtillery,
    FriendMedical,
    FriendEngineer,
    FriendSupply,
    EnemyFrame,
    EnemyInfantry,
    EnemyRecon,
    EnemyArmor,
    EnemyMechInfantry,
    EnemyMotorizedInfantry,
    EnemyAntiTank,
    EnemyMortar,
    EnemyArtillery,
    EnemyMedical,
    EnemyEngineer,
    EnemySupply,
    EchelonTeam,
    EchelonSquad,
    EchelonSection,
    EchelonPlatoon,
    EchelonCompany,
    EchelonBattalion,
    EchelonRegiment,
    EquipmentRifle,
    EquipmentMmg,
    EquipmentHmg,
    EquipmentMortar,
    EquipmentGrenadeLauncher,
    EquipmentAtRocket,
    EquipmentTruck,
    EquipmentApc,
    EquipmentIfv,
    EquipmentTank,
    EquipmentHelicopter,
    EquipmentDrone,
}

impl Symbol {
    pub fn squad(own: bool, branch: Branch) -> Self {
        match (own, branch) {
            (true, Branch::Infantry) => Symbol::FriendInfantry,
            (true, Branch::Armor) => Symbol::FriendArmor,
            (true, Branch::Mortar) => Symbol::FriendMortar,
            (false, Branch::Infantry) => Symbol::EnemyInfantry,
            (false, Branch::Armor) => Symbol::EnemyArmor,
            (false, Branch::Mortar) => Symbol::EnemyMortar,
        }
    }
}

#[derive(Resource, Default)]
pub struct MilitarySymbols {
    loaded: bool,
    pub image: Handle<Image>,
    rects: FxHashMap<Symbol, Rect>,
}

impl MilitarySymbols {
    pub fn rect(&self, symbol: Symbol) -> Option<Rect> {
        self.rects.get(&symbol).copied()
    }

    pub fn squad_rect(&self, mark: &SquadMark) -> Option<Rect> {
        self.rect(Symbol::squad(mark.own, mark.branch))
    }

    /// Squad marks (see [`squad_marks`]) having a symbol, with its rect, by squad
    pub fn squad_marks(
        &self,
        world: &World,
        side: Side,
        see_all: bool,
    ) -> FxHashMap<SquadIndex, (Rect, SquadMark)> {
        squad_marks(world, side, see_all)
            .into_iter()
            .filter_map(|mark| Some((mark.squad, (self.squad_rect(&mark)?, mark))))
            .collect()
    }
}

fn load(mut symbols: ResMut<MilitarySymbols>, files: Res<GuiFiles>, assets: Res<AssetServer>) {
    let_some!(files = &files.0, return);
    symbols.loaded = true;

    let index = files.mod_dir().join("sprites").join(SYMBOLS_INDEX);
    let raw: RawSymbols = match oc_root::format::read_ron(&index) {
        Ok(raw) => raw,
        Err(error) => {
            tracing::error!(
                "Military symbols index ({}) loading: {error}",
                index.display()
            );
            return;
        }
    };

    symbols.rects = rects(&raw.military_symbols);
    symbols.image = assets.load(files.sprites().join(SYMBOLS_SPRITE));
}

fn rects(sheet: &SpriteSheet) -> FxHashMap<Symbol, Rect> {
    if sheet.columns == 0 {
        return FxHashMap::default();
    }

    sheet
        .sprites
        .iter()
        .enumerate()
        .filter(|(_, name)| name.as_str() != EMPTY_SPRITE)
        .filter_map(|(i, name)| {
            let symbol = match name.parse::<Symbol>() {
                Ok(symbol) => symbol,
                Err(_) => {
                    tracing::warn!("Unknown military symbol sprite: {name}");
                    return None;
                }
            };

            let i = i as u32;
            let x = sheet.start_x + (i % sheet.columns) * sheet.sprite_width;
            let y = sheet.start_y + (i / sheet.columns) * sheet.sprite_height;
            let min = Vec2::new(x as f32, y as f32);
            let size = Vec2::new(sheet.sprite_width as f32, sheet.sprite_height as f32);

            Some((symbol, Rect::from_corners(min, min + size)))
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Branch {
    Infantry,
    Armor,
    Mortar,
}

impl Branch {
    /// Armor if a (known) member is embarked in a vehicle, mortar if one serves a crew weapon
    pub fn of<'a>(members: impl Iterator<Item = &'a Individual>) -> Self {
        let mut branch = Branch::Infantry;
        for member in members {
            if member.is_embarked() {
                return Branch::Armor;
            }
            if member.weapons.support.is_some() {
                branch = Branch::Mortar;
            }
        }
        branch
    }
}

/// A squad to display on a map
#[derive(Debug, Clone, PartialEq)]
pub struct SquadMark {
    pub squad: SquadIndex,
    pub position: WorldVec2,
    pub own: bool,
    pub branch: Branch,
    /// Opacity: opposite squads not seen anymore fade with time (see `IndividualTraces`)
    pub alpha: f32,
    pub status: SquadStatus,
    /// A member is suppressed (projectiles flew near it): symbol blinks
    pub under_fire: bool,
}

impl SquadMark {
    pub fn symbol_alpha(&self, seconds: f32) -> f32 {
        let off = (seconds * UNDER_FIRE_BLINK_HZ).fract() >= 0.5;
        match self.under_fire && off {
            true => self.alpha * UNDER_FIRE_BLINK_ALPHA,
            false => self.alpha,
        }
    }

    /// Color of the status bar under the symbol
    pub fn status_color(&self) -> Color {
        if !self.own {
            return Color::NONE;
        }

        let color = crate::ingame::hud::squads::status_color(&self.status);
        color.with_alpha(color.alpha() * self.alpha)
    }
}

pub fn squad_marks(world: &World, side: Side, see_all: bool) -> Vec<SquadMark> {
    let mut marks = own_squad_marks(world, side);
    marks.extend(opposite_squad_marks(world, side.opposite(), see_all));
    marks
}

fn branch(world: &World, members: &[oc_individual::IndividualIndex]) -> Branch {
    Branch::of(members.iter().filter_map(|i| world.individual(*i)))
}

/// True if an operational member is suppressed
fn under_fire(world: &World, members: &[oc_individual::IndividualIndex]) -> bool {
    members
        .iter()
        .any(|i| world.operational(*i) && world.individual(*i).is_some_and(|i| i.suppress.0 > 0.))
}

fn own_squad_marks(world: &World, side: Side) -> Vec<SquadMark> {
    let mut marks = vec![];

    for (i, squad) in world.side_squads(side) {
        if !squad
            .members
            .iter()
            .any(|m| world.member_operational(i, *m))
        {
            continue;
        }
        let_some!(position = world.squad_position(i, squad), continue);

        marks.push(SquadMark {
            squad: i,
            position,
            own: true,
            branch: branch(world, &squad.members),
            alpha: 1.,
            status: squad.status,
            under_fire: under_fire(world, &squad.members),
        });
    }

    marks
}

fn opposite_squad_marks(world: &World, side: Side, see_all: bool) -> Vec<SquadMark> {
    let mut marks = vec![];
    let now = Instant::now();

    for (i, squad) in world.side_squads(side) {
        let visible = squad
            .members
            .iter()
            .any(|m| world.member_operational(i, *m) && (see_all || world.individual_visible(*m)));
        if visible {
            let_some!(position = world.squad_position(i, squad), continue);
            marks.push(SquadMark {
                squad: i,
                position,
                own: false,
                branch: branch(world, &squad.members),
                alpha: 1.,
                status: squad.status,
                under_fire: false,
            });
            continue;
        }

        // Squad not visible anymore: show its most recent member trace, fading with time
        let trace = squad
            .members
            .iter()
            .filter_map(|i| world.traces.get(*i))
            .max_by_key(|trace| trace.last);
        if let Some(trace) = trace {
            marks.push(SquadMark {
                squad: i,
                position: trace.position,
                own: false,
                branch: branch(world, &squad.members),
                alpha: trace.freshness(now),
                status: squad.status,
                under_fire: false,
            });
        }
    }

    marks
}

#[cfg(test)]
mod tests {
    use oc_individual::IndividualIndex;
    use oc_individual::squad::Squad;
    use oc_mod::weapons::WeaponIndex;
    use oc_root::WorldConfig;
    use oc_root::geo::WorldVec3;

    use super::*;

    /// World knowing `squads` (not their individuals, like out of listened regions) and their
    /// positions with given operational members
    fn unlistened_world(squads: Vec<(Side, Vec<IndividualIndex>)>) -> World {
        let mut world = World::default();
        let region = oc_geo::region::WorldRegionIndex(0);
        for (i, (side, operational)) in squads.into_iter().enumerate() {
            let i = SquadIndex(i as u64);
            let members = vec![IndividualIndex(i.0 * 10), IndividualIndex(i.0 * 10 + 1)];
            let squad = Squad::fresh(side, members, WorldVec2::new(0., 0.));
            let position = WorldVec2::new(10. + i.0 as f32, 20.);
            world.squads.entry(region).or_default().insert(i, squad);
            world.all_squads.insert(
                i,
                oc_world::resume::SquadResume {
                    squad: i,
                    position,
                    operational,
                },
            );
        }
        world
    }

    #[test]
    fn own_squads_out_of_listened_regions_have_marks() {
        let world = unlistened_world(vec![(Side::A, vec![IndividualIndex(0)]), (Side::A, vec![])]);

        let marks = squad_marks(&world, Side::A, false);

        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].squad, SquadIndex(0));
        assert_eq!(marks[0].position, WorldVec2::new(10., 20.));
    }

    #[test]
    fn visible_opposite_squads_out_of_listened_regions_have_marks() {
        let world = unlistened_world(vec![(Side::B, vec![IndividualIndex(0)])]);

        assert!(squad_marks(&world, Side::A, false).is_empty());
        let marks = squad_marks(&world, Side::A, true);
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].position, WorldVec2::new(10., 20.));
    }

    fn sheet() -> SpriteSheet {
        SpriteSheet {
            start_x: 0,
            start_y: 0,
            columns: 3,
            sprite_width: 64,
            sprite_height: 32,
            sprites: ["friend_frame", "none", "enemy_armor", "echelon_squad"]
                .map(String::from)
                .to_vec(),
        }
    }

    fn individual() -> Individual {
        let w = WorldConfig::new(100, 100);
        Individual::fresh(&w, Side::A, WorldVec3::new(10., 10., 0.))
    }

    fn mark(own: bool, status: SquadStatus) -> SquadMark {
        SquadMark {
            squad: SquadIndex(0),
            position: WorldVec2::new(0., 0.),
            own,
            branch: Branch::Infantry,
            alpha: 1.,
            status,
            under_fire: false,
        }
    }

    #[test]
    fn under_fire_symbol_blinks() {
        // Given
        let mark = SquadMark {
            under_fire: true,
            ..mark(true, SquadStatus::Operational)
        };
        let half = 0.5 / UNDER_FIRE_BLINK_HZ;

        // Then
        assert_eq!(mark.symbol_alpha(0.), 1.);
        assert_eq!(mark.symbol_alpha(half * 1.5), UNDER_FIRE_BLINK_ALPHA);
        assert_eq!(mark.symbol_alpha(half * 2.5), 1.);
    }

    #[test]
    fn not_under_fire_symbol_does_not_blink() {
        let mark = mark(true, SquadStatus::Operational);
        let half = 0.5 / UNDER_FIRE_BLINK_HZ;
        assert_eq!(mark.symbol_alpha(half * 1.5), 1.);
    }

    #[test]
    fn own_squads_always_have_a_status_color() {
        for status in [
            SquadStatus::Operational,
            SquadStatus::Casualities,
            SquadStatus::PartiallyDestroyed,
            SquadStatus::Destroyed,
        ] {
            assert_ne!(mark(true, status).status_color(), Color::NONE);
        }
    }

    #[test]
    fn opposite_squads_have_no_status_color() {
        for status in [SquadStatus::PartiallyDestroyed, SquadStatus::Destroyed] {
            assert_eq!(mark(false, status).status_color(), Color::NONE);
        }
    }

    #[test]
    fn rects_follow_grid_rows_and_skip_none() {
        // When
        let rects = rects(&sheet());

        // Then
        assert_eq!(rects.len(), 3);
        assert_eq!(rects[&Symbol::FriendFrame], Rect::new(0., 0., 64., 32.));
        assert_eq!(rects[&Symbol::EnemyArmor], Rect::new(128., 0., 192., 32.));
        assert_eq!(rects[&Symbol::EchelonSquad], Rect::new(0., 32., 64., 64.));
    }

    #[test]
    fn unknown_sprite_names_are_ignored() {
        let sheet = SpriteSheet {
            sprites: ["unknown", "friend_frame"].map(String::from).to_vec(),
            ..sheet()
        };

        let rects = rects(&sheet);

        assert_eq!(rects.len(), 1);
        assert_eq!(rects[&Symbol::FriendFrame], Rect::new(64., 0., 128., 32.));
    }

    #[test]
    fn no_columns_sheet_has_no_rect() {
        let sheet = SpriteSheet {
            columns: 0,
            ..sheet()
        };
        assert!(rects(&sheet).is_empty());
    }

    #[test]
    fn squad_symbol_is_side_then_branch() {
        assert_eq!(
            Symbol::squad(true, Branch::Infantry),
            Symbol::FriendInfantry
        );
        assert_eq!(Symbol::squad(false, Branch::Armor), Symbol::EnemyArmor);
        assert_eq!(Symbol::squad(false, Branch::Mortar), Symbol::EnemyMortar);
    }

    #[test]
    fn symbols_parse_from_snake_case_names() {
        assert_eq!(
            "friend_mech_infantry".parse(),
            Ok(Symbol::FriendMechInfantry)
        );
        assert_eq!("equipment_at_rocket".parse(), Ok(Symbol::EquipmentAtRocket));
        assert!(EMPTY_SPRITE.parse::<Symbol>().is_err());
    }

    #[test]
    fn squad_without_vehicle_nor_crew_weapon_is_infantry() {
        let members = [individual(), individual()];
        assert_eq!(Branch::of(members.iter()), Branch::Infantry);
        assert_eq!(Branch::of([].iter()), Branch::Infantry);
    }

    #[test]
    fn squad_serving_a_crew_weapon_is_mortar() {
        // Given
        let mut gunner = individual();
        gunner.weapons.support = Some(oc_individual::Weapon::new(WeaponIndex(0), None, 0));

        // When
        let branch = Branch::of([individual(), gunner].iter());

        // Then
        assert_eq!(branch, Branch::Mortar);
    }
}
