// WARNING: AI generated module
use bevy::{
    asset::RenderAssetUsages,
    ecs::system::SystemParam,
    image::ImageSampler,
    light::NotShadowCaster,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use oc_root::geo::WorldVec2;
use oc_utils::{d2::bounding_box, polygon::Polygon};
use oc_world::spawn::SpawnZone;

use crate::ingame::spawn::{HideSpawnZones, OwnSpawnZone};

/// Mask pixels by region tile (on each axis)
const MASK_PIXELS_BY_TILE: u32 = 2;
/// Overlay is drawn a little above the terrain, to not mix with it
const OVERLAY_Z: f32 = 1.;

#[derive(Component)]
pub(super) struct SpawnZonesOverlay;

/// Displayed (not owned) zones, with the darkening opacity of their battle map material
#[derive(SystemParam)]
pub(super) struct ShadedZones<'w, 's> {
    zones: Query<
        'w,
        's,
        (
            &'static SpawnZone,
            &'static Visibility,
            &'static MeshMaterial2d<ColorMaterial>,
        ),
        Without<OwnSpawnZone>,
    >,
    materials: Res<'w, Assets<ColorMaterial>>,
}

impl ShadedZones<'_, '_> {
    pub(super) fn get(&self) -> Vec<(&SpawnZone, f32)> {
        self.zones
            .iter()
            .filter_map(|(zone, visibility, material)| {
                if *visibility == Visibility::Hidden {
                    return None;
                }
                let alpha = self.materials.get(&material.0)?.color.alpha();
                (alpha > 0.).then_some((zone, alpha))
            })
            .collect()
    }
}

/// Overlay of a region (world rect from `origin`, of `size` pixels and `tiles` tiles), drawn
/// above its terrain `mesh` placed at `transform`. None when no zone covers the region.
#[allow(clippy::too_many_arguments)]
pub(super) fn overlay(
    origin: WorldVec2,
    size: Vec2,
    tiles: UVec2,
    zones: &[(&SpawnZone, f32)],
    mesh: Handle<Mesh>,
    transform: Transform,
    images: &mut Assets<Image>,
    materials: &mut Assets<StandardMaterial>,
) -> Option<impl Bundle> {
    let resolution = tiles * MASK_PIXELS_BY_TILE;
    let data = mask(origin, size, resolution, zones)?;
    let mut image = Image::new(
        Extent3d {
            width: resolution.x,
            height: resolution.y,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::linear();
    let material = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        base_color_texture: Some(images.add(image)),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        ..default()
    });

    Some((
        SpawnZonesOverlay,
        NotShadowCaster,
        Mesh3d(mesh),
        MeshMaterial3d(material),
        Transform {
            translation: transform.translation + Vec3::Z * OVERLAY_Z,
            ..transform
        },
    ))
}

/// Black RGBA pixels (rows from region top, which is its smallest world y) with the opacity of the
/// zones covering them. None when no pixel is covered.
fn mask(
    origin: WorldVec2,
    size: Vec2,
    resolution: UVec2,
    zones: &[(&SpawnZone, f32)],
) -> Option<Vec<u8>> {
    let start = Vec2::from(origin);
    let end = start + size;
    // Zones overlapping the region, with their bounding box to skip polygon tests
    let zones: Vec<_> = zones
        .iter()
        .map(|(zone, alpha)| {
            let (min, max) = bounding_box(zone.points.iter().map(|p| Vec2::from(*p)));
            (zone, *alpha, min, max)
        })
        .filter(|(_, _, min, max)| min.cmplt(end).all() && max.cmpgt(start).all())
        .collect();
    if zones.is_empty() {
        return None;
    }

    let pixel = size / resolution.as_vec2();
    let mut covered = false;
    let mut data = Vec::with_capacity((resolution.x * resolution.y * 4) as usize);
    for y in 0..resolution.y {
        for x in 0..resolution.x {
            let point = start + (Vec2::new(x as f32, y as f32) + 0.5) * pixel;
            let alpha = zones
                .iter()
                .filter(|(zone, _, min, max)| {
                    point.cmpge(*min).all()
                        && point.cmple(*max).all()
                        && zone.contains(WorldVec2::new(point.x, point.y))
                })
                .map(|(_, alpha, _, _)| *alpha)
                .fold(0., f32::max);
            covered |= alpha > 0.;
            data.extend_from_slice(&[0, 0, 0, (alpha * 255.).round() as u8]);
        }
    }

    covered.then_some(data)
}

/// Fight started (or zones hidden) while on height map
pub(super) fn on_hide_spawn_zones(
    _: On<HideSpawnZones>,
    mut commands: Commands,
    overlays: Query<Entity, With<SpawnZonesOverlay>>,
) {
    for entity in &overlays {
        commands.entity(entity).despawn();
    }
}

#[cfg(test)]
mod tests {
    use oc_world::spawn::SpawnZoneName;

    use super::*;

    fn zone(points: [(f32, f32); 4]) -> SpawnZone {
        let points: Vec<WorldVec2> = points.iter().map(|(x, y)| WorldVec2::new(*x, *y)).collect();
        SpawnZone {
            name: SpawnZoneName("zone".to_string()),
            start: points[0],
            points,
        }
    }

    fn alpha(data: &[u8], resolution: UVec2, x: u32, y: u32) -> u8 {
        data[((y * resolution.x + x) * 4 + 3) as usize]
    }

    #[test]
    fn mask_darkens_pixels_in_zone_with_rows_from_region_top() {
        // Given: region (100, 200) -> (140, 240), zone covering its top half
        let zone = zone([(0., 0.), (500., 0.), (500., 220.), (0., 220.)]);
        let resolution = UVec2::new(4, 4);

        // When
        let data = mask(
            WorldVec2::new(100., 200.),
            Vec2::new(40., 40.),
            resolution,
            &[(&zone, 0.5)],
        )
        .expect("Region is covered");

        // Then
        assert_eq!(alpha(&data, resolution, 0, 0), 128);
        assert_eq!(alpha(&data, resolution, 3, 1), 128);
        assert_eq!(alpha(&data, resolution, 0, 2), 0);
        assert_eq!(alpha(&data, resolution, 3, 3), 0);
    }

    #[test]
    fn mask_keeps_most_opaque_overlapping_zone() {
        let a = zone([(0., 0.), (50., 0.), (50., 50.), (0., 50.)]);
        let b = zone([(0., 0.), (20., 0.), (20., 20.), (0., 20.)]);
        let resolution = UVec2::new(2, 2);

        let data = mask(
            WorldVec2::new(0., 0.),
            Vec2::new(40., 40.),
            resolution,
            &[(&a, 0.2), (&b, 0.6)],
        )
        .expect("Region is covered");

        assert_eq!(alpha(&data, resolution, 0, 0), 153);
        assert_eq!(alpha(&data, resolution, 1, 1), 51);
    }

    #[test]
    fn no_mask_when_no_zone_covers_region() {
        let zone = zone([(0., 0.), (50., 0.), (50., 50.), (0., 50.)]);

        let data = mask(
            WorldVec2::new(100., 100.),
            Vec2::new(40., 40.),
            UVec2::new(4, 4),
            &[(&zone, 0.5)],
        );

        assert!(data.is_none());
    }
}
