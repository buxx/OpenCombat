use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use geo::TriangulateEarcut;
use oc_root::{SPAWN_ZONE_ENEMY_OPACITY, SPAWN_ZONE_NONE_OPACITY, Wcfg, WorldConfig};
use oc_utils::{let_ok, let_some};
use oc_world::spawn::{SpawnZone, SpawnZoneName};

use crate::{
    ingame::{
        camera,
        draw::{Z_SPAWN_ZONE, Z_WORLD_MAP_SPAWN_ZONE, world::WorldMapDisplay},
    },
    network,
};

/// Spawn zone owned by the player side
#[derive(Debug, Component)]
pub struct OwnSpawnZone;

/// World map copy of a spawn zone (the entity), sharing its mesh and material
#[derive(Debug, Component)]
pub struct WorldMapSpawnZone(Entity);

#[derive(Debug, Clone, Event)]
pub struct ShowSpawnZones(pub Vec<SpawnZoneName>, pub Vec<SpawnZoneName>);

#[derive(Debug, Default, Resource)]
pub struct ShownSpawnZones(pub Option<ShowSpawnZones>);

#[derive(Debug, Event)]
pub struct HideSpawnZones;

pub fn spawn_zone(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<ColorMaterial>,
    w: &WorldConfig,
    spawn_zone: SpawnZone,
) {
    tracing::trace!(name="spawn-spawn-zone", zone=?spawn_zone.name);
    let polygon = spawn_zone.bevy_polygon(w);
    let mesh = polygon_mesh(&polygon);
    let color = Color::srgba(0., 0., 0., 0.);

    commands.spawn((
        Name::new(spawn_zone.name.0.clone()),
        Mesh2d(meshes.add(mesh)),
        MeshMaterial2d(materials.add(color)),
        Transform::from_xyz(0., 0., Z_SPAWN_ZONE),
        Visibility::Hidden,
        spawn_zone,
    ));
}

/// Warning: AI generated function
fn polygon_mesh(polygon: &geo::Polygon<f32>) -> Mesh {
    let triangulation = polygon.earcut_triangles_raw();
    let positions: Vec<[f32; 3]> = triangulation
        .vertices
        .iter()
        .map(|v| [v[0], v[1], 0.])
        .collect();
    let indices: Vec<u32> = triangulation
        .triangle_indices
        .iter()
        .map(|i| *i as u32)
        .collect();

    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_indices(Indices::U32(indices))
}

pub fn on_show_spawn_zones(
    event: On<ShowSpawnZones>,
    mut commands: Commands,
    mut shown: ResMut<ShownSpawnZones>,
    network: Res<network::state::State>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    spawns: Query<
        (
            Entity,
            &Name,
            &mut Visibility,
            &MeshMaterial2d<ColorMaterial>,
        ),
        With<SpawnZone>,
    >,
) {
    shown.0 = Some(event.event().clone());
    let_some!(identity = &network.identity, return); // This event must be triggered after connection
    let side_a_zones = &event.0;
    let side_b_zones = &event.1;

    let (our_zones, their_zones) = match identity.side {
        oc_root::side::Side::A => (side_a_zones, side_b_zones),
        oc_root::side::Side::B => (side_b_zones, side_a_zones),
    };

    let our_zones_names: Vec<Name> = our_zones.iter().map(|z| Name::new(z.0.clone())).collect();
    let their_zones_names: Vec<Name> = their_zones.iter().map(|z| Name::new(z.0.clone())).collect();

    for (entity, name, mut visibility, handle) in spawns {
        let is_our = our_zones_names.contains(name);
        let is_their = their_zones_names.contains(name);

        let (visibility_, alpha) = if is_our {
            commands.entity(entity).try_insert(OwnSpawnZone);
            (Visibility::Hidden, 0.)
        } else {
            // Zone may be no more owned
            commands.entity(entity).try_remove::<OwnSpawnZone>();
            if is_their {
                (Visibility::Visible, SPAWN_ZONE_ENEMY_OPACITY)
            } else {
                (Visibility::Visible, SPAWN_ZONE_NONE_OPACITY)
            }
        };

        *visibility = visibility_;
        if let Some(mut material) = materials.get_mut(&handle.0) {
            material.color.set_alpha(alpha);
        }
    }
}

pub fn on_hide_spawn_zones(
    _: On<HideSpawnZones>,
    mut shown: ResMut<ShownSpawnZones>,
    mut spawns: Query<&mut Visibility, With<SpawnZone>>,
) {
    shown.0 = None;
    for mut visibility in &mut spawns {
        *visibility = Visibility::Hidden;
    }
}

/// Spawn zones are displayed on world map like on battle map (same mesh, material and visibility),
/// placed and scaled like the world map
#[allow(clippy::type_complexity)]
pub fn sync_world_map_spawn_zones(
    mut commands: Commands,
    w: Res<Wcfg>,
    window: Single<&Window>,
    camera: Res<camera::State>,
    zones: Query<
        (Entity, &Mesh2d, &MeshMaterial2d<ColorMaterial>, &Visibility),
        (With<SpawnZone>, Without<WorldMapSpawnZone>),
    >,
    mut copies: Query<(Entity, &WorldMapSpawnZone, &mut Transform, &mut Visibility)>,
) {
    let_some!(w = &w.0, return);

    let display = WorldMapDisplay::from_env(w, window.size(), camera.yaw);
    let transform = Transform {
        translation: display.start.extend(Z_WORLD_MAP_SPAWN_ZONE),
        scale: display.ratio.extend(1.),
        ..default()
    };

    let mut copied = vec![];
    for (entity, copy, mut transform_, mut visibility) in &mut copies {
        let_ok!((_, _, _, source) = zones.get(copy.0), {
            commands.entity(entity).despawn();
            continue;
        });
        copied.push(copy.0);
        if *transform_ != transform {
            *transform_ = transform;
        }
        if *visibility != *source {
            *visibility = *source;
        }
    }

    for (entity, mesh, material, visibility) in &zones {
        if !copied.contains(&entity) {
            commands.spawn((
                WorldMapSpawnZone(entity),
                mesh.clone(),
                material.clone(),
                transform,
                *visibility,
            ));
        }
    }
}
