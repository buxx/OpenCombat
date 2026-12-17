//! Squads firing with a mortar: their engage and suppress orders are displayed differently
use oc_individual::{
    order::Order,
    squad::{Squad, SquadIndex},
};
use oc_mod::{Mod, weapons::IndexedWeapon};

use crate::{
    sprites::{IntoSprite, order::SquadOrderSprite},
    world::World,
};

/// Sprite of a `squad` order: the mortar one if it is accomplished with squad mortar
pub fn order_sprite(mod_: &Mod, world: &World, squad: &Squad, order: &Order) -> SquadOrderSprite {
    let target = match order {
        Order::Suppress(_) => true,
        // Mortars don't fire on vehicles
        Order::Engage(i) => !world.individual(*i).is_some_and(|i| i.is_embarked()),
        _ => false,
    };

    match target && squad_mortar(mod_, world, squad).is_some() {
        true => SquadOrderSprite::Mortar,
        false => order.sprite(),
    }
}

/// True if one of `squads` has a mortar
pub fn any_squad_mortar(mod_: &Mod, world: &World, squads: &[SquadIndex]) -> bool {
    squads
        .iter()
        .filter_map(|squad| world.squad(*squad))
        .any(|squad| squad_mortar(mod_, world, squad).is_some())
}

/// Mortar (mod weapon) of a squad member able to act and to fire with it (not indoor), if any
pub fn squad_mortar<'a>(mod_: &'a Mod, world: &World, squad: &Squad) -> Option<&'a IndexedWeapon> {
    squad
        .members
        .iter()
        .filter_map(|i| world.individual(*i))
        .filter(|individual| individual.can_act() && !world.is_indoor(individual))
        .filter_map(|individual| individual.weapons.support.as_ref())
        .map(|weapon| mod_.weapon(weapon.i))
        .find(|weapon| weapon.is_mortar())
}
