use oc_individual::{
    Individual, IndividualIndex,
    behavior::{Intent, MortarTarget},
};
use oc_root::{geo::WorldVec2, physics::Meters};

use super::{Processor, mortar_scatter_radius};

impl Processor<'_> {
    /// Individual mortar, if it can fire: not indoor, filled, or reloadable from own bombs or from a squad
    /// mate carrying bombs (whatever its distance: it joins the gunner, see
    /// `mortar_assistants_distribution`, and reload waits for it)
    pub fn usable_mortar<'w>(
        &self,
        individual: &'w Individual,
    ) -> Option<&'w oc_individual::Weapon> {
        let weapon = individual.weapons.support.as_ref()?;
        let type_ = self.world.mod_.weapon(weapon.i);
        let usable = weapon.filled.is_some()
            || self.can_reload(individual, weapon)
            || self
                .mortar_assistant_candidate(self.i, individual)
                .is_some();
        (type_.is_mortar() && usable && !self.world.is_indoor(individual)).then_some(weapon)
    }

    /// True if `target` is in the range of `individual` mortar (between minimum and maximum)
    pub fn mortar_in_range(&self, individual: &Individual, target: WorldVec2) -> bool {
        let Some(weapon) = individual.weapons.support.as_ref() else {
            return false;
        };
        let distance = individual.position.to_vec2().distance(target);
        let distance = Meters::from_pixels(distance, &self.world.w);
        self.world.mod_.weapon(weapon.i).in_range(distance)
    }

    /// True if an individual of `individual` side (alive) is near enough of `target` to be hit by
    /// a mortar bomb fired on it (maximum scatter plus shell shrapnel radius)
    fn friend_near(&self, individual: &Individual, target: WorldVec2) -> bool {
        let w = &self.world.w;
        let mod_ = &self.world.mod_;
        let Some(weapon) = individual.weapons.support.as_ref() else {
            return false;
        };
        let type_ = mod_.weapon(weapon.i);
        let distance = individual.position.to_vec2().distance(target);
        let distance = Meters::from_pixels(distance, w);
        let scatter = mortar_scatter_radius(
            w,
            type_.inaccuracy(w),
            distance,
            individual.xp.f32(),
            w.mortar_opacity_cap(),
        );
        let shrapnel = type_
            .ammunitions()
            .first()
            .and_then(|a| a.shell())
            .map(|shell| mod_.shell(shell).shrapnel_rayon)
            .unwrap_or(Meters(0.0));
        let safety = (scatter.0 + shrapnel.0) * w.geo_pixels_per_meters();

        // FIXME BS NOW: test if we can have better perfs by using indexes
        self.world.individuals.iter().any(|other| {
            other.side == individual.side
                && !other.status.is_dead()
                && other.position.to_vec2().distance(target) <= safety
        })
    }

    /// Nearest enemy visible by the squad which can be fired with the mortar automatically: not
    /// embarked, in range and without friend near it
    pub fn auto_mortar_target(&self, individual: &Individual) -> Option<IndividualIndex> {
        self.usable_mortar(individual)?;
        self.squad_visibles(individual)
            .into_iter()
            .map(|(target, _)| target)
            .find(|target| {
                let target_ = self.world.individual(*target);
                let position = target_.position.to_vec2();
                !target_.is_embarked()
                    && self.mortar_in_range(individual, position)
                    && !self.friend_near(individual, position)
            })
    }

    /// Automatic mortar fire intent (see [`Processor::auto_mortar_target`])
    pub fn auto_mortar_intent(&self, individual: &Individual) -> Option<Intent> {
        self.auto_mortar_target(individual)
            .map(|target| Intent::Mortar(MortarTarget::Individual(target)))
    }

    /// Mortar fire intent for a player order on `target` (no visibility or friend check)
    pub fn ordered_mortar_intent(
        &self,
        individual: &Individual,
        target: MortarTarget,
    ) -> Option<Intent> {
        self.usable_mortar(individual)?;
        if let MortarTarget::Individual(i) = target {
            let target_ = self.world.individual(i);
            if !target_.status.is_target() || target_.is_embarked() {
                return None;
            }
        }
        self.mortar_in_range(individual, self.mortar_target_position(&target))
            .then_some(Intent::Mortar(target))
    }
}
