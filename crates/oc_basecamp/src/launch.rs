use std::{
    ffi::OsString,
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Child, Command},
};

use std::collections::HashMap;

use oc_ai::AiKind;
use oc_battle::SquadPlace;
use oc_deployment::deployment::{Deployment, individual::Status, weapon::Weapons};
use oc_game::Game;
use oc_mod::Mod;
use oc_relay::protocol::RoomCode;
use oc_root::side::{BySide, Side};
use oc_root::uuids::SquadUuid;
use oc_world::{
    snapshot::{IndividualState, State},
    spawn::SpawnZoneName,
};

use crate::{
    battle::{MAPS_FOLDER, Scenario},
    deaths::{Dead, Deaths},
    mods::MODS_FOLDER,
    pages::{PageContext, new_battle},
    replays,
};

/// Open Combat World State: world state saved by battle at its end
pub const WORLD_STATE_FILE: &str = "world.ocws";
pub const BATTLE_GUI_BIN: &str = "oc_battle_gui";
const WORLD_SERVER_BIN: &str = "oc_world_server";
const SERVER_CACHE_FOLDER: &str = "server";

/// Deployment file name (in game folder) of the squads engaged in battle by given side
pub fn battle_deployment_file(side: Side) -> &'static str {
    match side {
        Side::A => "a_battle_deployment.yml",
        Side::B => "b_battle_deployment.yml",
    }
}

/// Who plays a side in battle (can be changed with debug feature)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AiChoice {
    /// Player plays its side, scenario AI plays the opposite one
    #[default]
    Default,
    /// No AI plays the side
    None,
    /// AI with this behavior plays the side
    Ai(AiKind),
}

impl AiChoice {
    /// All choices
    pub fn all() -> impl Iterator<Item = AiChoice> {
        [AiChoice::Default, AiChoice::None]
            .into_iter()
            .chain(AiKind::ALL.into_iter().map(AiChoice::Ai))
    }

    /// Name displayed in choice list
    pub fn label(self) -> &'static str {
        match self {
            AiChoice::Default => "Default",
            AiChoice::None => "None",
            AiChoice::Ai(kind) => kind.label(),
        }
    }

    /// AI behavior playing `side`, if any (`player` plays its side, `scenario` gives the AI of
    /// the opposite side by default)
    pub fn resolve(self, side: Side, player: Side, scenario: &Scenario) -> Option<AiKind> {
        match self {
            AiChoice::Default => (side != player).then(|| scenario.side(side).ai),
            AiChoice::None => None,
            AiChoice::Ai(kind) => Some(kind),
        }
    }
}

/// Slots (deployment squad indexes) filled with first not yet taken squads matching `defaults` labels
pub fn default_slots(
    deployment: &Deployment,
    defaults: &[String],
    count: usize,
) -> Vec<Option<usize>> {
    let mut slots = vec![None; count];
    let mut taken = vec![false; deployment.squads.len()];

    for (slot, name) in slots.iter_mut().zip(defaults) {
        let found = deployment
            .squads
            .iter()
            .enumerate()
            .position(|(i, squad)| !taken[i] && squad.label == *name);
        if let Some(index) = found {
            taken[index] = true;
            *slot = Some(index);
        }
    }

    slots
}

/// Start the solo battle of the current game: battle gui with an embedded world server
pub fn start(ctx: &PageContext) -> Result<Child, String> {
    let player = (*ctx.selected_side).ok_or("No side selected")?;
    let slots = solo_slots(ctx, player)?;

    let mut command = Command::new(bin(BATTLE_GUI_BIN));
    command
        .args(["--side", side_arg(player)])
        .args(ctx.battle_args)
        .arg("embedded")
        .args(server_args(ctx, &slots)?)
        .args(ai_args(ctx, player)?)
        .env("BEVY_ASSET_ROOT", current_dir()?);
    if *ctx.record {
        command
            .arg("--record")
            .arg(replays::new_record_path(ctx.app_dir)?);
    }

    spawn(command)
}

/// Start the world server of the multiplayer battle of the current game, in the room `room` of
/// `relay`. `slots`: squads engaged by each side.
pub fn start_relay_server(
    ctx: &PageContext,
    slots: &BySide<Vec<Option<usize>>>,
    relay: SocketAddr,
    room: &RoomCode,
) -> Result<Child, String> {
    let mut command = Command::new(bin(WORLD_SERVER_BIN));
    command
        .args(server_args(ctx, slots)?)
        .args(["--relay", &relay.to_string(), "--room", &room.0]);
    spawn(command)
}

/// Start a battle gui playing `side` in the battle of the room `room` of `relay`
pub fn join_relay_battle(
    app_dir: &Path,
    battle_args: &[String],
    side: Side,
    relay: SocketAddr,
    room: &RoomCode,
) -> Result<Child, String> {
    let mut command = Command::new(bin(BATTLE_GUI_BIN));
    command
        .args(["--side", side_arg(side)])
        .args(battle_args)
        .args(["relay", &relay.to_string(), &room.0])
        .args(["--mods", MODS_FOLDER, "--worlds", MAPS_FOLDER])
        .arg("--cache")
        .arg(server_cache(app_dir))
        .env("BEVY_ASSET_ROOT", current_dir()?);
    spawn(command)
}

/// Player squads are the chosen ones, opposite side ones are the scenario default ones
fn solo_slots(ctx: &PageContext, player: Side) -> Result<BySide<Vec<Option<usize>>>, String> {
    let game = ctx.current_game.as_ref().ok_or("No current game")?;
    let (_, scenario) = ctx.selected().ok_or("No scenario selected")?;
    let opponent = player.opposite();
    let deployment = load_deployment(&game.dir(ctx.app_dir), opponent)?;
    let scenario_side = scenario.side(opponent);
    let defaults = default_slots(
        &deployment,
        &scenario_side.default,
        scenario_side.squad_count,
    );

    Ok(BySide::from_fn(|side| match side == player {
        true => ctx.squad_slots.clone(),
        false => defaults.clone(),
    }))
}

/// World server arguments of the current game battle with `slots` squads of each side: battle
/// deployments are written in game folder. Battle end state is saved in game folder.
fn server_args(
    ctx: &PageContext,
    slots: &BySide<Vec<Option<usize>>>,
) -> Result<Vec<OsString>, String> {
    let game = ctx.current_game.as_ref().ok_or("No current game")?;
    let (battle, scenario) = ctx.selected().ok_or("No scenario selected")?;
    let Game::Battle(battle_game) = game;
    let dir = game.dir(ctx.app_dir);
    let spawns = battle_spawn_zones(
        battle_game.spawns.as_ref(),
        &scenario.side(Side::A).start_spawn_zones,
        &scenario.side(Side::B).start_spawn_zones,
    );

    let mut args: Vec<OsString> = vec![
        Path::new(MODS_FOLDER).join(ctx.selected_mod).into(),
        Path::new(MAPS_FOLDER).join(battle.map()).into(),
    ];
    for side in [Side::A, Side::B] {
        let deployment = write_battle_deployment(&dir, side, slots.get(side))?;
        let letter = side_arg(side);
        let scenario_side = scenario.side(side);
        args.push(format!("--deployment-{letter}").into());
        args.push(dir.join(battle_deployment_file(side)).into());
        args.push(format!("--spawns-{letter}").into());
        args.push(zone_names(spawns.get(side)).into());
        for (type_, count) in scenario_side.supports.iter() {
            args.push(format!("--support-{letter}").into());
            args.push(format!("{}={count}", type_.name()).into());
        }
        if let Some(order) = scenario_side.order {
            args.push(format!("--order-{letter}").into());
            args.push(order.arg_name().into());
        }
        for (uuid, place) in squad_places(&deployment, &scenario_side.places) {
            args.push("--place".into());
            args.push(format!("{uuid}={place}").into());
        }
    }

    let state = dir.join(WORLD_STATE_FILE);
    if state.is_file() {
        args.push("--persisted".into());
        args.push(state.clone().into());
    }
    args.push(format!("--end=save-map-persist-to:{}", state.display()).into());
    args.push("--cache".into());
    args.push(server_cache(ctx.app_dir).into());

    Ok(args)
}

/// AI arguments of sides played by an AI (debug feature can change them)
fn ai_args(ctx: &PageContext, player: Side) -> Result<Vec<String>, String> {
    let (_, scenario) = ctx.selected().ok_or("No scenario selected")?;
    Ok([Side::A, Side::B]
        .into_iter()
        .filter_map(|side| {
            let kind = ctx.ais.get(side).resolve(side, player, scenario)?;
            Some([
                format!("--ai-{}", side_arg(side)),
                kind.arg_name().to_string(),
            ])
        })
        .flatten()
        .collect())
}

/// Side letter of command line arguments (like `--side a`)
fn side_arg(side: Side) -> &'static str {
    match side {
        Side::A => "a",
        Side::B => "b",
    }
}

fn zone_names(zones: &[SpawnZoneName]) -> String {
    zones
        .iter()
        .map(|zone| zone.0.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

/// Derived files of world servers (shared by battle guis of relay battles)
fn server_cache(app_dir: &Path) -> PathBuf {
    oc_game::cache_dir(app_dir).join(SERVER_CACHE_FOLDER)
}

/// Gui assets are in the `assets` folder of current folder (like mods, maps, etc.)
fn current_dir() -> Result<PathBuf, String> {
    std::env::current_dir().map_err(|e| format!("Current folder: {e}"))
}

fn spawn(mut command: Command) -> Result<Child, String> {
    command
        .spawn()
        .map_err(|e| format!("Start {}: {e}", command.get_program().display()))
}

/// Spawn zones owned by side A and B at battle start: the ones owned at previous battle end
/// (`game_spawns`) when any, elsewhere scenario start spawn zones.
fn battle_spawn_zones(
    game_spawns: Option<&BySide<Vec<String>>>,
    a_start: &[SpawnZoneName],
    b_start: &[SpawnZoneName],
) -> BySide<Vec<SpawnZoneName>> {
    match game_spawns {
        Some(spawns) => BySide::from_fn(|side| {
            spawns
                .get(side)
                .iter()
                .cloned()
                .map(SpawnZoneName)
                .collect()
        }),
        None => BySide::new(a_start.to_vec(), b_start.to_vec()),
    }
}

/// Binary `name`: next to current executable, elsewhere from PATH
#[cfg(not(feature = "debug"))]
pub fn bin(name: &str) -> PathBuf {
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .map(|exe| exe.with_file_name(&name))
        .filter(|path| path.exists())
        .unwrap_or_else(|| PathBuf::from(name))
}

/// Debug binary `name`: searched in `target/debug` of current executable, current folder or
/// sources ancestors
#[cfg(feature = "debug")]
pub fn bin(name: &str) -> PathBuf {
    let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let starts = [
        std::env::current_exe().ok(),
        std::env::current_dir().ok(),
        Some(PathBuf::from(env!("CARGO_MANIFEST_DIR"))),
    ];

    starts
        .iter()
        .flatten()
        .flat_map(|start| start.ancestors())
        .flat_map(|dir| [dir.join("target"), dir.to_path_buf()])
        .map(|target| target.join("debug").join(&name))
        .find(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

fn squad_places(deployment: &Deployment, places: &[SquadPlace]) -> Vec<(SquadUuid, String)> {
    let mut taken = vec![false; deployment.squads.len()];

    places
        .iter()
        .filter_map(|place| {
            let index = deployment
                .squads
                .iter()
                .enumerate()
                .position(|(i, squad)| !taken[i] && squad.label == place.squad())?;
            taken[index] = true;
            Some((deployment.squads[index].uuid, place.place().to_string()))
        })
        .collect()
}

/// Side deployment (all available squads) from game folder
pub fn load_deployment(dir: &Path, side: Side) -> Result<Deployment, String> {
    let path = dir.join(new_battle::deployment_file(side));
    Deployment::from_file(&path).map_err(|e| format!("{e:#}"))
}

/// Update side A and B deployments files, game deaths file and game status with world state
pub fn apply_world_state(app_dir: &Path, game: &mut Game, state: &State) -> Result<(), String> {
    let dir = game.dir(app_dir);
    let Game::Battle(battle) = game;
    let mod_ = Mod::load(&Path::new(MODS_FOLDER).join(&battle.mod_name), None)
        .map_err(|e| format!("Load mod '{}': {e}", battle.mod_name))?;
    let states: HashMap<_, &IndividualState> =
        state.individuals.iter().map(|i| (i.uuid, i)).collect();
    let mut deaths = Deaths::load(&dir)?;

    for side in [Side::A, Side::B] {
        let mut deployment = load_deployment(&dir, side)?;

        for squad in &mut deployment.squads {
            for individual in &mut squad.individuals {
                if let Some(state) = states.get(&individual.uuid) {
                    individual.status = Status::from(&state.status);
                    individual.weapons = weapons(&mod_, &state.weapons);
                }
            }
            let (dead, alive) = std::mem::take(&mut squad.individuals)
                .into_iter()
                .partition(|individual| individual.status == Status::Dead);
            squad.individuals = alive;
            deaths.0[side].extend(dead.into_iter().map(|individual| Dead {
                squad: squad.label.clone(),
                individual,
            }));
        }
        // Squads where all individuals are dead
        deployment
            .squads
            .retain(|squad| !squad.individuals.is_empty());

        write_deployment(&dir.join(new_battle::deployment_file(side)), &deployment)?;
    }
    deaths.save(&dir)?;

    battle.deaths = deaths.counts();
    battle.spawns = Some(
        state
            .spawns
            .as_ref()
            .map(|zones| zones.iter().map(|zone| zone.0.clone()).collect()),
    );
    battle.update_status(state.flags.iter().map(|(_, ownership)| ownership.owner()));

    Ok(())
}

/// Deployment (mod names) form of world individual weapons (mod indexes)
fn weapons(mod_: &Mod, weapons: &oc_individual::Weapons) -> Weapons {
    Weapons {
        main: weapons
            .primary
            .as_ref()
            .map(|weapon| mod_.weapon(weapon.i).name().to_string()),
        anti_tank: weapons
            .anti_tank
            .as_ref()
            .map(|weapon| mod_.weapon(weapon.i).name().to_string()),
        support: weapons
            .support
            .as_ref()
            .map(|weapon| mod_.weapon(weapon.i).name().to_string()),
        grenades: weapons
            .grenades
            .iter()
            .map(|grenade| mod_.grenade(*grenade).name.clone())
            .collect(),
    }
}

fn write_deployment(path: &Path, deployment: &Deployment) -> Result<(), String> {
    oc_root::format::write_yaml(path, deployment).map_err(|e| e.to_string())
}

fn write_battle_deployment(
    dir: &Path,
    side: Side,
    slots: &[Option<usize>],
) -> Result<Deployment, String> {
    let deployment = load_deployment(dir, side)?;
    let mut squads: Vec<_> = deployment.squads.into_iter().map(Some).collect();
    let squads = slots
        .iter()
        .flatten()
        .filter_map(|index| squads.get_mut(*index).and_then(Option::take))
        .collect();
    let deployment = Deployment {
        squads,
        spawns: vec![],
    };

    write_deployment(&dir.join(battle_deployment_file(side)), &deployment)?;
    Ok(deployment)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(values: &[&str]) -> Vec<SpawnZoneName> {
        values.iter().map(|v| SpawnZoneName::new(*v)).collect()
    }

    fn squad(label: &str) -> oc_deployment::deployment::squad::Squad {
        oc_deployment::deployment::squad::Squad {
            uuid: SquadUuid::new_v4(),
            label: label.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn squad_places_by_label() {
        let deployment = Deployment {
            squads: vec![squad("Riffle"), squad("Mg34"), squad("Riffle")],
            spawns: vec![],
        };
        let place = |squad: &str, place: &str| SquadPlace(squad.into(), place.into());
        let places = [
            place("Riffle", "1"),
            place("Riffle", "2"),
            place("Riffle", "3"),
            place("Bren", "4"),
            place("Mg34", "5"),
        ];

        let placed = squad_places(&deployment, &places);

        let uuid = |i: usize| deployment.squads[i].uuid;
        assert_eq!(
            placed,
            vec![
                (uuid(0), "1".to_string()),
                (uuid(2), "2".to_string()),
                (uuid(1), "5".to_string()),
            ]
        );
    }

    #[test]
    fn first_battle_uses_scenario_start_spawn_zones() {
        let spawns = battle_spawn_zones(None, &names(&["A1"]), &names(&["B1", "B2"]));

        assert_eq!(spawns, BySide::new(names(&["A1"]), names(&["B1", "B2"])));
    }

    #[test]
    fn next_battle_uses_previous_battle_spawn_zones() {
        let previous = BySide::new(vec!["A1".into(), "B1".into()], vec!["B2".into()]);

        let spawns = battle_spawn_zones(Some(&previous), &names(&["A1"]), &names(&["B1", "B2"]));

        assert_eq!(spawns, BySide::new(names(&["A1", "B1"]), names(&["B2"])));
    }
}
