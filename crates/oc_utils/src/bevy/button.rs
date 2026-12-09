use bevy::prelude::*;

/// Background colors of a button
#[derive(Component, Clone)]
pub struct ButtonColors {
    pub normal: Color,
    pub hover: Color,
    pub active: Color,
}

impl ButtonColors {
    pub fn base(&self, active: bool) -> Color {
        if active { self.active } else { self.normal }
    }
}

/// Active (highlighted) state of a button. Insert it to change the state.
#[derive(Component, Default, Clone)]
pub struct ButtonActive(pub bool);

pub fn on_hover(e: On<PointerOver>, mut q: Query<(&ButtonColors, &mut BackgroundColor)>) {
    if let Ok((colors, mut bg)) = q.get_mut(e.entity) {
        bg.0 = colors.hover;
    }
}

pub fn on_out(
    e: On<PointerOut>,
    mut q: Query<(&ButtonColors, Option<&ButtonActive>, &mut BackgroundColor)>,
) {
    if let Ok((colors, active, mut bg)) = q.get_mut(e.entity) {
        bg.0 = colors.base(active.is_some_and(|a| a.0));
    }
}

fn on_insert_active(
    e: On<Insert<ButtonActive>>,
    mut q: Query<(&ButtonColors, &ButtonActive, &mut BackgroundColor)>,
) {
    if let Ok((colors, active, mut bg)) = q.get_mut(e.entity) {
        bg.0 = colors.base(active.0);
    }
}

/// Update button background when [`ButtonActive`] is inserted
pub struct ButtonPlugin;

impl Plugin for ButtonPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(on_insert_active);
    }
}
