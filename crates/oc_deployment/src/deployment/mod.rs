use oc_utils::index::AtIndex;
use std::path::Path;

use anyhow::Context;
use derive_more::{Deref, DerefMut};
use oc_geo::region::WorldRegionIndex;
use oc_geo::tile::WorldTileIndex;
use oc_individual::Xp;
use oc_individual::{Individual, IndividualIndex, Weapon, squad::Squad};
use oc_mod::{Mod, illustration::IllustrationKind};
use oc_root::{
    WcfgFrom, WorldConfig,
    geo::WorldVec2,
    side::{BySide, Side},
};
use oc_utils::d2::Angle;
use oc_world::{
    snapshot::Snapshot,
    spawn::{SpawnZone, exclusive_spawn_zones},
    tile::Tile,
};
use serde::{Deserialize, Serialize};

use crate::deployment::place::{PlacementPolicy, Placer};

pub const VEHICLE_DEPLOYMENT_DIRECTION: oc_utils::d2::Direction = oc_utils::d2::Direction::NORTH;

pub mod formation;
pub mod individual;
pub mod magazine;
pub mod place;
pub mod squad;
pub mod vehicle;
pub mod weapon;

/// Deployment of each side
#[derive(Debug, Deserialize, Serialize, Default, Deref, DerefMut)]
#[serde(transparent)]
pub struct Deployments(pub BySide<Deployment>);

#[derive(Debug, Deserialize, Serialize, Default)]
pub struct Deployment {
    pub squads: Vec<squad::Squad>,
    #[serde(default)]
    pub spawns: Vec<SpawnZone>,
}

impl Deployment {
    pub fn from_file(path: &Path) -> Result<Self, anyhow::Error> {
        Ok(oc_root::format::read_yaml(path)?)
    }
}

impl Deployments {
    pub fn from_files(side_a: &Path, side_b: &Path) -> Result<Self, anyhow::Error> {
        Ok(Self(BySide::new(
            Deployment::from_file(side_a)?,
            Deployment::from_file(side_b)?,
        )))
    }

    pub fn with_spawns(mut self, side_a: Vec<SpawnZone>, side_b: Vec<SpawnZone>) -> Self {
        self.a.spawns = side_a;
        self.b.spawns = side_b;
        self
    }

    pub fn mobilize(
        &self,
        w: &WorldConfig,
        mod_: &Mod,
        snapshot: &mut Snapshot,
        placer: &Placer,
        tiles: &[Tile],
    ) -> Result<(), anyhow::Error> {
        snapshot.squads.clear();
        snapshot.individuals.clear();
        snapshot.vehicles.clear();
        snapshot.uuids.individuals.clear();
        snapshot.uuids.squads.clear();
        let mut i: u64 = 0;
        let spawns = self.placement_spawns();

        for (side, deployment) in self.iter() {
            let spawns = &spawns[side];
            if spawns.is_empty() && !deployment.squads.is_empty() {
                anyhow::bail!("Side {side:?} must own at least one not shared spawn zone");
            }
            for squad in &deployment.squads {
                self.fill_squad(
                    w, mod_, snapshot, placer, &mut i, side, spawns, squad, tiles,
                )?;
            }
        }

        // Orders (do it here after fills to have all individuals when compute orders)
        for (i, squad) in snapshot.squads.clone().iter().enumerate() {
            let orders = placer.orders(w, mod_, snapshot, squad);
            let squad = squad.clone().with_orders(orders);
            snapshot.squads[i] = squad;
        }

        Ok(())
    }

    fn placement_spawns(&self) -> BySide<Vec<SpawnZone>> {
        exclusive_spawn_zones(&self.as_ref().map(|deployment| deployment.spawns.clone()))
    }

    #[allow(clippy::too_many_arguments)]
    fn fill_squad(
        &self,
        w: &WorldConfig,
        mod_: &Mod,
        snapshot: &mut Snapshot,
        placer: &Placer,
        i: &mut u64,
        side: Side,
        spawns: &[SpawnZone],
        squad: &squad::Squad,
        tiles: &[Tile],
    ) -> Result<(), anyhow::Error> {
        if let Some(vehicle) = &squad.vehicle {
            vehicle
                .validate(mod_, squad)
                .context(format!("Validate vehicle of squad {}", squad.uuid))?;
        }

        let policy = match &squad.vehicle {
            Some(vehicle) => PlacementPolicy::Vehicle {
                type_: mod_.vehicle_from_name(&vehicle.name)?.index(),
                direction: VEHICLE_DEPLOYMENT_DIRECTION,
            },
            None => PlacementPolicy::Squad,
        };
        let mut individuals = vec![];
        let occupied: Vec<WorldVec2> = snapshot.squads.iter().map(|s| s.position).collect();
        let position = placer.place(w, mod_, tiles, spawns, squad.uuid, &occupied, &policy);
        let places = formation::members_positions(
            w,
            mod_,
            tiles,
            spawns,
            position,
            Angle::zero(),
            squad.individuals.len(),
            &policy,
        );

        for (indiv, position_) in squad.individuals.iter().zip(places) {
            let individual = self.fill_individual(w, mod_, i, side, indiv, position_, tiles)?;
            individuals.push(IndividualIndex(*i));
            snapshot.individuals.push(individual);
            snapshot.uuids.individuals.push(indiv.uuid);
            *i += 1;
        }

        snapshot.uuids.squads.push(squad.uuid);
        let illustration = mod_
            .illustration_from_name(IllustrationKind::IngameSquad, &squad.illustration)
            .context(format!(
                "Use squad ingame illustration '{}'",
                squad.illustration
            ))?
            .index();

        if let Some(vehicle) = &squad.vehicle {
            Self::fill_vehicle(
                w,
                mod_,
                snapshot,
                side,
                squad,
                vehicle,
                &individuals,
                position,
                illustration,
                tiles,
            )?;
        }

        let squad = Squad::fresh(side, individuals.clone(), position);
        let squad = squad.with_illustration(illustration);
        snapshot.squads.push(squad);

        Ok(())
    }

    /// Place squad vehicle at squad `position` and embark its crew.
    #[allow(clippy::too_many_arguments)]
    fn fill_vehicle(
        w: &WorldConfig,
        mod_: &Mod,
        snapshot: &mut Snapshot,
        side: Side,
        squad: &squad::Squad,
        vehicle: &vehicle::Vehicle,
        individuals: &[IndividualIndex],
        position: WorldVec2,
        illustration: oc_mod::illustration::IllustrationIndex,
        tiles: &[Tile],
    ) -> Result<(), anyhow::Error> {
        let type_ = mod_
            .vehicle_from_name(&vehicle.name)
            .context(format!("Use vehicle '{}'", vehicle.name))?
            .index();
        let tile = WorldTileIndex::from_(position, w);
        let position = position.extend(tiles.at(tile).z_pixels(w));
        let vehicle_index = oc_vehicle::VehicleIndex(snapshot.vehicles.len() as u64);

        for member in &vehicle.crew {
            let i = squad
                .individuals
                .iter()
                .position(|i| i.uuid == member.individual)
                .and_then(|i| individuals.get(i))
                .context(format!("Find crew individual {}", member.individual))?;
            let individual = snapshot.individuals.at_mut(*i);
            individual.embarked = Some((vehicle_index, member.role));
            individual.position = position;
            individual.tile = tile;
            individual.region = WorldRegionIndex::from_(tile, w);
        }

        let shells = vehicle
            .shells
            .iter()
            .map(|shells| {
                let shell = mod_
                    .shell_from_name(&shells.name)
                    .context(format!("Use shell '{}'", shells.name))?;
                Ok((shell.index(), shells.count))
            })
            .collect::<Result<Vec<_>, anyhow::Error>>()?;

        snapshot.vehicles.push(
            oc_vehicle::Vehicle::new(
                mod_,
                side,
                type_,
                illustration,
                position,
                vec![],
                VEHICLE_DEPLOYMENT_DIRECTION,
                Some(VEHICLE_DEPLOYMENT_DIRECTION),
            )
            .with_shells(shells),
        );

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn fill_individual(
        &self,
        w: &WorldConfig,
        mod_: &Mod,
        individual_index: &mut u64,
        side: Side,
        individual_: &individual::Individual,
        squad_position: WorldVec2,
        tiles: &[Tile],
    ) -> Result<Individual, anyhow::Error> {
        let tile = WorldTileIndex::from_(squad_position, w);
        let tile = tiles.at(tile);
        let z = tile.physic_z_pixels(w);
        let position = squad_position.extend(z);
        let mut individual = Individual::fresh(w, side, position)
            .with_illustration(
                mod_.illustration_from_name(
                    IllustrationKind::IngameIndividual,
                    &individual_.illustration,
                )
                .context(format!(
                    "Use individual ingame illustration '{}'",
                    individual_.illustration
                ))?
                .index(),
            )
            .with_xp(Xp(individual_.xp as f32));

        // Magazines inserted in the weapons are no longer carried
        let mut inserted = vec![];
        let mut fill = |name: &String| -> Result<Weapon, anyhow::Error> {
            let weapon = mod_.weapon_from_name(name)?;
            let (filled, filled_count) =
                self.fill_weapon(mod_, individual_, weapon)
                    .context(format!(
                        "Fill weapon {name} for individual {individual_index} and mod {}",
                        mod_.name()
                    ))?;
            inserted.extend(filled.map(|(magazine, _)| magazine));
            Ok(Weapon::new(weapon.index(), filled, filled_count))
        };
        if let Some(weapon) = &individual_.weapons.main {
            individual.weapons.primary = Some(fill(weapon)?);
        }
        if let Some(weapon) = &individual_.weapons.anti_tank {
            individual.weapons.anti_tank = Some(fill(weapon)?);
        }
        if let Some(weapon) = &individual_.weapons.support {
            individual.weapons.support = Some(fill(weapon)?);
        }

        for grenade in &individual_.weapons.grenades {
            let grenade = mod_.grenade_from_name(grenade).context(format!(
                "Fill grenade for individual {individual_index} and grenade {grenade} and mod {}",
                mod_.name()
            ))?;
            individual.weapons.grenades.push(grenade.index());
        }

        for magazine_ in &individual_.magazines {
            let context = || {
                format!(
                    "Fill magazine for individual {individual_index} and magazine {} and mod {}",
                    magazine_.name,
                    mod_.name()
                )
            };
            let magazine = mod_
                .magazine_from_name(&magazine_.name)
                .with_context(context)?;
            magazine_.ammunition(mod_, magazine).with_context(context)?;

            if let Some(position) = inserted.iter().position(|m| *m == magazine.index()) {
                inserted.remove(position);
                continue;
            }

            individual.magazines.push(magazine.index());
        }

        // Then carried weight is periodically updated by server
        individual.carried = individual.compute_carried(w, mod_);

        Ok(individual)
    }

    // Search from deployment individual magazines if one match with weapon compatible magazines
    fn fill_weapon(
        &self,
        mod_: &Mod,
        deployment_individual: &individual::Individual,
        weapon: &oc_mod::weapons::IndexedWeapon,
    ) -> Result<
        (
            Option<(
                oc_mod::magazine::MagazineIndex,
                oc_mod::ammunition::AmmunitionIndex,
            )>,
            u16,
        ),
        anyhow::Error,
    > {
        for deployment_magazine in &deployment_individual.magazines {
            // If it is an accepted magazine by this weapon
            if weapon
                .magazines()
                .iter()
                .any(|m| m.name() == deployment_magazine.name)
            {
                // Read real magazine from mod
                let magazine = mod_.magazine_from_name(&deployment_magazine.name)?;

                // Precised ammunition must be accepted by magazine and weapon, else this
                // magazine is not insertable in weapon
                if let Some(ammunition) = deployment_magazine.ammunition(mod_, magazine)? {
                    if weapon.ammunitions().contains(ammunition) {
                        return Ok((
                            Some((magazine.index(), ammunition.index())),
                            magazine.capacity(),
                        ));
                    }
                    continue;
                }

                // This magazine must accept ammunition model which is compatible with weapon
                let magazine_ammunitions = mod_.ammunitions_from_model_names(magazine.accept());
                if let Some(ammunition) = weapon
                    .ammunitions()
                    .iter()
                    .find(|a| magazine_ammunitions.contains(a))
                {
                    return Ok((
                        Some((magazine.index(), ammunition.index())),
                        magazine.capacity(),
                    ));
                }
            }
        }

        Ok((None, 0))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use oc_mod::{nature::NatureIndex, vehicle::CrewRole};
    use oc_root::geo::WorldVec3;
    use oc_world::spawn::SpawnZoneName;

    use super::*;
    use crate::deployment::vehicle::{CrewMember, Vehicle};

    fn mod_() -> Mod {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/tests1");
        Mod::load(&path, None).unwrap()
    }

    fn tiles(w: &WorldConfig, mod_: &Mod) -> Vec<Tile> {
        let traversability = &mod_.nature(NatureIndex(0)).traversability;
        (0..w.tiles_count())
            .map(|i| Tile::new(WorldTileIndex(i), NatureIndex(0), 0, traversability.clone()))
            .collect()
    }

    /// Squad of `count` individuals without equipment
    fn squad(mod_: &Mod, count: usize) -> squad::Squad {
        let illustrations = &mod_.illustrations;
        let mut squad = squad::Squad::new();
        squad.illustration = illustrations.ingame_squads[0].name.clone();
        squad.individuals = (0..count)
            .map(|_| {
                let mut individual = individual::Individual::new();
                individual.illustration = illustrations.ingame_individuals[0].name.clone();
                individual
            })
            .collect();
        squad
    }

    fn individual_with_magazine(magazine: magazine::Magazine) -> individual::Individual {
        let mut individual = individual::Individual::new();
        individual.weapons.main = Some("Weapon1".to_string());
        individual.magazines = vec![magazine];
        individual
    }

    #[test]
    fn fill_weapon_with_precised_ammunition() {
        // Given
        let mod_ = mod_();
        let deployments = Deployments::default();
        let weapon = mod_.weapon_from_name("Weapon1").unwrap();
        let individual = individual_with_magazine(
            magazine::Magazine::new("Magazine1".to_string()).with_ammunition("Ammo1".to_string()),
        );

        // When
        let (filled, count) = deployments.fill_weapon(&mod_, &individual, weapon).unwrap();

        // Then
        assert_eq!(
            filled,
            Some((
                mod_.magazine_from_name("Magazine1").unwrap().index(),
                mod_.ammunition_from_name("Ammo1").unwrap().index()
            ))
        );
        assert_eq!(count, 5);
    }

    #[test]
    fn fill_weapon_with_unknown_ammunition_fails() {
        // Given
        let mod_ = mod_();
        let deployments = Deployments::default();
        let weapon = mod_.weapon_from_name("Weapon1").unwrap();
        let individual = individual_with_magazine(
            magazine::Magazine::new("Magazine1".to_string()).with_ammunition("Unknown".to_string()),
        );

        // When
        let result = deployments.fill_weapon(&mod_, &individual, weapon);

        // Then
        assert!(result.is_err());
    }

    fn zone(name: &str, x: f32) -> SpawnZone {
        let corner = |dx, dy| WorldVec2::new(x + dx, dy);
        SpawnZone {
            name: SpawnZoneName::new(name),
            start: corner(0., 0.),
            points: vec![
                corner(0., 0.),
                corner(50., 0.),
                corner(50., 50.),
                corner(0., 50.),
            ],
        }
    }

    #[test]
    fn mobilize_does_not_place_in_shared_zones() {
        // Given
        let mod_ = mod_();
        let w = WorldConfig::new(30, 10);
        let tiles = tiles(&w, &mod_);
        let shared = zone("shared", 50.);
        let mut deployments =
            Deployments::default().with_spawns(vec![shared.clone(), zone("own", 0.)], vec![shared]);
        deployments.a.squads = (0..3).map(|_| squad(&mod_, 2)).collect();
        // First squad is even assigned to the shared zone
        let disputed = WorldVec2::new(75., 25.);
        let assigned = vec![(deployments.a.squads[0].uuid, disputed)];
        let placer = Placer::new(vec![disputed, WorldVec2::new(25., 25.)]).with_assigned(assigned);
        let mut snapshot = Snapshot::empty(w.clone());

        // When
        deployments
            .mobilize(&w, &mod_, &mut snapshot, &placer, &tiles)
            .unwrap();

        // Then
        assert_eq!(snapshot.individuals.len(), 6);
        for individual in &snapshot.individuals {
            let position: WorldVec2 = individual.position.into();
            assert!(position.x <= 50., "{position:?} is out of own zone");
        }
    }

    #[test]
    fn mobilize_without_exclusive_zone_fails() {
        // Given
        let mod_ = mod_();
        let w = WorldConfig::new(30, 10);
        let shared = vec![zone("shared", 0.)];
        let mut deployments = Deployments::default().with_spawns(shared.clone(), shared);
        deployments.a.squads = vec![squad(&mod_, 1)];
        let placer = Placer::new(vec![WorldVec2::new(25., 25.)]);
        let mut snapshot = Snapshot::empty(w.clone());

        // When
        let result = deployments.mobilize(&w, &mod_, &mut snapshot, &placer, &tiles(&w, &mod_));

        // Then
        assert!(result.is_err());
    }

    #[test]
    fn fill_vehicle_embarks_crew() {
        // Given
        let mod_ = mod_();
        let w = WorldConfig::new(10, 10);
        let tiles = tiles(&w, &mod_);
        let mut squad = squad::Squad::new();
        squad.individuals = (0..3).map(|_| individual::Individual::new()).collect();
        let mut vehicle = Vehicle::new("Tank1".to_string());
        vehicle.crew = vec![
            CrewMember {
                role: CrewRole::Driver,
                individual: squad.individuals[2].uuid,
            },
            CrewMember {
                role: CrewRole::Commander,
                individual: squad.individuals[0].uuid,
            },
        ];
        let mut snapshot = Snapshot::empty(w.clone());
        // An individual of a previous squad, then squad members
        let mut individuals = vec![];
        for i in 0..4 {
            let position = WorldVec3::new(i as f32, i as f32, 0.);
            snapshot
                .individuals
                .push(Individual::fresh(&w, Side::A, position));
            if i > 0 {
                individuals.push(IndividualIndex(i));
            }
        }
        let position = WorldVec2::new(22., 33.);

        // When
        Deployments::fill_vehicle(
            &w,
            &mod_,
            &mut snapshot,
            Side::A,
            &squad,
            &vehicle,
            &individuals,
            position,
            oc_mod::illustration::IllustrationIndex(0),
            &tiles,
        )
        .unwrap();

        // Then
        let index = oc_vehicle::VehicleIndex(0);
        assert_eq!(snapshot.vehicles.len(), 1);
        assert_eq!(
            snapshot.vehicles[0].type_,
            mod_.vehicle_from_name("Tank1").unwrap().index()
        );
        assert_eq!(snapshot.vehicles[0].position, WorldVec3::new(22., 33., 0.));
        assert_eq!(snapshot.individuals[0].embarked, None);
        assert_eq!(
            snapshot.individuals[1].embarked,
            Some((index, CrewRole::Commander))
        );
        assert_eq!(snapshot.individuals[2].embarked, None);
        assert_eq!(
            snapshot.individuals[3].embarked,
            Some((index, CrewRole::Driver))
        );
        assert_eq!(
            snapshot.individuals[1].position,
            WorldVec3::new(22., 33., 0.)
        );
        assert_eq!(
            snapshot.individuals[3].position,
            WorldVec3::new(22., 33., 0.)
        );
        assert_eq!(
            snapshot.individuals[3].tile,
            WorldTileIndex::from_(WorldVec2::new(22., 33.), &w)
        );
    }
}
