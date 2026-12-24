//! Cooldowns and charges: whether an ability may be used, and what a use costs it ([`Definition`]),
//! the input latches that tell a press from a hold ([`Runtime`]), and sustained lifetimes
//! ([`sustain`]). Persistent storage belongs to the host: a [`Runtime`] borrows it, so no state
//! hides here.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Trigger {
    #[default]
    Press,
    Hold,
}

/// A reusable ability definition. Condition and target tag bits are defined by the host.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Definition {
    pub trigger: Trigger,
    pub requires: u32,
    pub forbids: u32,
    pub target_any: u32,
    pub target_all: u32,
    pub cooldown_ticks: u32,
    pub charges: u32,
    pub duration_ticks: u32,
    /// Its charges are ammunition: one comes back only when the host gives it back
    /// ([`Definition::give_back`]: a thrown blade picked up again), never with time. Its cooldown
    /// holds while every other runs down ([`Runtime::tick`]).
    pub ammo: bool,
}
impl Definition {
    pub fn needs_target(&self) -> bool {
        self.target_any | self.target_all != 0
    }
    pub fn accepts(&self, tags: u32) -> bool {
        (self.target_any == 0 || tags & self.target_any != 0) && tags & self.target_all == self.target_all
    }
    pub fn matches(&self, conditions: u32) -> bool {
        conditions & self.requires == self.requires && conditions & self.forbids == 0
    }
    /// Whether this button press/hold can trigger the ability.
    pub fn triggered(&self, button: u16, pressed: u16, latched: u16) -> bool {
        latched & button == 0 && (self.trigger == Trigger::Hold || pressed & button != 0)
    }
    pub fn charges(&self) -> u32 {
        self.charges.max(1)
    }
    /// Whether a use is left with `cooldown` ticks of cooldown on it: off cooldown, or with charges,
    /// less than its last charge's worth left.
    pub fn usable(&self, cooldown: u16) -> bool {
        self.wait(cooldown).0 == 0
    }
    /// How long until it is usable with `cooldown` ticks of cooldown on it, in ticks: `(left,
    /// total)`, `left` 0 when it is usable now (saturating), `total` the wait `left` is part of: one
    /// recharge interval, or `left` itself when more is left than that (a cooldown begun while the
    /// interval was longer).
    pub fn wait(&self, cooldown: u16) -> (u32, u32) {
        let left = (cooldown as u32).saturating_sub((self.charges() - 1).saturating_mul(self.cooldown_ticks));
        (left, self.cooldown_ticks.max(left))
    }
    /// Add a recharge interval to `cooldown` (saturating at the most a cooldown holds): a use.
    pub fn recharge(&self, cooldown: &mut u16) {
        *cooldown = (*cooldown as u32).saturating_add(self.cooldown_ticks).min(u16::MAX as u32) as u16;
    }
    /// Take a recharge interval off `cooldown` (at most all of it): one charge back, as ammunition
    /// picked up ([`Definition::ammo`]) comes back.
    pub fn give_back(&self, cooldown: &mut u16) {
        *cooldown = cooldown.saturating_sub(self.cooldown_ticks.min(u16::MAX as u32) as u16);
    }
    /// How long the charge coming back now still takes with `cooldown` ticks of cooldown on it
    /// (charges come back one at a time, each a recharge interval after the last): 0 with none
    /// spent, else at most one interval.
    pub fn coming(&self, cooldown: u16) -> u32 {
        let cooldown = cooldown as u32;
        match (cooldown, self.cooldown_ticks) {
            (0, _) | (_, 0) => 0,
            (cooldown, interval) => cooldown - (cooldown - 1) / interval * interval,
        }
    }
    pub fn charges_left(&self, cooldown: u16) -> u32 {
        if self.cooldown_ticks == 0 {
            return self.charges();
        }
        self.charges().saturating_sub((cooldown as u32).div_ceil(self.cooldown_ticks))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Binding {
    pub slot: usize,
    pub ability: Definition,
}

/// First binding in a slot whose conditions and target constraints pass, in the supplied order.
pub fn resolve(
    bindings: impl IntoIterator<Item = (usize, Binding)>,
    slot: usize,
    conditions: u32,
    mut target_ok: impl FnMut(usize) -> bool,
) -> Option<usize> {
    bindings.into_iter().find_map(|(index, binding)| {
        (binding.slot == slot
            && binding.ability.matches(conditions)
            && (!binding.ability.needs_target() || target_ok(index)))
        .then_some(index)
    })
}

/// Fractional cooldown rates distributed deterministically across integer ticks.
pub fn cooldown_step(rate: f32, tick: u64) -> u16 {
    let rate = rate.max(0.0) as f64;
    let whole = rate.floor();
    let frac = rate - whole;
    let extra = (tick as f64 * frac).floor() != (tick.saturating_sub(1) as f64 * frac).floor();
    (whole as u16).saturating_add(extra as u16)
}

/// Run `cooldowns` down by one tick's `step` ([`cooldown_step`]): what [`Runtime::tick`] does to
/// them, for a host whose abilities take no buttons (a creature choosing its own attacks).
pub fn cool(cooldowns: &mut [u16], step: u16) {
    for cooldown in cooldowns {
        *cooldown = cooldown.saturating_sub(step);
    }
}

/// [`cool`], but past every cooldown whose ability (`ability` of its index; none: an empty slot) is
/// ammunition ([`Definition::ammo`]): those hold.
pub fn cool_except_ammo(cooldowns: &mut [u16], step: u16, ability: impl Fn(usize) -> Option<Definition>) {
    for (i, cooldown) in cooldowns.iter_mut().enumerate() {
        if !ability(i).is_some_and(|a| a.ammo) || integra_kernel::fault!("abilities.ammo_recharges_with_time") {
            *cooldown = cooldown.saturating_sub(step);
        }
    }
}

/// Borrowed host state. The engine never owns a second copy of persistent ability state.
pub struct Runtime<'a> {
    pub cooldowns: &'a mut [u16],
    pub held: &'a mut u16,
    pub latched: &'a mut u16,
}
#[derive(Clone, Copy, Debug)]
pub struct Tick {
    pub cooldown_step: u16,
    pub buttons: u16,
}
impl Runtime<'_> {
    /// Tick cooldowns ([`cool_except_ammo`]: each entry's ability is `ability` of its index, and
    /// ammunition holds); return newly pressed buttons. Released presses unlatch.
    pub fn tick(&mut self, tick: Tick, ability: impl Fn(usize) -> Option<Definition>) -> u16 {
        cool_except_ammo(self.cooldowns, tick.cooldown_step, ability);
        let pressed = tick.buttons & !*self.held;
        *self.latched &= tick.buttons;
        *self.held = tick.buttons;
        pressed
    }
    pub fn triggered(&self, ability: &Definition, button: u16, pressed: u16) -> bool {
        ability.triggered(button, pressed, *self.latched)
    }
    /// Add a recharge interval after an immediate effect or when a sustained effect ends.
    pub fn start_cooldown(&mut self, entry: usize, ability: &Definition) {
        if let Some(cooldown) = self.cooldowns.get_mut(entry) {
            ability.recharge(cooldown);
        }
    }
    /// Commit a successful effect. A sustained ability may defer its cooldown until it ends.
    pub fn commit(&mut self, entry: usize, ability: &Definition, button: u16, defer_cooldown: bool) {
        if !defer_cooldown {
            self.start_cooldown(entry, ability);
        }
        if ability.trigger == Trigger::Press {
            *self.latched |= button;
        }
    }
}

/// Whether a sustained ability begun at tick `began` is exhausted at tick `now`: a stored fact,
/// not a countdown (as a [`crate::Timeline`] keeps its phase), so its host writes nothing while it
/// lasts. Begun on a tick after the host's step for it ran (or before it runs), it lasts its
/// `duration_ticks` of the host's steps from the next; one of no duration lasts until ended.
pub fn sustain(began: u64, now: u64, ability: &Definition) -> bool {
    ability.duration_ticks > 0 && now.saturating_sub(began) >= ability.duration_ticks as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(cooldown_ticks: u32, charges: u32) -> Definition {
        Definition { cooldown_ticks, charges, ..Definition::default() }
    }

    /// The wait is what is left past the charges still held, out of one recharge interval; with
    /// more left than an interval (begun while it was longer), out of what is left.
    #[test]
    fn the_wait_is_what_is_left_past_the_charges_held() {
        let one = with(60, 1);
        assert_eq!(one.wait(0), (0, 60));
        assert_eq!(one.wait(45), (45, 60));
        assert_eq!(one.wait(90), (90, 90), "begun while it was longer");
        let three = with(60, 3);
        assert_eq!(three.wait(120), (0, 60), "a charge is left");
        assert_eq!(three.wait(150), (30, 60));
        assert!(three.usable(120) && !three.usable(121));
        // Never overflows, whatever the data says.
        assert_eq!(with(u32::MAX, 4).wait(u16::MAX), (0, u32::MAX));
    }

    /// A sustained ability lasts its duration of steps from the tick after it began, whatever
    /// tick that is, and one of no duration until ended.
    #[test]
    fn a_sustained_ability_lasts_its_duration_from_when_it_began() {
        let timed = Definition { duration_ticks: 3, ..Definition::default() };
        let began = 1_000;
        let over: Vec<bool> = (began + 1..=began + 4).map(|now| sustain(began, now, &timed)).collect();
        assert_eq!(over, [false, false, true, true]);
        assert!(!sustain(began, began + 1_000_000, &Definition::default()), "no duration: until ended");
    }

    /// Ammunition never comes back with time: its cooldown holds while the others run down, and a
    /// charge is back only as the host gives it back.
    #[test]
    fn ammunition_comes_back_only_when_given_back() {
        let ammo = Definition { cooldown_ticks: 60, charges: 3, ammo: true, ..Definition::default() };
        let timed = with(60, 1);
        let (mut cooldowns, mut held, mut latched) = ([0u16; 2], 0, 0);
        ammo.recharge(&mut cooldowns[0]);
        ammo.recharge(&mut cooldowns[0]);
        timed.recharge(&mut cooldowns[1]);
        let defs = [ammo, timed];
        for _ in 0..600 {
            let mut runtime = Runtime { cooldowns: &mut cooldowns, held: &mut held, latched: &mut latched };
            runtime.tick(Tick { cooldown_step: 1, buttons: 0 }, |i| defs.get(i).copied());
        }
        assert_eq!(cooldowns, [120, 0], "the ammunition held, the other came back");
        assert_eq!(ammo.charges_left(cooldowns[0]), 1);
        ammo.give_back(&mut cooldowns[0]);
        assert_eq!(ammo.charges_left(cooldowns[0]), 2, "one given back");
        ammo.give_back(&mut cooldowns[0]);
        ammo.give_back(&mut cooldowns[0]);
        assert_eq!(cooldowns[0], 0, "never past all of them");
    }

    /// Haste speeds a running cooldown: the same steps run it down at any point, and a rate of 0
    /// holds it (nothing is ever an endless cooldown by itself).
    #[test]
    fn haste_speeds_a_running_cooldown_and_none_holds_it() {
        let ability = with(100, 1);
        let mut cooldowns = [0u16; 1];
        ability.recharge(&mut cooldowns[0]);
        for tick in 1..=40 {
            cool(&mut cooldowns, cooldown_step(1.0, tick));
        }
        assert_eq!(cooldowns[0], 60);
        // Hastened halfway through: twice as fast from now.
        let mut ticks = 0;
        while !ability.usable(cooldowns[0]) {
            ticks += 1;
            cool(&mut cooldowns, cooldown_step(2.0, 40 + ticks));
        }
        assert_eq!(ticks, 30);
        ability.recharge(&mut cooldowns[0]);
        cool(&mut cooldowns, cooldown_step(0.0, 1));
        assert_eq!(cooldowns[0], 100, "held while the rate is 0");
        // A recharge saturates at the most a cooldown holds.
        let mut full = u16::MAX - 5;
        ability.recharge(&mut full);
        assert_eq!(full, u16::MAX);
    }
}
