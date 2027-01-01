use oc_root::physics::Meters;
use std::assert_matches;

use oc_individual::{
    BodyGesture, Gesture, HandsGesture, Individual, IndividualIndex, Status, Weapon, Weapons,
    behavior::{Behavior, Intent, MovePath},
    order::Order,
    squad::SquadIndex,
};
use oc_mod::{
    Mod,
    ammunition::AmmunitionIndex,
    grenade::{GrenadeIndex, GrenadeNature},
    magazine::MagazineIndex,
    weapons::WeaponIndex,
};
use oc_root::{
    WorldConfig,
    geo::{WorldVec2, WorldVec3},
    opacity::CumulatedOpacity,
    physics::Seconds,
    utils::{Frequency, Progress},
};
use oc_utils::d2::Direction;
use oc_world::{World, visibility::Visibility};

use crate::{
    index::Indexes,
    individual::{Processor, gesture::progress_, situation::Situation},
    runner::update::{ExplosionOrigin, Update},
};
use tests::{
    individual::TestIndividual,
    squad::TestSquad,
    utils::workspace_root,
    weapons::{TestWeapon, TestWeapons},
    world::TestWorld,
};

const MOD: &str = "mods/tests1";
const FRAG_GRENADE: GrenadeIndex = GrenadeIndex(0);
const SMOKE_GRENADE: GrenadeIndex = GrenadeIndex(1);

#[test]
fn test_progress_from_zero_not_finished_1hz() {
    // Given
    let tick = Frequency::new(1.0);
    let progress = Progress::ZERO;
    let total = Seconds(2.0);

    // When
    let (progress, lag) = progress_(tick, progress, total);

    // Then
    assert_eq!(progress, Progress(0.5));
    assert_eq!(lag, tick.interval());
}

#[test]
fn test_progress_from_half_finished_1hz() {
    // Given
    let tick = Frequency::new(1.0);
    let progress = Progress(0.5);
    let total = Seconds(2.0);

    // When
    let (progress, lag) = progress_(tick, progress, total);

    // Then
    assert_eq!(progress, Progress::DONE);
    assert_eq!(lag, tick.interval());
}

#[test]
fn test_progress_finished_with_exceedance_1hz() {
    // Given
    let tick = Frequency::new(1.0);
    let progress = Progress(0.99);
    let total = Seconds(2.0);

    // When
    let (progress, lag) = progress_(tick, progress, total);

    // Then
    assert_eq!(progress, Progress::DONE);
    assert!((lag.as_secs_f32() - 0.02).abs() < 1e-4, "{lag:?}");
}

// Test orders distribution when squad own move to order
#[test]
fn test_distribute_move() {
    // Given
    let w = WorldConfig::new(100, 100)
        .with_formation_tiles_between_positions(2)
        .with_geo_pixels_per_tile(5);
    // test parameters (assume individual are all Idle in EST direction)
    let individual_1_position = WorldVec3::new(100., 100., 0.);
    let individual_2_position = WorldVec3::new(90., 110., 0.);
    let squad_position = individual_1_position.to_vec2();
    let move_to_position = WorldVec2::new(150., 100.);
    let move_to_order = Order::MoveTo(move_to_position);
    // expected
    let expected_individual_1_move_to_position = WorldVec2::new(150., 100.);
    let expected_individual_2_move_to_position = WorldVec2::new(150., 110.);

    let world = two_individuals_world(
        &w,
        individual_1_position,
        individual_2_position,
        squad_position,
        vec![move_to_order],
    );
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 0.into());

    // When
    let updates = processor.step();

    // Then
    assert!(updates.contains(&Update::UpdateIndividual(
        IndividualIndex(0),
        oc_individual::Update::SetOrders(vec![Order::MoveTo(
            expected_individual_1_move_to_position
        )])
    )));
    assert!(updates.contains(&Update::UpdateIndividual(
        IndividualIndex(1),
        oc_individual::Update::SetOrders(vec![Order::MoveTo(
            expected_individual_2_move_to_position
        )])
    )));
}

// A dead first member replaced by another leader: the other living members still receive the
// squad move order (they kept no order and stayed in place)
#[test]
fn test_distribute_move_after_first_member_death() {
    // Given
    let w = WorldConfig::new(100, 100)
        .with_formation_tiles_between_positions(2)
        .with_geo_pixels_per_tile(5);
    let individual = |position: WorldVec3| {
        TestIndividual::builder()
            .position(position)
            .gesture(Gesture::body(BodyGesture::StandUp(Direction::EST)))
            .behavior(Behavior::Idle(Direction::EST))
            .intent(Intent::Idle(Direction::EST))
            .build()
            .make(&w)
    };
    let mut dead = individual(WorldVec3::new(80., 100., 0.));
    dead.status = Status::Dead;
    let leader = individual(WorldVec3::new(100., 100., 0.));
    let member = individual(WorldVec3::new(90., 110., 0.));
    let move_to = Order::MoveTo(WorldVec2::new(150., 100.));
    let squad = TestSquad::builder()
        .position(WorldVec2::new(100., 100.))
        .members(vec![0.into(), 1.into(), 2.into()])
        .orders(vec![move_to])
        .build()
        .make()
        .with_leader(1.into())
        .with_actives(2);
    let world = TestWorld::builder()
        .individuals(vec![dead, leader, member])
        .squads(vec![squad])
        .build()
        .make(&w);
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 1.into());

    // When
    let updates = processor.step();

    // Then
    assert!(updates.iter().any(|u| matches!(
        u,
        Update::UpdateIndividual(IndividualIndex(2), oc_individual::Update::SetOrders(orders))
            if matches!(orders.as_slice(), [Order::MoveTo(_)])
    )));
    assert!(!updates.iter().any(|u| matches!(
        u,
        Update::UpdateIndividual(IndividualIndex(0), oc_individual::Update::SetOrders(_))
    )));
}

#[test]
fn test_places_cached_when_leader_same_tile() {
    // Given: a defending squad (formation places must permit to fire, which is expensive)
    let w = WorldConfig::new(100, 100)
        .with_formation_tiles_between_positions(2)
        .with_geo_pixels_per_tile(5);
    let order = Order::Defend(Direction::EST);
    let world = two_individuals_world(
        &w,
        WorldVec3::new(100., 100., 0.),
        WorldVec3::new(90., 110., 0.),
        WorldVec2::new(100., 100.),
        vec![order.clone()],
    );
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 0.into());
    let computations = crate::individual::distribute::fireable_computations;
    let places = |x: f32| processor.order_formation_places(WorldVec3::new(x, 100., 0.), &order);
    let before = computations();

    // When / Then: computed once
    let first = places(100.);
    assert_eq!(computations(), before + 1);
    // When / Then: leader moved 1 pixel, on the same tile: reused
    assert_eq!(places(101.), first);
    assert_eq!(computations(), before + 1);
    // When / Then: leader moved to the next tile: recomputed
    places(105.);
    assert_eq!(computations(), before + 2);
}

// Test orders distribution when squad have no order and squad member not at correct place
#[test]
fn test_distribute_idle() {
    // Given
    let w = WorldConfig::new(100, 100)
        .with_formation_tiles_between_positions(2)
        .with_geo_pixels_per_tile(5);
    // test parameters (assume individual are all Idle in EST direction)
    let individual_1_position = WorldVec3::new(100., 100., 0.);
    let individual_2_position = WorldVec3::new(90., 110., 0.);
    let squad_position = individual_1_position.to_vec2();
    // expected
    let expected_individual_2_move_to_position = WorldVec2::new(100., 110.);

    let world = two_individuals_world(
        &w,
        individual_1_position,
        individual_2_position,
        squad_position,
        vec![],
    );
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 0.into());

    // When
    let updates = processor.step();

    // Then
    assert!(updates.contains(&Update::UpdateIndividual(
        IndividualIndex(1),
        oc_individual::Update::SetOrders(vec![Order::MoveTo(
            expected_individual_2_move_to_position
        )])
    )),);
}

// Test update when individual have no order
#[test]
fn test_idle() {
    // Given
    let w = WorldConfig::new(100, 100)
        .with_formation_tiles_between_positions(2)
        .with_geo_pixels_per_tile(5);
    // test parameters (assume individual are all Idle in EST direction)
    let position = WorldVec3::new(100., 100., 0.);

    let world = one_individual_world(&w, position, vec![]);
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 0.into());

    // When
    let updates = processor.step();

    // Then
    assert_eq!(updates, vec![]);
}

// Test update when individual have idle order in other direction than current
#[test]
fn test_idle_order() {
    // Given
    let w = WorldConfig::new(100, 100)
        .with_formation_tiles_between_positions(2)
        .with_geo_pixels_per_tile(5);
    // test parameters (assume individual are all Idle in EST direction)
    let position = WorldVec3::new(100., 100., 0.);

    let mut world = one_individual_world(&w, position, vec![Order::Idle]);
    let index = Indexes::new(&world, &w);

    // When-Then
    {
        let processor = Processor::new(&world, &index, 0.into());
        let updates = processor.step();
        assert!(updates.contains(&Update::UpdateIndividual(
            IndividualIndex(0),
            oc_individual::Update::SetOrders(vec![Order::Idle])
        )));
    }

    // When-Then
    world.individuals[0].orders = vec![Order::Idle];
    let processor = Processor::new(&world, &index, 0.into());
    let updates = processor.step();
    assert!(updates.contains(&Update::UpdateIndividual(
        IndividualIndex(0),
        oc_individual::Update::Accomplished
    )));
    assert!(updates.contains(&Update::UpdateIndividual(
        IndividualIndex(0),
        oc_individual::Update::SetIntent(Intent::Idle(Direction::EST))
    )));
    assert!(updates.contains(&Update::UpdateSquad(
        SquadIndex(0),
        oc_individual::squad::Update::Accomplished
    )));
    assert!(updates.contains(&Update::UpdateSquad(
        SquadIndex(0),
        oc_individual::squad::Update::SetOrders(vec![])
    )));
}

fn engage_test_gesture(
    w: WorldConfig,
    setup_individual: impl FnOnce(&mut Individual),
) -> (Gesture, Vec<Update>) {
    // Given
    let position1 = WorldVec3::new(100., 100., 0.);
    let position2 = WorldVec3::new(100., 200., 0.);
    let mut world = one_vs_one_individual_world(
        &w,
        position1,
        position2,
        vec![Order::Idle],
        vec![Order::Idle],
    );
    setup_individual(world.individual_mut(IndividualIndex(0)));
    *world.visibilities.values_mut() = vec![
        vec![
            #[cfg(not(feature = "debug"))]
            Visibility::new(true, CumulatedOpacity(0.)),
            #[cfg(not(feature = "debug"))]
            Visibility::new(true, CumulatedOpacity(0.)),
            #[cfg(feature = "debug")]
            Visibility::new(true, CumulatedOpacity(0.), vec![]),
            #[cfg(feature = "debug")]
            Visibility::new(true, CumulatedOpacity(0.), vec![]),
        ],
        vec![
            #[cfg(not(feature = "debug"))]
            Visibility::new(true, CumulatedOpacity(0.)),
            #[cfg(not(feature = "debug"))]
            Visibility::new(true, CumulatedOpacity(0.)),
            #[cfg(feature = "debug")]
            Visibility::new(true, CumulatedOpacity(0.), vec![]),
            #[cfg(feature = "debug")]
            Visibility::new(true, CumulatedOpacity(0.), vec![]),
        ],
    ];
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 0.into());
    let individual1 = world.individual(IndividualIndex(0));
    let situation = processor.situation(individual1).clone();
    // When
    processor.engage_gesture(individual1, &situation, IndividualIndex(1))
}

#[test]
fn test_engage_begin() {
    // When-Then
    let mod_ = Mod::load(&workspace_root().join(MOD), None).unwrap();
    let w = WorldConfig::new(100, 100);
    let gesture = engage_test_gesture(w, |individual1| {
        *individual1 = individual1.clone().with_weapons(
            TestWeapons::builder()
                .primary(TestWeapon::filled(&mod_, "Weapon1").make())
                .build()
                .make(),
        );
    });

    // Then
    assert_eq!(gesture.0.hands, HandsGesture::Aiming(Progress::ZERO));
    assert_eq!(gesture.1, vec![]);
}

#[test]
fn test_engage_aiming_progress() {
    // When-Then
    let mod_ = Mod::load(&workspace_root().join(MOD), None).unwrap();
    let w = WorldConfig::new(100, 100)
        // 10 tick per seconds
        // (must be configured as it) 1.0 seconds to aim "Weapon1"
        .with_individual_tick(Frequency::new(10.0));
    let gesture = engage_test_gesture(w, |individual1| {
        individual1.gesture = individual1
            .gesture
            .clone()
            .with_hands(HandsGesture::Aiming(Progress::ZERO));
        *individual1 = individual1.clone().with_weapons(
            TestWeapons::builder()
                .primary(TestWeapon::filled(&mod_, "Weapon1").make())
                .build()
                .make(),
        );
    });

    // Then
    // One tick (0.1s) of a ~1.5s aim (1.0s for "Weapon1" with individual and body factors)
    let HandsGesture::Aiming(progress) = gesture.0.hands else {
        panic!("must be aiming: {:?}", gesture.0.hands);
    };
    assert!((progress.0 - 0.0668).abs() < 0.001, "{progress:?}");
    assert_eq!(gesture.1, vec![]);
}

#[test]
fn test_engage_aiming_finished() {
    // When-Then
    let mod_ = Mod::load(&workspace_root().join(MOD), None).unwrap();
    let w = WorldConfig::new(100, 100).with_individual_tick(Frequency::new(1.0));
    let gesture = engage_test_gesture(w, |individual1| {
        individual1.gesture = individual1
            .gesture
            .clone()
            .with_hands(HandsGesture::Aiming(Progress(0.99)));
        *individual1 = individual1.clone().with_weapons(
            TestWeapons::builder()
                .primary(TestWeapon::filled(&mod_, "Weapon1").make())
                .build()
                .make(),
        );
    });

    // Then
    assert_eq!(gesture.0.hands, HandsGesture::Idle);
    assert_eq!(gesture.1.len(), 2);
    assert_matches!(gesture.1[0], Update::SpawnProjectiles(_));
    let Update::SpawnProjectiles(_spawn) = &gesture.1[0] else {
        panic!("Spawn nature must be tested line before");
    };
    assert_eq!(
        gesture.1[1],
        Update::UpdateIndividual(
            IndividualIndex(0),
            oc_individual::Update::SetWeapons(Weapons {
                primary: Some(Weapon {
                    i: WeaponIndex(0),
                    filled: Some((MagazineIndex(0), AmmunitionIndex(0))),
                    filled_count: 4,
                    deployed: false,
                    setup: Progress::ZERO
                }),
                anti_tank: None,
                support: None,
                grenades: vec![],
            })
        )
    );
}

#[test]
fn test_engage_reload_finished() {
    // When-Then
    let mod_ = Mod::load(&workspace_root().join(MOD), None).unwrap();
    let w = WorldConfig::new(100, 100);
    let gesture = engage_test_gesture(w, |individual1| {
        individual1.gesture = individual1
            .gesture
            .clone()
            .with_hands(HandsGesture::Reloading(Progress(0.99)));
        *individual1 = individual1.clone().with_weapons(
            TestWeapons::builder()
                .primary(TestWeapon::not_filled(&mod_, "Weapon1").make())
                .build()
                .make(),
        );
        individual1.magazines = vec![MagazineIndex(0)];
    });

    // Then
    assert_eq!(gesture.0.hands, HandsGesture::Aiming(Progress::ZERO));
    assert_eq!(
        gesture.1,
        vec![
            Update::UpdateIndividual(
                IndividualIndex(0),
                oc_individual::Update::SetWeapons(Weapons {
                    primary: Some(Weapon {
                        i: WeaponIndex(0),
                        filled: Some((MagazineIndex(0), AmmunitionIndex(0))),
                        filled_count: 5,
                        deployed: false,
                        setup: Progress::ZERO
                    }),
                    anti_tank: None,
                    support: None,
                    grenades: vec![],
                })
            ),
            Update::UpdateIndividual(
                IndividualIndex(0),
                oc_individual::Update::SetMagazines(vec![])
            )
        ]
    );
}

#[test]
fn test_engage_reload_start_with_compatible_magazine() {
    // Given
    let mod_ = Mod::load(&workspace_root().join(MOD), None).unwrap();
    let w = WorldConfig::new(100, 100);

    // When
    let gesture = engage_test_gesture(w, |individual1| {
        *individual1 = individual1.clone().with_weapons(
            TestWeapons::builder()
                .primary(TestWeapon::not_filled(&mod_, "Weapon1").make())
                .build()
                .make(),
        );
        individual1.magazines = vec![MagazineIndex(1), MagazineIndex(0)];
    });

    // Then
    assert_eq!(gesture.0.hands, HandsGesture::Reloading(Progress::ZERO));
}

#[test]
fn test_engage_reload_not_started_without_compatible_magazine() {
    // Given
    let mod_ = Mod::load(&workspace_root().join(MOD), None).unwrap();
    let w = WorldConfig::new(100, 100);

    // When
    let gesture = engage_test_gesture(w, |individual1| {
        *individual1 = individual1.clone().with_weapons(
            TestWeapons::builder()
                .primary(TestWeapon::not_filled(&mod_, "Weapon1").make())
                .build()
                .make(),
        );
        individual1.magazines = vec![MagazineIndex(1)];
    });

    // Then
    assert_eq!(gesture.0.hands, HandsGesture::Idle);
    assert_eq!(gesture.1, vec![]);
}

#[test]
fn test_engage_reload_finished_uses_compatible_magazine_only() {
    // Given
    let mod_ = Mod::load(&workspace_root().join(MOD), None).unwrap();
    let w = WorldConfig::new(100, 100);

    // When
    let gesture = engage_test_gesture(w, |individual1| {
        individual1.gesture = individual1
            .gesture
            .clone()
            .with_hands(HandsGesture::Reloading(Progress(0.99)));
        *individual1 = individual1.clone().with_weapons(
            TestWeapons::builder()
                .primary(TestWeapon::not_filled(&mod_, "Weapon1").make())
                .build()
                .make(),
        );
        individual1.magazines = vec![MagazineIndex(1), MagazineIndex(0), MagazineIndex(1)];
    });

    // Then
    assert_eq!(gesture.0.hands, HandsGesture::Aiming(Progress::ZERO));
    assert_eq!(
        gesture.1,
        vec![
            Update::UpdateIndividual(
                IndividualIndex(0),
                oc_individual::Update::SetWeapons(Weapons {
                    primary: Some(Weapon {
                        i: WeaponIndex(0),
                        filled: Some((MagazineIndex(0), AmmunitionIndex(0))),
                        filled_count: 5,
                        deployed: false,
                        setup: Progress::ZERO
                    }),
                    anti_tank: None,
                    support: None,
                    grenades: vec![],
                })
            ),
            Update::UpdateIndividual(
                IndividualIndex(0),
                oc_individual::Update::SetMagazines(vec![MagazineIndex(1), MagazineIndex(1)])
            )
        ]
    );
}

#[test]
fn test_engage_reload_finished_without_compatible_magazine_changes_nothing() {
    // Given
    let mod_ = Mod::load(&workspace_root().join(MOD), None).unwrap();
    let w = WorldConfig::new(100, 100);

    // When
    let gesture = engage_test_gesture(w, |individual1| {
        individual1.gesture = individual1
            .gesture
            .clone()
            .with_hands(HandsGesture::Reloading(Progress(0.99)));
        *individual1 = individual1.clone().with_weapons(
            TestWeapons::builder()
                .primary(TestWeapon::not_filled(&mod_, "Weapon1").make())
                .build()
                .make(),
        );
        individual1.magazines = vec![MagazineIndex(1)];
    });

    // Then
    assert_eq!(gesture.1, vec![]);
}

// Refactored function which generate a world with one squad with two members.
// Both individuals Idle in EST direction.
fn two_individuals_world(
    w: &WorldConfig,
    individual_1_position: WorldVec3,
    individual_2_position: WorldVec3,
    squad_position: WorldVec2,
    squad_orders: Vec<Order>,
) -> World {
    let individual1 = TestIndividual::builder();
    let individual1 = individual1.position(individual_1_position);
    let individual1 = individual1
        .gesture(Gesture::body(BodyGesture::StandUp(Direction::EST))) // Gesture & Behavior & Intent are important
        .behavior(Behavior::Idle(Direction::EST)) // to conditionate the .step() response
        .intent(Intent::Idle(Direction::EST));
    let individual1 = individual1.build().make(w);
    let individual2 = TestIndividual::builder();
    let individual2 = individual2.position(individual_2_position);
    let individual2 = individual2
        .gesture(Gesture::body(BodyGesture::StandUp(Direction::EST))) // Gesture & Behavior & Intent are important
        .behavior(Behavior::Idle(Direction::EST)) // to conditionate the .step() response
        .intent(Intent::Idle(Direction::EST));
    let individual2 = individual2.build().make(w);

    let squad = TestSquad::builder();
    let squad = squad.position(squad_position);
    let squad = squad.members(vec![0.into(), 1.into()]);
    let squad = squad.orders(squad_orders);
    let squad = squad.build().make();

    let world = TestWorld::builder();
    let world = world.individuals(vec![individual1, individual2]);
    let world = world.squads(vec![squad]);

    world.build().make(w)
}

// Refactored function which generate a world with one squad with one member.
// Individuals Idle in EST direction.
fn one_individual_world(w: &WorldConfig, position: WorldVec3, orders: Vec<Order>) -> World {
    let individual = TestIndividual::builder();
    let individual = individual.position(position);
    let individual = individual
        .gesture(Gesture::body(BodyGesture::StandUp(Direction::EST))) // Gesture & Behavior & Intent are important
        .behavior(Behavior::Idle(Direction::EST)) // to conditionate the .step() response
        .intent(Intent::Idle(Direction::EST));
    let individual = individual.build().make(w);

    let squad = TestSquad::builder();
    let squad = squad.position(position.to_vec2());
    let squad = squad.members(vec![0.into()]);
    let squad = squad.orders(orders);
    let squad = squad.build().make();

    let world = TestWorld::builder();
    let world = world.individuals(vec![individual]);
    let world = world.squads(vec![squad]);

    world.build().make(w)
}

// Refactored function which generate a world with one squad with one member.
// Individuals Idle in EST direction.
fn one_vs_one_individual_world(
    w: &WorldConfig,
    position1: WorldVec3,
    position2: WorldVec3,
    orders1: Vec<Order>,
    orders2: Vec<Order>,
) -> World {
    let individual1 = TestIndividual::builder();
    let individual1 = individual1.position(position1);
    let individual1 = individual1
        .gesture(Gesture::body(BodyGesture::StandUp(Direction::EST))) // Gesture & Behavior & Intent are important
        .behavior(Behavior::Idle(Direction::EST)) // to conditionate the .step() response
        .intent(Intent::Idle(Direction::EST));
    let individual1 = individual1.build().make(w);

    let squad1 = TestSquad::builder();
    let squad1 = squad1.position(position1.to_vec2());
    let squad1 = squad1.members(vec![0.into()]);
    let squad1 = squad1.orders(orders1);
    let squad1 = squad1.build().make();

    let individual2 = TestIndividual::builder();
    let individual2 = individual2.position(position2);
    let individual2 = individual2
        .gesture(Gesture::body(BodyGesture::StandUp(Direction::EST))) // Gesture & Behavior & Intent are important
        .behavior(Behavior::Idle(Direction::EST)) // to conditionate the .step() response
        .intent(Intent::Idle(Direction::EST));
    let individual2 = individual2.build().make(w);

    let squad2 = TestSquad::builder();
    let squad2 = squad2.position(position2.to_vec2());
    let squad2 = squad2.members(vec![1.into()]);
    let squad2 = squad2.orders(orders2);
    let squad2 = squad2.build().make();

    let world = TestWorld::builder();
    let world = world.individuals(vec![individual1, individual2]);
    let world = world.squads(vec![squad1, squad2]);

    world.build().make(w)
}

#[cfg(not(feature = "debug"))]
fn visible_visibility() -> Visibility {
    Visibility::new(true, CumulatedOpacity(0.))
}

#[cfg(feature = "debug")]
fn visible_visibility() -> Visibility {
    Visibility::new(true, CumulatedOpacity(0.), vec![])
}

fn resolve_defend_order_result(
    initial_intent: Intent,
    target_status: Status,
    target_visible: bool,
) -> Intent {
    let w = WorldConfig::new(100, 100);
    let position1 = WorldVec3::new(100., 100., 0.);
    let position2 = WorldVec3::new(100., 200., 0.);
    let mut world = one_vs_one_individual_world(
        &w,
        position1,
        position2,
        vec![Order::Defend(Direction::EST)],
        vec![Order::Idle],
    );
    world.individual_mut(IndividualIndex(0)).intent = initial_intent;
    world.individual_mut(IndividualIndex(1)).status = target_status;

    let visibility = if target_visible {
        visible_visibility()
    } else {
        Visibility::default()
    };
    *world.visibilities.values_mut() = vec![
        // List of each individual visibility for individual 0
        vec![Visibility::default(), visibility.clone()],
        // List of each individual visibility for individual 1
        vec![visibility, Visibility::default()],
    ];

    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, IndividualIndex(0));
    let individual = world.individual(IndividualIndex(0));
    let situation = processor.situation(individual);

    processor.resolve_defend_order(individual, &situation, Direction::EST)
}

// Individual already engaging a target which is still visible and alive: keep engaging it.
#[test]
fn test_resolve_defend_order_continue_engage_when_target_visible_and_operational() {
    // Given-When
    let intent = resolve_defend_order_result(
        Intent::Engage(IndividualIndex(1)),
        Status::Operational,
        true,
    );

    // Then
    assert_eq!(intent, Intent::Engage(IndividualIndex(1)));
}

// Individual already engaging a target which is still visible but now dead: stop engaging it.
#[test]
fn test_resolve_defend_order_stop_engaging_when_target_visible_and_dead() {
    // Given-When
    let intent =
        resolve_defend_order_result(Intent::Engage(IndividualIndex(1)), Status::Dead, true);

    // Then
    assert_eq!(intent, Intent::Defend(Direction::EST));
}

// Individual already engaging a target which is still alive but no longer visible: stop engaging it.
#[test]
fn test_resolve_defend_order_stop_engaging_when_target_not_visible_and_operational() {
    // Given-When
    let intent = resolve_defend_order_result(
        Intent::Engage(IndividualIndex(1)),
        Status::Operational,
        false,
    );

    // Then
    assert_eq!(intent, Intent::Defend(Direction::EST));
}

// Individual not engaging anything, target becomes visible and alive: start engaging it.
#[test]
fn test_resolve_defend_order_start_engaging_when_target_newly_visible() {
    // Given-When
    let intent =
        resolve_defend_order_result(Intent::Defend(Direction::EST), Status::Operational, true);

    // Then
    assert_eq!(intent, Intent::Engage(IndividualIndex(1)));
}

// Individual not engaging anything, and no enemy visible: keep defending.
#[test]
fn test_resolve_defend_order_defend_when_no_enemy_visible() {
    // Given-When
    let intent =
        resolve_defend_order_result(Intent::Defend(Direction::EST), Status::Operational, false);

    // Then
    assert_eq!(intent, Intent::Defend(Direction::EST));
}

// Individual without anti-vehicle weapon sees an enemy embarked in a vehicle: don't engage it.
#[test]
fn test_resolve_defend_order_ignore_embarked_enemy() {
    // Given
    let w = WorldConfig::new(100, 100);
    let mut world = one_vs_one_individual_world(
        &w,
        WorldVec3::new(100., 100., 0.),
        WorldVec3::new(100., 200., 0.),
        vec![Order::Defend(Direction::EST)],
        vec![Order::Idle],
    );
    world.individual_mut(IndividualIndex(1)).embarked = Some((
        oc_vehicle::VehicleIndex(0),
        oc_mod::vehicle::CrewRole::Driver,
    ));
    *world.visibilities.values_mut() = vec![
        vec![Visibility::default(), visible_visibility()],
        vec![visible_visibility(), Visibility::default()],
    ];
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, IndividualIndex(0));
    let individual = world.individual(IndividualIndex(0));

    // When
    let situation = processor.situation(individual);
    let intent = processor.resolve_defend_order(individual, &situation, Direction::EST);

    // Then
    assert_eq!(intent, Intent::Defend(Direction::EST));
}

fn throw_test_world(w: &WorldConfig, order: Order, grenades: Vec<GrenadeIndex>) -> World {
    let mut world = one_individual_world(w, WorldVec3::new(100., 100., 0.), vec![Order::Idle]);
    let individual = world.individual_mut(IndividualIndex(0));
    individual.orders = vec![order];
    individual.weapons.grenades = grenades;
    world
}

#[test]
fn test_grenade_begin_reloads() {
    // Given
    let w = WorldConfig::new(100, 100);
    let target = WorldVec2::new(100., 200.);
    let world = throw_test_world(&w, Order::Grenade(target), vec![FRAG_GRENADE]);
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 0.into());
    let individual = world.individual(IndividualIndex(0));

    // When
    let (gesture, updates) = processor.throw_gesture(individual, target, GrenadeNature::Frag);

    // Then
    assert_eq!(gesture.hands, HandsGesture::Reloading(Progress::ZERO));
    assert_eq!(updates, vec![]);
}

#[test]
fn test_grenade_reload_finished_aims() {
    // Given
    let w = WorldConfig::new(100, 100).with_individual_tick(Frequency::new(1.0));
    let target = WorldVec2::new(100., 200.);
    let mut world = throw_test_world(&w, Order::Grenade(target), vec![FRAG_GRENADE]);
    world.individual_mut(IndividualIndex(0)).gesture =
        Gesture::body(BodyGesture::Prone(Direction::EST))
            .with_hands(HandsGesture::Reloading(Progress(0.99)));
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 0.into());
    let individual = world.individual(IndividualIndex(0));

    // When
    let (gesture, updates) = processor.throw_gesture(individual, target, GrenadeNature::Frag);

    // Then
    assert_eq!(gesture.hands, HandsGesture::Aiming(Progress::ZERO));
    assert_eq!(updates, vec![]);
}

#[test]
fn test_grenade_aiming_finished_throws() {
    // Given
    let w = WorldConfig::new(100, 100).with_individual_tick(Frequency::new(1.0));
    let target = WorldVec2::new(100., 200.);
    let mut world = throw_test_world(
        &w,
        Order::Grenade(target),
        vec![SMOKE_GRENADE, FRAG_GRENADE],
    );
    world.individual_mut(IndividualIndex(0)).gesture =
        Gesture::body(BodyGesture::Prone(Direction::EST))
            .with_hands(HandsGesture::Aiming(Progress(0.99)));
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 0.into());
    let individual = world.individual(IndividualIndex(0));

    // When
    let (gesture, updates) = processor.throw_gesture(individual, target, GrenadeNature::Frag);

    // Then
    assert_eq!(gesture.hands, HandsGesture::Idle);
    // The explosion grenade is consumed, not the smoke one
    let weapons = Weapons {
        primary: None,
        anti_tank: None,
        support: None,
        grenades: vec![SMOKE_GRENADE],
    };
    assert!(updates.contains(&Update::UpdateIndividual(
        IndividualIndex(0),
        oc_individual::Update::SetWeapons(weapons)
    )));
    assert!(updates.iter().any(|u| matches!(
        u,
        Update::Schedule(_, explosion)
            if matches!(**explosion, Update::SpawnExplosion(_, position, ExplosionOrigin::Grenade(FRAG_GRENADE)) if position.distance(target) <= Meters(10.0).pixels(&w))
    )));
    // Order is finished
    assert!(updates.contains(&Update::UpdateIndividual(
        IndividualIndex(0),
        oc_individual::Update::Accomplished
    )));
}

#[test]
fn test_grenade_order_skipped_without_matching_grenade() {
    // Given
    let w = WorldConfig::new(100, 100);
    let target = WorldVec2::new(100., 200.);

    for (order, grenades) in [
        (Order::Grenade(target), vec![]),
        (Order::Grenade(target), vec![SMOKE_GRENADE]),
        (Order::Smoke(target), vec![FRAG_GRENADE]),
    ] {
        let world = throw_test_world(&w, order, grenades);
        let index = Indexes::new(&world, &w);
        let processor = Processor::new(&world, &index, 0.into());

        // When
        let updates = processor.accomplished(&Situation { visibles: vec![] });

        // Then
        let updates = updates.expect("Order must be skipped");
        assert!(updates.contains(&Update::UpdateIndividual(
            IndividualIndex(0),
            oc_individual::Update::Accomplished
        )));
    }
}

#[test]
fn test_grenade_order_kept_with_matching_grenade() {
    // Given
    let w = WorldConfig::new(100, 100);
    let target = WorldVec2::new(100., 200.);

    for (order, grenades) in [
        (Order::Grenade(target), vec![FRAG_GRENADE]),
        (Order::Smoke(target), vec![SMOKE_GRENADE]),
    ] {
        let world = throw_test_world(&w, order, grenades);
        let index = Indexes::new(&world, &w);
        let processor = Processor::new(&world, &index, 0.into());

        // When-Then
        assert_eq!(
            processor.accomplished(&Situation { visibles: vec![] }),
            None
        );
    }
}

/// World with one individual (with given orders) and a hedge line parallel to its move, 3 tiles
/// aside.
fn hedge_world(w: &WorldConfig, position: WorldVec3, orders: Vec<Order>) -> World {
    let mod_ = Mod::load(&workspace_root().join(MOD), None).unwrap();
    let grass = mod_.nature_index("ShortGrass").unwrap();
    let hedge = mod_.nature_index("Hedge").unwrap();
    let tiles = (0..w.tiles_count())
        .map(|i| {
            let i = oc_geo::tile::WorldTileIndex(i);
            let (x, y) = (i.0 % w.world_width(), i.0 / w.world_width());
            let nature = match y == 23 && (5..36).contains(&x) {
                true => hedge,
                false => grass,
            };
            let allow = mod_.nature(nature).traversability.clone();
            oc_world::tile::Tile::new(i, nature, 0, allow)
        })
        .collect();

    let mut individual = TestIndividual::builder().position(position).build().make(w);
    individual.orders = orders;

    TestWorld::builder()
        .mod_(mod_)
        .tiles(tiles)
        .individuals(vec![individual])
        .build()
        .make(w)
}

/// World with one individual (with given orders) and a block of rock tiles (out of navmesh) from
/// tile (20, 20) to tile (25, 25)
fn rock_world(w: &WorldConfig, position: WorldVec3, orders: Vec<Order>) -> World {
    let mod_ = Mod::load(&workspace_root().join(MOD), None).unwrap();
    let grass = mod_.nature_index("ShortGrass").unwrap();
    let rock = mod_.nature_index("BigRock").unwrap();
    let tiles = (0..w.tiles_count())
        .map(|i| {
            let i = oc_geo::tile::WorldTileIndex(i);
            let (x, y) = (i.0 % w.world_width(), i.0 / w.world_width());
            let nature = match (20..=25).contains(&x) && (20..=25).contains(&y) {
                true => rock,
                false => grass,
            };
            let allow = mod_.nature(nature).traversability.clone();
            oc_world::tile::Tile::new(i, nature, 0, allow)
        })
        .collect();

    let mut individual = TestIndividual::builder().position(position).build().make(w);
    individual.orders = orders;

    TestWorld::builder()
        .mod_(mod_)
        .tiles(tiles)
        .individuals(vec![individual])
        .build()
        .make(w)
}

#[test]
fn test_unreachable_target_not_researched() {
    // Given: move order to the center of the rock block
    let w = WorldConfig::new(40, 40).with_geo_pixels_per_tile(5);
    let target = WorldVec2::new(112.5, 112.5);
    let world = rock_world(
        &w,
        WorldVec3::new(27.5, 27.5, 0.),
        vec![Order::MoveTo(target)],
    );
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 0.into());
    let searches = crate::individual::decide::route_searches;
    let before = searches();

    // When: first tick
    let intent = processor.decide(&Situation { visibles: vec![] });

    // Then: no path, without trying to unstuck (target itself is unreachable)
    assert!(matches!(intent, Intent::Hide(_)), "intent: {intent:?}");
    assert!(
        searches() - before <= 1,
        "searches: {}",
        searches() - before
    );

    // When / Then: next tick, failure is remembered
    let searched = searches();
    let intent = processor.decide(&Situation { visibles: vec![] });
    assert!(matches!(intent, Intent::Hide(_)), "intent: {intent:?}");
    assert_eq!(searches(), searched);
}

#[test]
fn test_unreachable_target_researched_after_window() {
    // Given: failure remembered during 10 milliseconds only
    let w = WorldConfig::new(40, 40).with_geo_pixels_per_tile(5);
    let target = WorldVec2::new(112.5, 112.5);
    let world = rock_world(
        &w,
        WorldVec3::new(27.5, 27.5, 0.),
        vec![Order::MoveTo(target)],
    );
    let index =
        Indexes::new(&world, &w).with_unreachable_targets_ttl(std::time::Duration::from_millis(10));
    let processor = Processor::new(&world, &index, 0.into());
    let searches = crate::individual::decide::route_searches;
    processor.decide(&Situation { visibles: vec![] });
    let searched = searches();

    // When
    std::thread::sleep(std::time::Duration::from_millis(20));
    processor.decide(&Situation { visibles: vec![] });

    // Then
    assert!(searches() > searched);
}

#[test]
fn test_path_reused_when_order_target_drifts() {
    // Given: individual moving along a computed path
    let w = WorldConfig::new(40, 40).with_geo_pixels_per_tile(5);
    let target = WorldVec2::new(177.5, 102.5);
    let position = WorldVec3::new(27.5, 102.5, 0.);
    let mut world = hedge_world(&w, position, vec![Order::MoveTo(target)]);
    let index = Indexes::new(&world, &w);
    let intent = Processor::new(&world, &index, 0.into()).decide(&Situation { visibles: vec![] });
    let Intent::MoveTo(_, path) = intent.clone() else {
        panic!("unexpected intent {intent:?}");
    };
    world.individuals[0].intent = intent;

    // When: order target drifted by float conversions
    let drifted = WorldVec2::new(target.x + 0.001, target.y - 0.001);
    world.individuals[0].orders = vec![Order::MoveTo(drifted)];
    let searches = crate::individual::decide::route_searches;
    let before = searches();
    let intent = Processor::new(&world, &index, 0.into()).decide(&Situation { visibles: vec![] });

    // Then: same path, no new search
    let Intent::MoveTo(_, path_) = intent else {
        panic!("unexpected intent {intent:?}");
    };
    assert_eq!(path_, path);
    assert_eq!(searches(), before);
}

#[test]
fn test_sneak_order_path_follows_hedge() {
    // Given
    let w = WorldConfig::new(40, 40).with_geo_pixels_per_tile(5);
    let position = WorldVec3::new(27.5, 102.5, 0.);
    let target = WorldVec2::new(177.5, 102.5);
    let world = hedge_world(&w, position, vec![Order::SneakTo(target)]);
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 0.into());

    // When
    let intent = processor.decide(&Situation { visibles: vec![] });

    // Then
    let Intent::SneakTo(target_, path) = intent else {
        panic!("unexpected intent {intent:?}");
    };
    assert_eq!(target_, target);
    assert!(path.0.len() > 1, "path: {path:?}");
    // Some waypoints are on the hedge line (y tile 23)
    assert!(
        path.0.iter().any(|p| (p.y / 5.) as u64 == 23),
        "path: {path:?}"
    );
}

#[test]
fn test_move_fast_order_path_is_straight() {
    // Given
    let w = WorldConfig::new(40, 40).with_geo_pixels_per_tile(5);
    let position = WorldVec3::new(27.5, 102.5, 0.);
    let target = WorldVec2::new(177.5, 102.5);
    let world = hedge_world(&w, position, vec![Order::MoveFastTo(target)]);
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 0.into());

    // When
    let intent = processor.decide(&Situation { visibles: vec![] });

    // Then
    let Intent::MoveFastTo(_, path) = intent else {
        panic!("unexpected intent {intent:?}");
    };
    assert_eq!(path.0, vec![target]);
}

#[test]
fn test_path_step_reached_continues_to_next_step() {
    // Given: individual on the first step of its path (as stopped there by physics)
    let w = WorldConfig::new(40, 40).with_geo_pixels_per_tile(5);
    let step = WorldVec2::new(27.5, 102.5);
    let next = WorldVec2::new(77.5, 102.5);
    let target = WorldVec2::new(77.5, 152.5);
    let position = WorldVec3::new(step.x, step.y, 0.);
    let mut world = hedge_world(&w, position, vec![Order::MoveFastTo(target)]);
    let path = oc_individual::behavior::MovePath(vec![step, next, target]);
    world.individual_mut(IndividualIndex(0)).intent = Intent::MoveFastTo(target, path);
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 0.into());

    // When
    let updates = processor.step();

    // Then: step is accomplished, and individual already runs to the next step
    assert!(
        updates.contains(&Update::UpdateIndividual(
            IndividualIndex(0),
            oc_individual::Update::MoveStepAccomplished(step),
        )),
        "updates: {updates:?}"
    );
    let forces = updates.iter().find_map(|u| match u {
        Update::UpdateIndividual(_, oc_individual::Update::SetForces(forces)) => Some(forces),
        _ => None,
    });
    let Some([oc_physics::Force::Translation(direction, _)]) = forces.map(|f| f.as_slice()) else {
        panic!("unexpected forces in {updates:?}");
    };
    assert!(
        direction.x > 0.99 && direction.y.abs() < 0.01,
        "{direction:?}"
    );
    // Intent path is not sent again (client removes the step itself)
    assert!(
        !updates.iter().any(|u| matches!(
            u,
            Update::UpdateIndividual(_, oc_individual::Update::SetIntent(_))
        )),
        "updates: {updates:?}"
    );
}

#[test]
fn test_move_accomplished_stops_translation() {
    // Given: running individual which reached its destination
    let w = WorldConfig::new(100, 100);
    let position = WorldVec3::new(100., 100., 0.);
    let target = position.to_vec2();
    let mut world = one_individual_world(&w, position, vec![Order::MoveFastTo(target)]);
    let individual = world.individual_mut(IndividualIndex(0));
    individual.orders = vec![Order::MoveFastTo(target)];
    individual.intent = Intent::MoveFastTo(target, MovePath(vec![target]));
    individual.behavior = Behavior::Run(Direction::EST, None);
    individual.forces = vec![oc_physics::Force::Translation(
        WorldVec3::new(1., 0., 0.),
        oc_root::physics::MetersSeconds(1.0),
    )];
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 0.into());

    // When
    let updates = processor.step();

    // Then: move is accomplished and translation stopped (without waiting the next step, physics
    // would move the individual past its destination)
    assert!(
        updates.contains(&Update::UpdateIndividual(
            IndividualIndex(0),
            oc_individual::Update::Accomplished
        )),
        "updates: {updates:?}"
    );
    assert!(
        updates.contains(&Update::UpdateIndividual(
            IndividualIndex(0),
            oc_individual::Update::SetForces(vec![])
        )),
        "updates: {updates:?}"
    );
}

/// Individual 0 at (100, 100) with a filled weapon, individual 1 at (100, 200), both visible
/// by each other.
fn move_fire_world(w: &WorldConfig, setup_individual: impl FnOnce(&mut Individual)) -> World {
    let mod_ = Mod::load(&workspace_root().join(MOD), None).unwrap();
    let mut world = one_vs_one_individual_world(
        w,
        WorldVec3::new(100., 100., 0.),
        WorldVec3::new(100., 200., 0.),
        vec![Order::Idle],
        vec![Order::Idle],
    );
    let individual = world.individual_mut(IndividualIndex(0));
    *individual = individual.clone().with_weapons(
        TestWeapons::builder()
            .primary(TestWeapon::filled(&mod_, "Weapon1").make())
            .build()
            .make(),
    );
    setup_individual(world.individual_mut(IndividualIndex(0)));
    *world.visibilities.values_mut() = vec![
        vec![not_visible_visibility(), visible_visibility()],
        vec![visible_visibility(), not_visible_visibility()],
    ];
    world
}

#[cfg(not(feature = "debug"))]
fn not_visible_visibility() -> Visibility {
    Visibility::new(false, CumulatedOpacity(0.))
}

#[cfg(feature = "debug")]
fn not_visible_visibility() -> Visibility {
    Visibility::new(false, CumulatedOpacity(0.), vec![])
}

/// Behavior of individual 0 walking toward `to`
fn move_fire_behavior(w: WorldConfig, to: WorldVec2) -> Behavior {
    let world = move_fire_world(&w, |_| {});
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 0.into());
    let individual = world.individual(IndividualIndex(0));
    let situation = processor.situation(individual);
    let intent = Intent::MoveTo(to, MovePath(vec![to]));
    processor.act(individual, &situation, &intent)
}

#[test]
fn test_walk_fires_on_enemy_ahead() {
    let w = WorldConfig::new(100, 100).with_walk_fire_max_distance(Meters(10_000.));
    let behavior = move_fire_behavior(w, WorldVec2::new(100., 300.));
    assert_matches!(behavior, Behavior::Walk(_, Some(IndividualIndex(1))));
}

#[test]
fn test_walk_does_not_fire_on_enemy_behind() {
    let w = WorldConfig::new(100, 100).with_walk_fire_max_distance(Meters(10_000.));
    let behavior = move_fire_behavior(w, WorldVec2::new(100., 0.));
    assert_matches!(behavior, Behavior::Walk(_, None));
}

#[test]
fn test_walk_does_not_fire_on_too_far_enemy() {
    let w = WorldConfig::new(100, 100).with_walk_fire_max_distance(Meters(0.1));
    let behavior = move_fire_behavior(w, WorldVec2::new(100., 300.));
    assert_matches!(behavior, Behavior::Walk(_, None));
}

#[test]
fn test_walk_keeps_current_fire_target() {
    let w = WorldConfig::new(100, 100).with_walk_fire_max_distance(Meters(10_000.));
    let world = move_fire_world(&w, |individual| {
        individual.behavior = Behavior::Engage(IndividualIndex(1));
    });
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 0.into());
    let individual = world.individual(IndividualIndex(0));
    let situation = processor.situation(individual);
    let to = WorldVec2::new(100., 300.);
    let intent = Intent::MoveTo(to, MovePath(vec![to]));

    let behavior = processor.act(individual, &situation, &intent);

    assert_eq!(behavior.fire_target(), Some(IndividualIndex(1)));
}

/// Hands gesture after one tick of aiming (from zero) with given behavior
fn move_fire_aiming(behavior: impl FnOnce(Direction) -> Behavior) -> (Gesture, Vec<Update>) {
    let w = WorldConfig::new(100, 100).with_individual_tick(Frequency::new(10.0));
    let world = move_fire_world(&w, |individual| {
        individual.gesture = individual
            .gesture
            .clone()
            .with_hands(HandsGesture::Aiming(Progress::ZERO));
    });
    let index = Indexes::new(&world, &w);
    let processor = Processor::new(&world, &index, 0.into());
    let individual = world.individual(IndividualIndex(0));
    let situation = processor.situation(individual);
    processor.gesture(individual, &situation, &behavior(Direction::EST))
}

#[test]
fn test_walk_with_target_aims_slower_than_engage() {
    let (engage, _) = move_fire_aiming(|_| Behavior::Engage(IndividualIndex(1)));
    let (walk, _) = move_fire_aiming(|d| Behavior::Walk(d, Some(IndividualIndex(1))));
    let (run, _) = move_fire_aiming(|d| Behavior::Run(d, Some(IndividualIndex(1))));

    assert_matches!(walk.body, BodyGesture::Walking(_));
    let progress = |g: &Gesture| match g.hands {
        HandsGesture::Aiming(p) => p.0,
        _ => panic!("must be aiming: {g:?}"),
    };
    assert!(progress(&walk) < progress(&engage));
    assert!(progress(&run) < progress(&walk));
}

#[test]
fn test_walk_without_target_has_idle_hands() {
    let (walk, updates) = move_fire_aiming(|d| Behavior::Walk(d, None));
    assert_eq!(walk.hands, HandsGesture::Idle);
    assert!(updates.is_empty());
}
