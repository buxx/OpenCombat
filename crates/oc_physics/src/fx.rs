use oc_mod::explosion::ExplosionSprite;
use oc_mod::sound::SoundIndex;
use oc_root::geo::{WorldVec2, WorldVec3};
use oc_root::physics::{Meters, Seconds};

#[oc_derive::archivable]
#[derive(Debug, PartialEq, Clone)]
pub enum Fx {
    Audio(Audio),
    Visual(Visual),
}

#[oc_derive::archivable]
#[derive(Debug, PartialEq, Clone)]
pub enum Audio {
    PlayWithGeo(SoundIndex, WorldVec3, SoundBus),
    Play(SoundIndex),
}

/// Mixing group of a sound: the gui applies one volume per bus
#[oc_derive::archivable]
#[derive(Debug, PartialEq, Clone, Copy, Eq, Hash)]
pub enum SoundBus {
    Fire,
    Effects,
    Explosion,
    Ui,
    Ambiance,
}

impl SoundBus {
    pub const ALL: [SoundBus; 5] = [
        SoundBus::Fire,
        SoundBus::Effects,
        SoundBus::Explosion,
        SoundBus::Ui,
        SoundBus::Ambiance,
    ];
}

#[oc_derive::archivable]
#[derive(Debug, PartialEq, Clone)]
pub enum Visual {
    /// Explosion animation: position, rayon (stunned rayon) and sprite
    Explosion(WorldVec2, Meters, ExplosionSprite),
    /// Light flash at explosion center, sized by the largest explosion rayon
    Flash(WorldVec2, Meters),
    /// Smoke cloud (smoke grenade): position, time it keeps full opacity, time it takes to fade
    /// after that
    Smoke(WorldVec2, Seconds, Seconds),
    #[cfg(feature = "debug")]
    ExplosionDebug(ExplosionDebug),
}

#[cfg(feature = "debug")]
#[oc_derive::archivable]
#[derive(Debug, PartialEq, Clone)]
pub struct ExplosionDebug {
    pub position: WorldVec2,
    pub kill_rayon: Meters,
    pub stunned_rayon: Meters,
    pub shrapnel_rayon: Meters,
    pub destruction_rayon: Meters,
    pub shrapnels: Vec<(WorldVec2, WorldVec2)>,
}
