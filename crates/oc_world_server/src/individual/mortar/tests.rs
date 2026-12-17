use oc_individual::{
    HandsGesture, Individual, IndividualIndex, Status, Weapon,
    behavior::{Behavior, Intent, MortarTarget},
    order::Order,
};
use oc_mod::vehicle::CrewRole;
use oc_mod::{Mod, magazine::MagazineIndex, nature::NatureIndex};
use oc_root::opacity::CumulatedOpacity;
use oc_root::{
    WorldConfig,
    geo::{WorldVec2, WorldVec3},
    physics::Meters,
    side::Side,
};
use oc_root::{inaccuracy::Inaccuracy, utils::Progress};
use oc_utils::d2::Direction;
use oc_vehicle::VehicleIndex;
use oc_world::visibility::Visibility;
use oc_world::{World, interior::Interior, tile::AlteredTile};
use tests::{individual::TestIndividual, squad::TestSquad, weapons::TestWeapons, world::TestWorld};

use super::mortar_scatter_radius;
use crate::{
    index::Indexes,
    individual::Processor,
    runner::update::{ExplosionOrigin, Update},
};

pub const GUNNER: IndividualIndex = IndividualIndex(0);
pub const ASSISTANT: IndividualIndex = IndividualIndex(1);

pub fn mod_() -> Mod {
    tests::world::mod_()
}

pub fn bomb(mod_: &Mod) -> MagazineIndex {
    mod_.magazines
        .iter()
        .find(|m| m.name() == "MortarBomb1")
        .unwrap()
        .index()
}

pub fn mortar(mod_: &Mod, filled: bool) -> Weapon {
    let builder = match filled {
        true => tests::weapons::TestWeapon::filled(mod_, "Mortar1"),
        false => tests::weapons::TestWeapon::not_filled(mod_, "Mortar1"),
    };
    builder.make()
}

/// Position `meters` east of the gunner (at 100, 100 pixels)
pub fn at(w: &WorldConfig, meters: f32) -> WorldVec3 {
    WorldVec3::new(100. + Meters(meters).pixels(w), 100., 0.)
}

/// Squad 0: gunner (with Mortar1) and assistant `assistant_meters` east of it, carrying
/// `assistant_bombs`. Extra individuals (other squads) can be appended by `extra`.
pub fn mortar_world(
    w: &WorldConfig,
    filled: bool,
    gunner_bombs: usize,
    assistant_meters: f32,
    assistant_bombs: usize,
    extra: Vec<Individual>,
) -> World {
    let mod_ = mod_();
    let gunner = TestIndividual::builder()
        .position(at(w, 0.))
        .weapons(
            TestWeapons::builder()
                .support(mortar(&mod_, filled))
                .build()
                .make(),
        )
        .magazines(vec![bomb(&mod_); gunner_bombs])
        .build()
        .make(w);
    let assistant = TestIndividual::builder()
        .position(at(w, assistant_meters))
        .magazines(vec![bomb(&mod_); assistant_bombs])
        .build()
        .make(w);
    let others: Vec<IndividualIndex> = (2..2 + extra.len())
        .map(|i| IndividualIndex(i as u64))
        .collect();
    let mut squads = vec![
        TestSquad::builder()
            .position(at(w, 0.).to_vec2())
            .members(vec![GUNNER, ASSISTANT])
            .build()
            .make(),
    ];
    for other in &others {
        squads.push(
            TestSquad::builder()
                .position(at(w, 0.).to_vec2())
                .members(vec![*other])
                .build()
                .make(),
        );
    }
    let individuals = [vec![gunner, assistant], extra].concat();
    TestWorld::builder()
        .individuals(individuals)
        .squads(squads)
        .build()
        .make(w)
}

pub fn enemy(w: &WorldConfig, meters: f32) -> Individual {
    TestIndividual::builder()
        .side(Side::B)
        .position(at(w, meters))
        .build()
        .make(w)
}

fn can_reload(world: &World, w: &WorldConfig) -> bool {
    let index = Indexes::new(world, w);
    let processor = Processor::new(world, &index, GUNNER);
    let gunner = world.individual(GUNNER);
    processor.can_reload_mortar(gunner, gunner.weapons.support.as_ref().unwrap())
}

#[test]
fn test_mortar_reload_takes_bomb_from_assistant() {
    let w = WorldConfig::new(100, 100);
    let world = mortar_world(&w, false, 0, 2.0, 1, vec![]);
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, GUNNER);
    let mod_ = mod_();

    let updates = processor.mortar_reloaded(world.individual(GUNNER));

    let mut weapons = world.individual(GUNNER).weapons.clone();
    weapons.support = Some(mortar(&mod_, true));
    assert_eq!(
        updates,
        vec![
            Update::UpdateIndividual(GUNNER, oc_individual::Update::SetWeapons(weapons)),
            Update::UpdateIndividual(ASSISTANT, oc_individual::Update::SetMagazines(vec![])),
        ]
    );
}

#[test]
fn test_mortar_no_reload_when_assistant_too_far() {
    let w = WorldConfig::new(100, 100);
    let world = mortar_world(&w, false, 0, 4.0, 1, vec![]);
    assert!(!can_reload(&world, &w));
}

#[test]
fn test_mortar_no_reload_when_assistant_dead() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, false, 0, 2.0, 1, vec![]);
    world.individual_mut(ASSISTANT).status = Status::Dead;
    assert!(!can_reload(&world, &w));
}

#[test]
fn test_mortar_reload_from_own_bombs_without_assistant() {
    let w = WorldConfig::new(100, 100);
    let world = mortar_world(&w, false, 1, 50.0, 0, vec![]);
    assert!(can_reload(&world, &w));
}

#[test]
fn test_mortar_filled_can_fire_without_assistant() {
    let w = WorldConfig::new(100, 100);
    let world = mortar_world(&w, true, 0, 50.0, 0, vec![]);
    assert!(can_reload(&world, &w));
}

fn gesture_of(world: &World, w: &WorldConfig) -> (oc_individual::Gesture, Vec<Update>) {
    let index = Indexes::new(world, w);
    let processor = Processor::new(world, &index, GUNNER);
    let target = MortarTarget::Position(at(w, 100.).to_vec2());
    processor.mortar_gesture(world.individual(GUNNER), &target)
}

fn with_hands(world: &mut World, hands: HandsGesture) {
    let gunner = world.individual_mut(GUNNER);
    gunner.gesture = gunner.gesture.clone().with_hands(hands);
}

fn deploy(world: &mut World) {
    world
        .individual_mut(GUNNER)
        .weapons
        .support
        .as_mut()
        .unwrap()
        .deployed = true;
}

fn set_weapons(updates: &[Update]) -> Option<&oc_individual::Weapons> {
    updates.iter().find_map(|update| match update {
        Update::UpdateIndividual(GUNNER, oc_individual::Update::SetWeapons(weapons)) => {
            Some(weapons)
        }
        _ => None,
    })
}

#[test]
fn test_mortar_begins_setup_when_not_deployed() {
    let w = WorldConfig::new(100, 100);
    let world = mortar_world(&w, true, 0, 2.0, 1, vec![]);
    let (gesture, _) = gesture_of(&world, &w);
    assert!(matches!(gesture.hands, HandsGesture::SettingUp(p) if p.0 > 0.0 && p.0 < 1.0));
}

#[test]
fn test_mortar_setup_finished_deploys_and_aims() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![]);
    set_setup(&mut world, Progress(0.99));

    let (gesture, updates) = gesture_of(&world, &w);

    assert_eq!(gesture.hands, HandsGesture::Aiming(Progress::ZERO));
    assert!(
        set_weapons(&updates)
            .unwrap()
            .support
            .as_ref()
            .unwrap()
            .deployed
    );
}

#[test]
fn test_mortar_deployed_skips_setup() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![]);
    deploy(&mut world);
    let (gesture, _) = gesture_of(&world, &w);
    assert_eq!(gesture.hands, HandsGesture::Aiming(Progress::ZERO));
}

#[test]
fn test_mortar_aiming_finished_schedules_explosion() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![]);
    deploy(&mut world);
    with_hands(&mut world, HandsGesture::Aiming(Progress(0.99)));

    let (gesture, updates) = gesture_of(&world, &w);

    assert_eq!(gesture.hands, HandsGesture::Idle);
    assert!(updates.iter().any(|update| matches!(
        update,
        Update::Schedule(_, explosion)
            if matches!(**explosion, Update::SpawnExplosion(_, _, ExplosionOrigin::Shell(_)))
    )));
    let support = set_weapons(&updates).unwrap().support.clone().unwrap();
    assert_eq!(support.filled, None);
    assert!(support.deployed);
}

#[test]
fn test_mortar_empty_deployed_reloads_from_assistant() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, false, 0, 2.0, 1, vec![]);
    deploy(&mut world);
    with_hands(&mut world, HandsGesture::Reloading(Progress(0.99)));

    let (gesture, updates) = gesture_of(&world, &w);

    assert_eq!(gesture.hands, HandsGesture::Aiming(Progress::ZERO));
    assert!(
        set_weapons(&updates)
            .unwrap()
            .support
            .as_ref()
            .unwrap()
            .filled
            .is_some()
    );
}

#[test]
fn test_mortar_scatter_grows_with_opacity() {
    let w = WorldConfig::new(100, 100);
    let inaccuracy = Inaccuracy(0.05);
    let clear = mortar_scatter_radius(&w, inaccuracy, Meters(100.), 0.5, 0.0);
    let opaque = mortar_scatter_radius(&w, inaccuracy, Meters(100.), 0.5, 1.5);
    let capped = mortar_scatter_radius(&w, inaccuracy, Meters(100.), 0.5, 10.0);
    assert!(opaque.0 > clear.0);
    assert_eq!(
        capped,
        mortar_scatter_radius(&w, inaccuracy, Meters(100.), 0.5, w.mortar_opacity_cap())
    );
}

#[test]
fn test_mortar_scatter_shrinks_with_experience() {
    let w = WorldConfig::new(100, 100);
    let inaccuracy = Inaccuracy(0.05);
    let rookie = mortar_scatter_radius(&w, inaccuracy, Meters(100.), 0.0, 0.0);
    let veteran = mortar_scatter_radius(&w, inaccuracy, Meters(100.), 1.0, 0.0);
    assert_eq!(rookie, Meters(5.0));
    assert!(veteran.0 < rookie.0);
}

#[test]
fn test_walk_undeploys_mortar() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![]);
    deploy(&mut world);
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, GUNNER);
    let gunner = world.individual(GUNNER);
    let situation = processor.situation(gunner);

    let (_, updates) = processor.gesture(gunner, &situation, &Behavior::Walk(Direction::EST, None));

    assert!(
        !set_weapons(&updates)
            .unwrap()
            .support
            .as_ref()
            .unwrap()
            .deployed
    );
}

pub const ENEMY: IndividualIndex = IndividualIndex(2);
const FRIEND: IndividualIndex = IndividualIndex(3);

#[cfg(not(feature = "debug"))]
fn visible() -> Visibility {
    Visibility::new(true, CumulatedOpacity(0.))
}

#[cfg(feature = "debug")]
fn visible() -> Visibility {
    Visibility::new(true, CumulatedOpacity(0.), vec![])
}

/// `watcher` sees `target` (and only it) in a world of `count` individuals
fn sees(world: &mut World, count: usize, watcher: IndividualIndex, target: IndividualIndex) {
    let mut values = vec![vec![Visibility::default(); count]; count];
    values[watcher.0 as usize][target.0 as usize] = visible();
    *world.visibilities.values_mut() = values;
}

fn decide(world: &World, w: &WorldConfig) -> Intent {
    let index = Indexes::new(world, w);
    let processor = Processor::new(world, &index, GUNNER);
    let gunner = world.individual(GUNNER);
    let situation = processor.situation(gunner);
    processor.decide_for(gunner, &situation)
}

#[test]
fn test_mortar_auto_target_far_enemy_seen_by_squad() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![enemy(&w, 100.)]);
    sees(&mut world, 3, ASSISTANT, ENEMY);
    assert_eq!(
        decide(&world, &w),
        Intent::Mortar(MortarTarget::Individual(ENEMY))
    );
}

#[test]
fn test_mortar_ignores_embarked_enemy() {
    let w = WorldConfig::new(100, 100);
    let mut embarked = enemy(&w, 100.);
    embarked.embarked = Some((VehicleIndex(0), CrewRole::Driver));
    let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![embarked]);
    sees(&mut world, 3, ASSISTANT, ENEMY);
    assert!(!matches!(decide(&world, &w), Intent::Mortar(_)));
}

/// Gunner inside an interior (its roof is opened if `broken`)
fn indoor(world: &mut World, broken: bool) {
    let around = |dx: f32, dy: f32| WorldVec2::new(100. + dx, 100. + dy);
    let points = vec![
        around(-10., -10.),
        around(10., -10.),
        around(10., 10.),
        around(-10., 10.),
    ];
    world.interiors = vec![Interior::new(0, points[0], points, 0., 0., None)];
    if broken {
        let tile = world.individual(GUNNER).tile;
        let altered = AlteredTile::new(tile, NatureIndex(0));
        world.altered_tiles[tile.0 as usize] = Some(altered);
    }
}

#[test]
fn test_mortar_refused_indoor() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![enemy(&w, 100.)]);
    sees(&mut world, 3, ASSISTANT, ENEMY);
    indoor(&mut world, false);

    assert!(!matches!(decide(&world, &w), Intent::Mortar(_)));
    for order in [
        Order::Engage(ENEMY),
        Order::Suppress(at(&w, 100.).to_vec2()),
    ] {
        world.individual_mut(GUNNER).orders = vec![order];
        assert!(!matches!(decide(&world, &w), Intent::Mortar(_)));
    }
}

#[test]
fn test_mortar_fires_through_broken_roof() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![enemy(&w, 100.)]);
    sees(&mut world, 3, ASSISTANT, ENEMY);
    indoor(&mut world, true);

    assert!(matches!(decide(&world, &w), Intent::Mortar(_)));
}

#[test]
fn test_mortar_under_min_range_uses_primary() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![enemy(&w, 5.)]);
    world.individual_mut(GUNNER).weapons.primary =
        Some(tests::weapons::TestWeapon::filled(&mod_(), "Weapon1").make());
    deploy(&mut world);
    sees(&mut world, 3, GUNNER, ENEMY);
    assert_eq!(decide(&world, &w), Intent::Engage(ENEMY));
    assert!(
        world
            .individual(GUNNER)
            .weapons
            .support
            .as_ref()
            .unwrap()
            .deployed
    );
}

#[test]
fn test_mortar_auto_refused_near_friend() {
    let w = WorldConfig::new(100, 100);
    let friend = TestIndividual::builder()
        .position(at(&w, 97.))
        .build()
        .make(&w);
    let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![enemy(&w, 100.), friend]);
    sees(&mut world, 4, ASSISTANT, ENEMY);
    assert!(!matches!(decide(&world, &w), Intent::Mortar(_)));
}

#[test]
fn test_mortar_suppress_order_ignores_friend_guard() {
    let w = WorldConfig::new(100, 100);
    let friend = TestIndividual::builder()
        .position(at(&w, 97.))
        .build()
        .make(&w);
    let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![enemy(&w, 100.), friend]);
    let position = at(&w, 100.).to_vec2();
    world.individual_mut(GUNNER).orders = vec![Order::Suppress(position)];
    assert_eq!(
        decide(&world, &w),
        Intent::Mortar(MortarTarget::Position(position))
    );
    let _ = FRIEND;
}

#[test]
fn test_mortar_engage_order_fires_on_not_visible_target() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![enemy(&w, 100.)]);
    world.individual_mut(GUNNER).orders = vec![Order::Engage(ENEMY)];
    assert_eq!(
        decide(&world, &w),
        Intent::Mortar(MortarTarget::Individual(ENEMY))
    );
}

#[test]
fn test_mortar_not_used_without_reload_possibility() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, false, 0, 2.0, 0, vec![enemy(&w, 100.)]);
    sees(&mut world, 3, ASSISTANT, ENEMY);
    assert!(!matches!(decide(&world, &w), Intent::Mortar(_)));
}

fn assistant_orders(world: &World, w: &WorldConfig) -> Option<Vec<Order>> {
    let index = Indexes::new(world, w);
    let processor = Processor::new(world, &index, GUNNER);
    processor
        .distribute()
        .into_iter()
        .find_map(|update| match update {
            Update::UpdateIndividual(ASSISTANT, oc_individual::Update::SetOrders(orders)) => {
                Some(orders)
            }
            _ => None,
        })
}

fn place(world: &World, w: &WorldConfig) -> oc_root::geo::WorldVec2 {
    let index = Indexes::new(world, w);
    let processor = Processor::new(world, &index, GUNNER);
    processor.mortar_assistant_place(world.individual(GUNNER))
}

#[test]
fn test_distribute_assistant_moves_to_deployed_gunner() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, true, 0, 20.0, 1, vec![]);
    deploy(&mut world);
    let place = place(&world, &w);

    assert_eq!(
        assistant_orders(&world, &w),
        Some(vec![Order::MoveTo(place)])
    );
    let gunner = world.individual(GUNNER).position.to_vec2();
    let behind = Meters::from_pixels(gunner.distance(place), &w);
    assert!((behind.0 - 2.0).abs() < 0.01, "{behind:?}");
}

#[test]
fn test_distribute_assistant_sneaks_when_threatened() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, true, 0, 20.0, 1, vec![]);
    deploy(&mut world);
    world.individual_mut(ASSISTANT).suppress = oc_root::behavior::Suppress(0.5);
    let place = place(&world, &w);

    assert_eq!(
        assistant_orders(&world, &w),
        Some(vec![Order::SneakTo(place)])
    );
}

#[test]
fn test_distribute_assistant_defends_when_near_gunner() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![]);
    deploy(&mut world);
    let direction = world.individual(GUNNER).gesture.direction();

    assert_eq!(
        assistant_orders(&world, &w),
        Some(vec![Order::Defend(direction)])
    );
}

#[test]
fn test_distribute_assistant_follows_formation_when_gunner_not_serving() {
    let w = WorldConfig::new(100, 100);
    let world = mortar_world(&w, true, 0, 20.0, 1, vec![]);
    let place = place(&world, &w);

    assert_ne!(
        assistant_orders(&world, &w),
        Some(vec![Order::MoveTo(place)])
    );
}

#[test]
fn test_mortar_used_while_far_assistant_joins() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, false, 0, 20.0, 1, vec![enemy(&w, 100.)]);
    sees(&mut world, 3, GUNNER, ENEMY);
    assert_eq!(
        decide(&world, &w),
        Intent::Mortar(MortarTarget::Individual(ENEMY))
    );
}

fn set_setup(world: &mut World, progress: Progress) {
    world
        .individual_mut(GUNNER)
        .weapons
        .support
        .as_mut()
        .unwrap()
        .setup = progress;
}

#[test]
fn test_mortar_setup_progress_kept_after_other_gesture() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![]);
    // Setup half done, then hands changed by another behavior (target briefly not visible)
    set_setup(&mut world, Progress(0.2));
    with_hands(&mut world, HandsGesture::Idle);

    let (gesture, updates) = gesture_of(&world, &w);

    let HandsGesture::SettingUp(progress) = gesture.hands else {
        panic!("{:?}", gesture.hands);
    };
    assert!(progress.0 > 0.2 && progress.0 < 1.0, "{progress:?}");
    let support = set_weapons(&updates).unwrap().support.clone().unwrap();
    assert_eq!(support.setup, progress);
    assert!(!support.deployed);
}

#[test]
fn test_walk_resets_mortar_setup_progress() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![]);
    set_setup(&mut world, Progress(0.5));
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, GUNNER);
    let gunner = world.individual(GUNNER);
    let situation = processor.situation(gunner);

    let (_, updates) = processor.gesture(gunner, &situation, &Behavior::Walk(Direction::EST, None));

    let support = set_weapons(&updates).unwrap().support.clone().unwrap();
    assert_eq!(support.setup, Progress::ZERO);
}

#[test]
fn test_distribute_assistant_keeps_order_to_near_place() {
    let w = WorldConfig::new(100, 100);
    let mut world = mortar_world(&w, true, 0, 20.0, 1, vec![]);
    deploy(&mut world);
    let place = place(&world, &w);
    // Gunner direction slightly changed since the assistant received its order
    let near = oc_root::geo::WorldVec2::new(place.x + Meters(0.5).pixels(&w), place.y);
    world.individual_mut(ASSISTANT).orders = vec![Order::MoveTo(near)];

    assert_eq!(assistant_orders(&world, &w), None);
}
