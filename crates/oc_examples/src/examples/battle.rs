use std::{path::PathBuf, time::Duration};

use crate::{
    logging, run,
    utils::{self, Loaded, find_spawn},
};
use anyhow::Context;
use clap::Parser;
use oc_ai::AiKind;
use oc_battle::{Battle, Scenario, SquadPlace};
use oc_deployment::{
    deployment::{self, Deployment, Deployments, place::Placer},
    generator::Generator,
};
use oc_mod::Mod;
use oc_root::{
    battle::BattlePhase,
    geo::WorldVec2,
    side::{BySide, Side},
    uuids::SquadUuid,
};
use oc_world::{place::PlaceName, spawn::SpawnZone, support::Supports};
use oc_world_server::ai::AiConfig;
use std::collections::HashMap;

const MOD: &str = "mods/std1";
const MAPS_FOLDER: &str = "maps";

/// Battle (map) and scenario loaded from files, started with scenario default deployment
#[derive(Parser, Debug, Clone)]
#[command(version, about, long_about = None)]
struct Args {
    #[arg(long, value_enum, default_value = "a")]
    side: Side,

    /// Battle file (like `battles/Orchard_battle/Orchard_battle.ron`), giving the map
    #[arg(long)]
    battle_path: PathBuf,

    /// Scenario file (like `battles/Orchard_battle/Allied_push.ron`)
    #[arg(long)]
    scenario_path: PathBuf,

    /// Side A played by the computer, with given behavior (default: scenario one)
    #[arg(long, value_enum, value_name = "KIND", num_args = 0..=1)]
    ai_a: Option<Option<AiKind>>,

    /// Side B played by the computer, with given behavior (default: scenario one)
    #[arg(long, value_enum, value_name = "KIND", num_args = 0..=1)]
    ai_b: Option<Option<AiKind>>,

    /// Start fight automatically after given seconds (let AIs deploy their squads first)
    #[arg(long, value_name = "SECONDS", num_args = 0..=1, default_missing_value = "5")]
    auto_fight: Option<u64>,
}

pub fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse_from(crate::args());
    logging::setup_logging()?;

    let battle = Battle::from_ron_file(&args.battle_path)
        .context(format!("Read battle {}", args.battle_path.display()))?;
    let scenario = Scenario::from_ron_file(&args.scenario_path)
        .context(format!("Read scenario {}", args.scenario_path.display()))?;
    let map_path = PathBuf::from(MAPS_FOLDER).join(battle.map());

    let loaded = Loaded::new(&PathBuf::from(MOD), &map_path)?;
    let (w, map) = (&loaded.w, &loaded.map);

    let spawns = map.spawn_zones().context("Read map spawn zones")?;
    let deployments = scenario_deployments(&loaded.mod_, &scenario, &spawns)?;
    let tiles = loaded.tiles(w)?;
    let supports = Supports::new(
        scenario.side(Side::A).supports.clone(),
        scenario.side(Side::B).supports.clone(),
    );
    let mut snapshot = utils::deployment_snapshot(w, map, tiles.clone(), supports, &deployments)?;

    // Squads placed by scenario (AIs must not move them)
    let places = utils::places(map)?;
    let default_orders = utils::hide_and_defend(args.side);
    let assigned = scenario_places(&deployments, &scenario, &places)?;
    let placed: Vec<_> = assigned.iter().map(|(uuid, _)| *uuid).collect();
    let placer = Placer::new(places.values().copied().collect())
        .with_assigned(assigned)
        .with_interiors(map.interiors().context("Read map interiors")?)
        .with_orders(BySide::from_fn(|side| {
            scenario.side(side).order.unwrap_or(default_orders[side])
        }));
    deployments
        .mobilize(w, &loaded.mod_, &mut snapshot, &placer, &tiles)
        .context("Generate snapshot from scenario deployments")?;
    snapshot.phase = BattlePhase::Deployment;

    let ais = ais(&args, &scenario, &placed);
    for ai in &ais {
        tracing::info!("Side {:?} played by {} AI", ai.side, ai.kind.label());
    }

    run::Example::builder()
        .world(map_path)
        .mod_(PathBuf::from(MOD))
        .snapshot(utils::save_snapshot(&snapshot)?)
        .side(args.side)
        .ais(ais)
        .maybe_auto_fight(args.auto_fight.map(Duration::from_secs))
        .build()
        .run()?;

    Ok(())
}

/// AIs playing sides required by `--ai-a` and `--ai-b` (behavior defaults to scenario one)
fn ais(args: &Args, scenario: &Scenario, placed: &[SquadUuid]) -> Vec<AiConfig> {
    let requested = BySide::new(args.ai_a, args.ai_b);
    [Side::A, Side::B]
        .into_iter()
        .filter_map(|side| {
            let kind = requested[side]?.unwrap_or(scenario.side(side).ai);
            Some(AiConfig {
                side,
                kind,
                placed: placed.to_vec(),
            })
        })
        .collect()
}

/// Deployments generated from scenario sides profiles, keeping only the scenario default squads,
/// in scenario start spawn zones
fn scenario_deployments(
    mod_: &Mod,
    scenario: &Scenario,
    spawns: &[SpawnZone],
) -> anyhow::Result<Deployments> {
    let generator = Generator::new();
    let deployment = |side: Side| -> anyhow::Result<Deployment> {
        let scenario_side = scenario.side(side);
        let generated = generator
            .generate(mod_, &scenario_side.deploy)
            .context(format!("Generate side {side:?} deployment"))?;
        Ok(Deployment {
            squads: default_squads(generated, &scenario_side.default, scenario_side.squad_count),
            spawns: scenario_side
                .start_spawn_zones
                .iter()
                .map(|name| find_spawn(spawns, &name.0))
                .collect(),
        })
    };
    Ok(Deployments(BySide::new(
        deployment(Side::A)?,
        deployment(Side::B)?,
    )))
}

/// First not yet taken squads matching `defaults` labels (at most `count`)
fn default_squads(
    deployment: Deployment,
    defaults: &[String],
    count: usize,
) -> Vec<deployment::squad::Squad> {
    let mut available: Vec<_> = deployment.squads.into_iter().map(Some).collect();
    defaults
        .iter()
        .take(count)
        .filter_map(|label| {
            available
                .iter_mut()
                .find(|squad| squad.as_ref().is_some_and(|s| s.label == *label))
                .and_then(Option::take)
        })
        .collect()
}

/// Scenario squads places (by squad label and place name) assigned to deployments squads
fn scenario_places(
    deployments: &Deployments,
    scenario: &Scenario,
    places: &HashMap<PlaceName, WorldVec2>,
) -> anyhow::Result<Vec<(SquadUuid, WorldVec2)>> {
    let mut assigned = vec![];
    for (side, deployment) in deployments.iter() {
        let mut taken = vec![false; deployment.squads.len()];
        for place in &scenario.side(side).places {
            let Some(index) = squad_for(deployment, &taken, place) else {
                tracing::warn!(
                    "No side {side:?} squad '{}' for place '{}'",
                    place.squad(),
                    place.place()
                );
                continue;
            };
            taken[index] = true;
            let position = places
                .get(&place.place().into())
                .context(format!("Place '{}' not found in map", place.place()))?;
            assigned.push((deployment.squads[index].uuid, *position));
        }
    }
    Ok(assigned)
}

fn squad_for(deployment: &Deployment, taken: &[bool], place: &SquadPlace) -> Option<usize> {
    deployment
        .squads
        .iter()
        .enumerate()
        .position(|(i, squad)| !taken[i] && squad.label == place.squad())
}
