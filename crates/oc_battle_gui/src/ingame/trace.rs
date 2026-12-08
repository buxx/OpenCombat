use std::time::Duration;

use bevy::prelude::*;
use oc_root::{WcfgFrom, geo::ScreenVec2};
use oc_utils::{every, let_some};
use rustc_hash::FxHashMap;

use crate::{
    ingame::{
        InGameState,
        draw::{UI_FILE, Z_TRACE},
    },
    sprites::SpriteRect,
    states::{AppState, GameConfig},
};

const TRACES_REFRESH: Duration = Duration::from_secs(1);

pub struct TracePlugin;

impl Plugin for TracePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            sync_trace_sprites
                .run_if(in_state(AppState::InGame))
                .run_if(in_state(InGameState::Battle)),
        );
    }
}

/// Sprite drawn at the last seen position of a lost opposite individual
#[derive(Debug, Component)]
pub struct TraceSprite(pub oc_individual::IndividualIndex);

/// Red question mark
pub struct TraceSpriteRect;

impl SpriteRect for TraceSpriteRect {
    fn rect(&self) -> Rect {
        const START_X: f32 = 60.;
        const START_Y: f32 = 145.;
        const WIDTH: f32 = 12.;
        const HEIGHT: f32 = 16.;
        Rect::new(START_X, START_Y, START_X + WIDTH, START_Y + HEIGHT)
    }
}

/// Spawn sprites of new traces, move existing ones and despawn the ones of dropped traces
fn sync_trace_sprites(
    mut commands: Commands,
    g: Res<GameConfig>,
    world: Res<crate::world::World>,
    asset_server: Res<AssetServer>,
    mut sprites: Query<(Entity, &TraceSprite, &mut Transform)>,
    time: Res<Time>,
    mut timer: Local<Option<Timer>>,
) {
    let_some!(g = &g.0, return);
    every!(timer, time, TRACES_REFRESH);
    let translation = |position: oc_root::geo::WorldVec2| {
        Vec3::from(ScreenVec2::from_(position, &g.w).extend(Z_TRACE))
    };
    let mut traces: FxHashMap<_, _> = world.traces.iter().collect();

    for (entity, sprite, mut transform) in &mut sprites {
        match traces.remove(&sprite.0) {
            Some(trace) => {
                // Trace replaced between two refreshes (individual seen then lost again elsewhere)
                let translation = translation(trace.position);
                if transform.translation != translation {
                    transform.translation = translation;
                }
            }
            None => commands.entity(entity).despawn(),
        }
    }

    for (i, trace) in traces {
        commands.spawn((
            TraceSprite(i),
            Sprite {
                image: asset_server.load(UI_FILE),
                rect: Some(TraceSpriteRect.rect()),
                ..default()
            },
            Transform::from_translation(translation(trace.position)),
            // Must not capture pointer: clicks go to what is under it
            Pickable::IGNORE,
        ));
    }
}
