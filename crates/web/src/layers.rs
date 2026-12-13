//! A client's layers: what each of its features draws (or makes heard) over the world every
//! frame, one value of the game's own trait each (`Layers<dyn Layer>`), kept in one order and run
//! at the points of the frame the game names, each one's share of a part of the frame timed into
//! the frame's costs under its name ([`crate::flight::costs`]). A new feature is one more layer
//! pushed: no field of the client and no line of its frame.
//!
//! **Essential or cosmetic.** Each layer declares its [`Class`]: *essential* when what it draws
//! tells the player something the game is about, *cosmetic* when the game reads the same without
//! it. Cosmetic layers run only while the client wants them ([`Layers::set_cosmetic`], say as the
//! player's quality has it): off, none of their hooks is called, and what they hold is kept,
//! unseen, for when they are on again.

use crate::flight::costs;

/// What a layer is to the game: see the [module docs](self).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// It draws what the player needs to read the game: it always runs.
    Essential,
    /// Eye candy: it runs only while cosmetic layers do ([`Layers::set_cosmetic`]).
    Cosmetic,
}

/// One layer, its class, whether it runs, and its name in the frame's costs.
pub struct Entry<L: ?Sized> {
    layer: Box<L>,
    class: Class,
    on: bool,
    name: &'static str,
}

impl<L: ?Sized> Entry<L> {
    pub fn layer(&self) -> &L {
        &self.layer
    }

    pub fn class(&self) -> Class {
        self.class
    }

    /// Its name in the frame's costs (`costs::name_of` its type, say).
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// `work` on the layer, its time added to `phase` of the frame's costs under its name.
    pub fn timed<R>(&mut self, phase: &'static str, work: impl FnOnce(&mut L) -> R) -> R {
        let layer = &mut *self.layer;
        costs::time(phase, self.name, || work(layer))
    }

    /// `look` at the layer, its time added to `phase` of the frame's costs under its name.
    pub fn timed_look<R>(&self, phase: &'static str, look: impl FnOnce(&L) -> R) -> R {
        costs::time(phase, self.name, || look(&self.layer))
    }
}

/// A client's layers in their order (see the [module docs](self)).
pub struct Layers<L: ?Sized> {
    entries: Vec<Entry<L>>,
    cosmetic: bool,
}

impl<L: ?Sized> Default for Layers<L> {
    fn default() -> Layers<L> {
        Layers { entries: Vec::new(), cosmetic: true }
    }
}

impl<L: ?Sized> Layers<L> {
    /// `layer` last in the order, of `class`, named `name` in the frame's costs.
    pub fn push(&mut self, layer: Box<L>, class: Class, name: &'static str) {
        let on = class == Class::Essential || self.cosmetic;
        self.entries.push(Entry { layer, class, on, name });
    }

    /// Run the cosmetic layers from the next frame, or not (what they hold is kept, unseen).
    pub fn set_cosmetic(&mut self, on: bool) {
        self.cosmetic = on;
        for entry in &mut self.entries {
            entry.on = entry.class == Class::Essential || on;
        }
    }

    /// The layers running, in order.
    pub fn running(&mut self) -> impl Iterator<Item = &mut Entry<L>> {
        self.entries.iter_mut().filter(|e| e.on)
    }

    /// The same, to look at.
    pub fn seen(&self) -> impl Iterator<Item = &Entry<L>> {
        self.entries.iter().filter(|e| e.on)
    }

    /// Every layer, running or not: to load what it draws, say.
    pub fn every(&mut self) -> impl Iterator<Item = &mut L> {
        self.entries.iter_mut().map(|e| &mut *e.layer)
    }

    /// `work` on every running layer in order, each one's time added to `phase` of the frame's
    /// costs under its name.
    pub fn each(&mut self, phase: &'static str, mut work: impl FnMut(&mut L)) {
        for entry in self.running() {
            entry.timed(phase, &mut work);
        }
    }

    /// `look` at every running layer in order, each one's time added to `phase` of the frame's
    /// costs under its name.
    pub fn each_seen(&self, phase: &'static str, mut look: impl FnMut(&L)) {
        for entry in self.seen() {
            entry.timed_look(phase, &mut look);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    trait Layer {
        fn draw(&mut self, out: &mut Vec<&'static str>);
    }

    struct Named(&'static str);

    impl Layer for Named {
        fn draw(&mut self, out: &mut Vec<&'static str>) {
            out.push(self.0);
        }
    }

    #[test]
    fn layers_run_in_order_and_cosmetic_ones_only_while_wanted() {
        let mut layers: Layers<dyn Layer> = Layers::default();
        layers.push(Box::new(Named("telegraph")), Class::Essential, "danger");
        layers.push(Box::new(Named("smear")), Class::Cosmetic, "smear");
        layers.push(Box::new(Named("trap")), Class::Essential, "traps");
        let drawn = |layers: &mut Layers<dyn Layer>| {
            let mut out = Vec::new();
            layers.each("layers", |layer| layer.draw(&mut out));
            out
        };
        assert_eq!(drawn(&mut layers), ["telegraph", "smear", "trap"]);
        layers.set_cosmetic(false);
        assert_eq!(drawn(&mut layers), ["telegraph", "trap"]);
        assert_eq!(layers.seen().map(Entry::name).collect::<Vec<_>>(), ["danger", "traps"]);
        assert_eq!(layers.every().count(), 3, "every layer, to load");
        layers.push(Box::new(Named("air")), Class::Cosmetic, "air");
        assert_eq!(drawn(&mut layers), ["telegraph", "trap"], "pushed off while cosmetic layers are");
    }
}
