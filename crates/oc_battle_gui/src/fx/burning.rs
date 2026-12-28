// WARNING: AI generated module
use bevy::prelude::*;
use bevy_hanabi::Gradient;
use bevy_hanabi::prelude::*;
use oc_network::GameConfig;
use oc_root::physics::Meters;

use super::particles::GlowTexture;
use crate::ingame::draw::{Z_EXPLOSION, Z_VEHICLE};

/// Burning effects are vehicle children: their z is relative to the vehicle one. Fire is drawn
/// just above the chassis, smoke above individuals, vehicles and explosions.
const Z_FIRE: f32 = 0.02;
const Z_SMOKE: f32 = Z_EXPLOSION + 0.3 - Z_VEHICLE;

/// Fire flames are born in a disc of this diameter around the vehicle center
const FIRE_DIAMETER: Meters = Meters(3.);
/// Flame size at birth
const FLAME_SIZE: Meters = Meters(3.);
const FLAMES_PER_SECOND: f32 = 60.;
const FLAME_LIFETIME: f32 = 0.5;
/// Flames rise (drift with the wind) at this speed
const FLAME_SPEED: Meters = Meters(1.5);

/// Smoke puffs are born on the fire then drift with the wind and grow
const SMOKE_START_SIZE: Meters = Meters(2.5);
const SMOKE_END_SIZE: Meters = Meters(16.);
const PUFFS_PER_SECOND: f32 = 12.;
const PUFF_LIFETIME: f32 = 12.;
/// Puffs drift with the wind at this speed (plus a random part of it)
const WIND_SPEED: Meters = Meters(2.);
/// Wind direction on screen (normalized)
const WIND: Vec2 = Vec2::new(0.6, 0.8);
const SMOKE_MAX_ALPHA: f32 = 0.75;

/// Fire and smoke column on destroyed vehicle `vehicle` (entity). `chassis_rotation` (constant as
/// a destroyed vehicle doesn't move anymore) is compensated so the wind is the same for all
/// vehicles.
pub fn spawn(
    commands: &mut Commands,
    effects: &mut Assets<EffectAsset>,
    glow: &GlowTexture,
    g: &GameConfig,
    vehicle: Entity,
    chassis_rotation: Quat,
) {
    let rotation = chassis_rotation.inverse();
    let fire = effects.add(fire(g));
    let smoke = effects.add(smoke(g));

    commands.entity(vehicle).with_children(|parent| {
        parent.spawn((
            ParticleEffect::new(smoke),
            EffectMaterial {
                images: vec![glow.0.clone()],
            },
            Transform::from_xyz(0., 0., Z_SMOKE).with_rotation(rotation),
        ));
        parent.spawn((
            ParticleEffect::new(fire),
            EffectMaterial {
                images: vec![glow.0.clone()],
            },
            Transform::from_xyz(0., 0., Z_FIRE).with_rotation(rotation),
        ));
    });
}

/// Additive flickering flames: short life particles, yellow to dark red
fn fire(g: &GameConfig) -> EffectAsset {
    let rayon = FIRE_DIAMETER.pixels(&g.w) / 2.;
    let size = FLAME_SIZE.pixels(&g.w);
    let speed = FLAME_SPEED.pixels(&g.w);

    let mut color = Gradient::new();
    color.add_key(0.0, Vec4::new(1.0, 0.9, 0.5, 0.0));
    color.add_key(0.1, Vec4::new(1.0, 0.8, 0.3, 1.0));
    color.add_key(0.5, Vec4::new(1.0, 0.4, 0.1, 0.7));
    color.add_key(1.0, Vec4::new(0.6, 0.1, 0.0, 0.0));

    let mut size_ = Gradient::new();
    size_.add_key(0.0, Vec3::splat(size));
    size_.add_key(1.0, Vec3::splat(size * 0.4));

    let writer = ExprWriter::new();
    let init_pos = SetPositionCircleModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        axis: writer.lit(Vec3::Z).expr(),
        radius: writer.lit(rayon).expr(),
        dimension: ShapeDimension::Volume,
    };
    let velocity =
        writer.lit(WIND.extend(0.) * speed) * (writer.rand(ScalarType::Float) + writer.lit(0.5));
    let init_vel = SetAttributeModifier::new(Attribute::VELOCITY, velocity.expr());
    let init_age = SetAttributeModifier::new(Attribute::AGE, writer.lit(0.).expr());
    let lifetime = writer.lit(FLAME_LIFETIME) * (writer.rand(ScalarType::Float) + writer.lit(0.5));
    let init_lifetime = SetAttributeModifier::new(Attribute::LIFETIME, lifetime.expr());
    let mut module = writer.finish();
    module.add_texture_slot("glow", SlotDimension::D2);

    let capacity = (FLAMES_PER_SECOND * FLAME_LIFETIME * 2.).ceil() as u32;
    EffectAsset::new(
        capacity,
        SpawnerSettings::rate(FLAMES_PER_SECOND.into()),
        module,
    )
    .with_name("burning-fire")
    .with_alpha_mode(bevy_hanabi::AlphaMode::Add)
    .init(init_pos)
    .init(init_vel)
    .init(init_age)
    .init(init_lifetime)
    .render(ParticleTextureModifier {
        texture_slot: 0,
        sample_mapping: ImageSampleMapping::ModulateOpacityFromR,
    })
    .render(ColorOverLifetimeModifier::new(color))
    .render(SizeOverLifetimeModifier {
        gradient: size_,
        screen_space_size: false,
    })
}

/// Dark smoke column: puffs born on the fire drift with the wind, grow, lighten and fade
fn smoke(g: &GameConfig) -> EffectAsset {
    let rayon = FIRE_DIAMETER.pixels(&g.w) / 2.;
    let start = SMOKE_START_SIZE.pixels(&g.w);
    let end = SMOKE_END_SIZE.pixels(&g.w);
    let speed = WIND_SPEED.pixels(&g.w);

    let mut color = Gradient::new();
    // Linear colors: 0.01 is almost black on screen, 0.15 is mid grey
    color.add_key(0.0, Vec4::new(0.01, 0.01, 0.01, 0.0));
    color.add_key(0.05, Vec4::new(0.01, 0.01, 0.01, SMOKE_MAX_ALPHA));
    color.add_key(0.4, Vec4::new(0.05, 0.05, 0.05, SMOKE_MAX_ALPHA * 0.6));
    color.add_key(1.0, Vec4::new(0.15, 0.15, 0.15, 0.0));

    let mut size = Gradient::new();
    size.add_key(0.0, Vec3::splat(start));
    size.add_key(1.0, Vec3::splat(end));

    let writer = ExprWriter::new();
    let init_pos = SetPositionCircleModifier {
        center: writer.lit(Vec3::ZERO).expr(),
        axis: writer.lit(Vec3::Z).expr(),
        radius: writer.lit(rayon).expr(),
        dimension: ShapeDimension::Volume,
    };
    // Wind plus a random turbulence on both axes
    let turbulence = (writer.rand(VectorType::VEC3F) - writer.lit(Vec3::new(0.5, 0.5, 0.)))
        * writer.lit(Vec3::new(speed, speed, 0.));
    let wind = writer.lit(WIND.extend(0.) * speed)
        * (writer.rand(ScalarType::Float) * writer.lit(0.5) + writer.lit(0.75));
    let init_vel = SetAttributeModifier::new(Attribute::VELOCITY, (wind + turbulence).expr());
    let init_age = SetAttributeModifier::new(Attribute::AGE, writer.lit(0.).expr());
    let lifetime = writer.lit(PUFF_LIFETIME)
        * (writer.rand(ScalarType::Float) * writer.lit(0.4) + writer.lit(0.8));
    let init_lifetime = SetAttributeModifier::new(Attribute::LIFETIME, lifetime.expr());
    let mut module = writer.finish();
    module.add_texture_slot("glow", SlotDimension::D2);

    let capacity = (PUFFS_PER_SECOND * PUFF_LIFETIME * 1.5).ceil() as u32;
    EffectAsset::new(
        capacity,
        SpawnerSettings::rate(PUFFS_PER_SECOND.into()),
        module,
    )
    .with_name("burning-smoke")
    .with_alpha_mode(bevy_hanabi::AlphaMode::Blend)
    .init(init_pos)
    .init(init_vel)
    .init(init_age)
    .init(init_lifetime)
    .render(ParticleTextureModifier {
        texture_slot: 0,
        sample_mapping: ImageSampleMapping::ModulateOpacityFromR,
    })
    .render(ColorOverLifetimeModifier::new(color))
    .render(SizeOverLifetimeModifier {
        gradient: size,
        screen_space_size: false,
    })
}
