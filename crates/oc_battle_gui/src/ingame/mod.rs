use bevy::prelude::*;
use oc_network::ToServer;
use oc_root::Wcfg;
use oc_utils::let_some;
use oc_world::resume::{EndResume, WorldResume};

#[cfg(feature = "debug")]
use crate::ingame::debug::visibility::ShowVisibility;
use crate::{
    ingame::{
        behavior::BehaviorPlugin,
        crater::CraterPlugin,
        decor::DecorPlugin,
        draw::world::WorldMapDisplay,
        height::HeightPlugin,
        hud::HudPlugin,
        individual::IndividualPlugin,
        input::InputPlugin,
        interior::InteriorPlugin,
        lov::LovPlugin,
        path::{DisplayPaths, PathGizmos, draw},
        projectile::ProjectilePlugin,
        squad::SquadPlugin,
        tile::TilePlugin,
        trace::TracePlugin,
        vehicle::VehiclePlugin,
        world::{
            on_adjust_minimap, on_despawn_world_map_background, on_spawn_minimap,
            on_spawn_visible_battle_square, on_spawn_world_map_background, on_update_battle_square,
        },
        wreck::WreckPlugin,
    },
    network::{self, output::ToServerEvent},
    replay::Replay,
    setup::spawn_camera2d,
    states::{AppState, GameConfig},
    window::{ActiveWindow, end::BattleEnd},
    world::WorldPlugin,
};

pub mod behavior;
pub mod camera;
pub mod collision;
pub mod crater;
#[cfg(feature = "debug")]
pub mod debug;
pub mod decor;
pub mod draw;
pub mod exit;
pub mod fade;
pub mod flag;
pub mod height;
pub mod hud;
pub mod individual;
pub mod init;
pub mod input;
pub mod interior;
pub mod lov;
pub mod mortar;
pub mod path;
pub mod physics;
pub mod projectile;
pub mod region;
pub mod ricochet;
pub mod spawn;
pub mod squad;
pub mod state;
pub mod symbol;
pub mod tile;
pub mod trace;
pub mod vehicle;
pub mod world;
pub mod wreck;

pub struct IngamePlugin;

#[derive(Debug, Event)]
pub struct FirstIngameEnter;

#[derive(Debug, Event)]
pub struct GameConfigReceived;

#[derive(Debug, Event, Deref)]
pub struct WorldResumeEvent(pub WorldResume);

#[derive(Debug, Event, Deref)]
pub struct EndResumeEvent(pub EndResume);

#[derive(Debug, Event)]
pub struct SwitchToWorldMap;

#[derive(Debug, Event)]
pub struct SwitchToBattleMap;

#[derive(Debug, Event)]
pub struct QuitHeightMap;

#[derive(Debug, Event)]
pub struct SwitchToHeightMap;

#[derive(Debug, Event)]
pub struct RestoreBattleCenter;

#[derive(Debug, Event)]
pub struct SetBattlePhase(
    BattlePhase,
    // Only read by oc_examples
    #[allow(dead_code)] Option<oc_root::battle::End>,
);

impl SetBattlePhase {
    pub fn new(phase: oc_root::battle::BattlePhase) -> Self {
        let end = match phase {
            oc_root::battle::BattlePhase::End(end) => Some(end),
            _ => None,
        };
        Self(phase.into(), end)
    }

    pub fn phase(&self) -> BattlePhase {
        self.0
    }

    // Only used by oc_examples
    #[allow(dead_code)]
    pub fn end(&self) -> Option<oc_root::battle::End> {
        self.1
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, States)]
pub enum BattlePhase {
    #[default]
    Deployment,
    Fight,
    End,
}

impl BattlePhase {
    fn hud_button_label(&self) -> &str {
        match self {
            BattlePhase::Deployment => "Fight",
            BattlePhase::Fight => "Cease-fire",
            BattlePhase::End => "End",
        }
    }
}

impl From<oc_root::battle::BattlePhase> for BattlePhase {
    fn from(value: oc_root::battle::BattlePhase) -> Self {
        match value {
            oc_root::battle::BattlePhase::Deployment => BattlePhase::Deployment,
            oc_root::battle::BattlePhase::Fight => BattlePhase::Fight,
            oc_root::battle::BattlePhase::End(_) => BattlePhase::End,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, States)]
pub enum InGameState {
    #[default]
    Battle,
    Height,
    World,
}

impl Plugin for IngamePlugin {
    fn build(&self, app: &mut App) {
        app.init_gizmo_group::<PathGizmos>()
            .add_plugins(InputPlugin)
            .add_plugins(WorldPlugin)
            .add_plugins(HeightPlugin)
            .add_plugins(symbol::SymbolPlugin)
            .add_plugins(HudPlugin)
            .add_plugins(oc_utils::bevy::button::ButtonPlugin)
            .add_plugins(IndividualPlugin)
            .add_plugins(SquadPlugin)
            .add_plugins(ProjectilePlugin)
            .add_plugins(CraterPlugin)
            .add_plugins(VehiclePlugin)
            .add_plugins(WreckPlugin)
            .add_plugins(DecorPlugin)
            .add_plugins(BehaviorPlugin)
            .add_plugins(LovPlugin)
            .add_plugins(InteriorPlugin)
            .add_plugins(TilePlugin)
            .add_plugins(TracePlugin)
            .add_plugins(exit::plugin)
            .add_plugins(fade::plugin)
            .init_resource::<DisplayPaths>()
            .init_resource::<spawn::ShownSpawnZones>()
            .add_observer(on_game_config_received)
            .add_observer(on_end_resume)
            .add_observer(on_update_battle_square)
            .add_observer(on_spawn_minimap)
            .add_observer(on_adjust_minimap)
            .add_observer(on_spawn_visible_battle_square)
            .add_observer(on_spawn_world_map_background)
            .add_observer(on_despawn_world_map_background)
            .add_observer(region::on_listening_region)
            .add_observer(region::on_forgotten_region)
            .add_observer(projectile::on_forgot_projectile)
            .add_observer(on_switch_to_world_map)
            .add_observer(on_switch_to_battle_map)
            .add_observer(on_switch_to_height_map)
            .add_observer(on_quit_height_map)
            .add_observer(on_restore_battle_center)
            .add_observer(path::on_compute_display_paths)
            // .add_observer(on_forgotten_region)
            .add_observer(physics::on_physics_event)
            .add_observer(spawn::on_show_spawn_zones)
            .add_observer(spawn::on_hide_spawn_zones)
            .add_systems(Update, spawn::apply_spawn_zones)
            .add_systems(
                Update,
                spawn::sync_world_map_spawn_zones
                    .after(spawn::apply_spawn_zones)
                    .run_if(in_state(AppState::InGame))
                    .run_if(in_state(InGameState::World)),
            )
            .add_observer(on_set_battle_phase)
            .add_observer(flag::on_update_flags)
            .add_systems(
                Update,
                flag::hovered
                    .run_if(in_state(AppState::InGame))
                    .run_if(in_state(InGameState::Battle)),
            )
            // TODO: despawn entities on OnExit(AppState::InGame)
            .add_systems(Startup, (path::setup,))
            .add_systems(Startup, (init::init,))
            .add_systems(
                OnEnter(AppState::InGame),
                (init::refresh, init::spawn_world_map),
            )
            .add_systems(
                Update,
                (path::draw,)
                    .run_if(in_state(AppState::InGame))
                    .run_if(in_state(InGameState::Battle)),
            );

        app.init_gizmo_group::<collision::CollisionGizmos>()
            .add_systems(Startup, collision::setup)
            .add_observer(collision::on_collision)
            .add_systems(
                Update,
                collision::show_collisions
                    .run_if(in_state(AppState::InGame))
                    .run_if(in_state(InGameState::Battle)),
            );

        app.init_gizmo_group::<ricochet::RicochetGizmos>()
            .init_resource::<ricochet::Ricochets>()
            .add_systems(Startup, ricochet::setup)
            .add_observer(ricochet::on_ricochet)
            .add_systems(
                Update,
                ricochet::show_ricochets
                    .run_if(in_state(AppState::InGame))
                    .run_if(in_state(InGameState::Battle)),
            );

        #[cfg(feature = "debug")]
        app.init_gizmo_group::<debug::behavior::HideEngageDistanceGizmos>()
            .init_gizmo_group::<debug::accuracy::AccuracyGizmos>()
            .init_resource::<ShowVisibility>()
            .init_resource::<debug::accuracy::ShowAccuracy>()
            .init_resource::<debug::accuracy::Accuracies>()
            .add_systems(Startup, debug::behavior::setup)
            .add_systems(Startup, debug::accuracy::setup)
            .add_observer(debug::accuracy::on_toggle_show_accuracy)
            .add_systems(
                bevy_egui::EguiPrimaryContextPass,
                debug::accuracy::show_accuracies_panel
                    .run_if(in_state(AppState::InGame))
                    .run_if(in_state(InGameState::Battle)),
            )
            .add_observer(region::debug::on_listening_region)
            .add_observer(region::debug::on_spawn_region_wire_frame_debug)
            .add_observer(region::debug::on_forgotten_region)
            .add_observer(region::debug::on_despawn_region_wire_frame_debug)
            .add_observer(debug::visibility::on_toggle_show_formation_positions)
            .add_systems(
                Update,
                (
                    debug::visibility::show_visibilities,
                    debug::behavior::show_hide_engage_distances,
                    (
                        debug::accuracy::compute_accuracies,
                        debug::accuracy::draw_accuracies,
                    )
                        .chain(),
                )
                    .run_if(in_state(AppState::InGame))
                    .run_if(in_state(InGameState::Battle)),
            );
        // .add_observer(init::on_first_ingame_enter)
    }
}

fn on_restore_battle_center(
    _: On<RestoreBattleCenter>,
    state: Res<camera::State>,
    mut camera: Single<&mut Transform, With<Camera2d>>,
) {
    let_some!(previously = state.previously, return);

    tracing::debug!("Restore battle center ({previously:?})");
    camera.translation.x = previously.x;
    camera.translation.y = previously.y;
    camera.translation.z = previously.z;
    camera.rotation = camera::rotation::yaw_rotation(state.yaw);
}

pub fn on_switch_to_battle_map(
    _: On<SwitchToBattleMap>,
    mut ingame: ResMut<NextState<InGameState>>,
    mut state: ResMut<camera::State>,
) {
    tracing::debug!("Set camera focus on Battle");
    state.focus = camera::Focus::Battle;

    tracing::debug!("Set game state to battle");
    *ingame = NextState::Pending(InGameState::Battle);
}

pub fn on_switch_to_height_map(
    _: On<SwitchToHeightMap>,
    mut commands: Commands,
    camera2d: Single<(Entity, &Transform), With<Camera2d>>,
    window: Single<&Window>,
    mut ingame: ResMut<NextState<InGameState>>,
    mut state: ResMut<camera::State>,
) {
    tracing::debug!("Switch to height map");

    // Camera2d is centered on the window and not scaled: its translation is the window center.
    // (Its `GlobalTransform` is not used because it is not yet updated when the camera has just
    // been moved, ex. by `RestoreBattleCenter` when coming from world map)
    let (camera2d, transform) = *camera2d;
    let center = transform.translation.truncate();
    let height = window.resolution.height();

    commands.entity(camera2d).despawn();
    *ingame = NextState::Pending(InGameState::Height);
    height::setup_camera3d(&mut commands, center, height, state.yaw);
    height::setup_light3d(&mut commands);

    tracing::debug!("Set game state to height");
    *ingame = NextState::Pending(InGameState::Height);

    tracing::debug!("Set camera focus on Height");
    state.focus = camera::Focus::Height;

    tracing::debug!("Trigger spawn height (center={center:?}");
    commands.trigger(height::Spawn(center));
}

pub fn on_quit_height_map(
    _: On<QuitHeightMap>,
    mut commands: Commands,
    camera3d: Single<(Entity, &height::OrbitCamera), With<Camera3d>>,
    light3d: Single<Entity, With<DirectionalLight>>,
    mut state: ResMut<camera::State>,
) {
    let (camera3d, orbit) = *camera3d;

    // Battle map must be displayed where the height map was moved (same world coordinates)
    let center = orbit.target.truncate();
    tracing::debug!("Set battle center to height map center ({center:?})");
    let z = state.previously.map(|p| p.z).unwrap_or_default();
    state.previously = Some(oc_root::geo::ScreenVec3::new(center.x, center.y, z));
    // Battle map keeps the height map orientation (applied by `RestoreBattleCenter`)
    state.yaw = orbit.yaw;
    commands.trigger(camera::move_::UpdateVisibleBattleSquare(center));
    commands.trigger(camera::region::UpdateRegions(center));

    tracing::debug!("Despawn camera3d");
    commands.entity(camera3d).despawn();

    tracing::debug!("Despawn light3d");
    commands.entity(*light3d).despawn();

    tracing::debug!("Spawn camera2d");
    spawn_camera2d(&mut commands);
}

pub fn on_switch_to_world_map(
    _: On<SwitchToWorldMap>,
    w: Res<Wcfg>,
    mut camera: Single<&mut Transform, With<Camera2d>>,
    mut state: ResMut<camera::State>,
    window: Single<&Window>,
    mut ingame: ResMut<NextState<InGameState>>,
) {
    tracing::debug!("Switch to world map");
    let_some!(w = &w.0, return);

    let display = WorldMapDisplay::from_env(w, window.size(), state.yaw);
    tracing::debug!("Set camera focus on World");
    state.focus = camera::Focus::World;
    camera.translation.x = display.camera.x;
    camera.translation.y = display.camera.y;
    // Same orientation as the battle map
    camera.rotation = camera::rotation::yaw_rotation(state.yaw);

    tracing::debug!("Set game state to world");
    *ingame = NextState::Pending(InGameState::World);
}

fn on_game_config_received(
    _: On<GameConfigReceived>,
    mut commands: Commands,
    network_state: Res<network::state::State>,
) {
    let_some!(identity = &network_state.identity, return);
    commands.trigger(ToServerEvent(ToServer::RequestInit(identity.clone())));
}

fn on_set_battle_phase(
    event: On<SetBattlePhase>,
    mut commands: Commands,
    mut phase: ResMut<NextState<BattlePhase>>,
    mut end: ResMut<BattleEnd>,
    mut window: ResMut<NextState<ActiveWindow>>,
    g: Res<GameConfig>,
    replay: Res<Replay>,
) {
    *phase = NextState::Pending(event.0);

    match event.0 {
        BattlePhase::Deployment => {
            crate::fx::play_phase_start(&mut commands, &g, BattlePhase::Deployment)
        }
        BattlePhase::Fight => {
            commands.trigger(spawn::HideSpawnZones);
            crate::fx::play_phase_start(&mut commands, &g, BattlePhase::Fight);
        }
        BattlePhase::End => {
            // No need to wait battle save if it is a replay or if server doesn't persist it.
            // Battle summary may already be received.
            let persisted = g.0.as_ref().is_none_or(|g| g.persist);
            end.resumed |= replay.0.is_some() || !persisted;
            window.set(ActiveWindow::BattleEnd);
        }
    }
}

/// Battle summary is sent by server once battle end is persisted: closing is now safe
fn on_end_resume(
    _: On<EndResumeEvent>,
    mut end: ResMut<BattleEnd>,
    mut window: ResMut<NextState<ActiveWindow>>,
) {
    end.resumed = true;
    window.set(ActiveWindow::BattleEnd);
}
