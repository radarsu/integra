//! What a client asks of the rules once, carried on the commands it sends ([`Riding`]), under a
//! serial of its own where the rules must tell a new ask from the same one again ([`Serial`]).
//!
//! **Riding.** An ask the player made once (an order, a choice, a button's press) goes out on
//! every command for a while, not on one: a command may be late or lost on its way, and the server
//! repeats the last one it has for a tick it lacks, so one command alone may never be seen or be
//! seen twice. A [`Riding`] value rides the next N commands sent, then lets go; a new one takes the
//! place of one still riding.
//!
//! **Serials.** A rule that acts on an ask once however many commands carry it keeps the serial it
//! last carried out and takes an ask under another as new. A [`Serial`] gives each ask the next,
//! never 0 (which asks nothing), round again after the most the command has room for, and never
//! the one the world says it carried out last: a client loaded again starts its serials over, and
//! its first ask must not be taken for a repeat of the last one it made before.

/// A value carried on the next commands sent, until as many as it was given have gone out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Riding<T> {
    /// The value, and how many more commands carry it.
    riding: Option<(T, u32)>,
}

impl<T: Copy> Riding<T> {
    /// Nothing riding.
    pub const fn new() -> Riding<T> {
        Riding { riding: None }
    }

    /// Carry `value` on the next `commands` commands, in place of whatever rides now (0: none).
    pub fn ride(&mut self, value: T, commands: u32) {
        self.riding = (commands > 0).then_some((value, commands));
    }

    /// What the next command carries.
    pub fn value(&self) -> Option<T> {
        self.riding.map(|(value, _)| value)
    }

    /// How many more commands carry it (0: none rides).
    pub fn left(&self) -> u32 {
        self.riding.map_or(0, |(_, left)| left)
    }

    pub fn is_riding(&self) -> bool {
        self.riding.is_some()
    }

    /// `commands` more went out: what rode its last is let go.
    pub fn sent(&mut self, commands: u32) {
        if let Some((_, left)) = &mut self.riding {
            *left = left.saturating_sub(commands);
            if *left == 0 {
                self.riding = None;
            }
        }
    }

    /// Let go of what rides now.
    pub fn clear(&mut self) {
        self.riding = None;
    }

    /// `cmd` carrying what rides now (`with` puts it on), or as it is.
    pub fn on<C>(&self, cmd: C, with: impl FnOnce(C, T) -> C) -> C {
        match self.value() {
            Some(value) => with(cmd, value),
            None => cmd,
        }
    }
}

/// The serials a client gives its asks of one kind: 1 to a most, round again (see the module).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Serial {
    /// The serial given last (0: none yet).
    last: u32,
    most: u32,
}

impl Serial {
    /// Serials 1 to `most` (at least 2: one to skip, one to give).
    pub const fn up_to(most: u32) -> Serial {
        assert!(most >= 2, "a serial needs room for two");
        Serial { last: 0, most }
    }

    /// The serial the next ask takes: the one after the last given (1 after the most), passing
    /// over `carried`, the one the world says it carried out last.
    pub fn next(&mut self, carried: u32) -> u32 {
        self.last = self.peek(carried);
        self.last
    }

    /// The serial [`Serial::next`] would give now, not given yet (an ask that may not be made).
    pub fn peek(&self, carried: u32) -> u32 {
        let after = |serial: u32| serial % self.most + 1;
        let next = after(self.last);
        if next == carried && !integra_kernel::fault!("client.serial_reuses_carried") { after(next) } else { next }
    }

    /// The serial given last (0: none yet).
    pub fn last(&self) -> u32 {
        self.last
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_rides_as_many_commands_as_it_was_given_then_lets_go() {
        let mut order = Riding::new();
        assert_eq!(order.value(), None::<u16>);
        order.ride(7, 3);
        assert_eq!((order.value(), order.left()), (Some(7), 3));
        order.sent(2);
        assert_eq!(order.value(), Some(7));
        order.sent(4);
        assert!(!order.is_riding(), "let go once its last went out, however many went out in a frame");
        order.ride(8, 0);
        assert!(!order.is_riding(), "nothing rides no command");
    }

    #[test]
    fn a_new_value_takes_the_place_of_the_one_riding() {
        let mut order = Riding::new();
        order.ride(1, 5);
        order.sent(4);
        order.ride(2, 5);
        assert_eq!((order.value(), order.left()), (Some(2), 5));
        let carried = order.on(0u32, |cmd, v| cmd + v);
        assert_eq!(carried, 2);
        order.clear();
        assert_eq!(order.on(0u32, |cmd, v| cmd + v), 0);
    }

    #[test]
    fn a_serial_goes_round_never_0_and_never_the_last_carried_out() {
        let mut serial = Serial::up_to(255);
        assert_eq!(serial.next(0), 1);
        assert_eq!(serial.next(0), 2);
        let mut reloaded = Serial::up_to(255);
        assert_eq!(reloaded.next(1), 2, "a client loaded again: past the one carried out");
        let mut late = Serial { last: 254, most: 255 };
        assert_eq!(late.next(0), 255);
        assert_eq!(late.next(0), 1, "round again, never 0");
        assert_eq!(late.next(2), 3);
        let mut small = Serial::up_to(2);
        assert_eq!((small.next(1), small.next(1), small.next(2)), (2, 2, 1), "two serials take turns");
    }
}
