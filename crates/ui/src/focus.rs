//! Moving the focus without a pointer: by a direction ([`toward`]), and from a gamepad ([`Pad`]).
//!
//! **By a direction.** From the control that has the focus, a direction goes to the nearest control
//! that lies that way: the one with the least distance along it, edge to edge, a control beside the
//! way counting twice its distance off it (a list's next line beats a far column's nearer corner).
//! Nothing lies that way: the focus stays. This is the console's spatial navigation (Unreal's and
//! CommonUI's, the CSS spatial navigation draft's) without a layout of its own: the caller hands
//! over where each control is, in any one unit (a page's CSS pixels, a document's reference ones).
//!
//! **A gamepad** ([`Pad`]) is read each frame, its buttons and left stick as the platform has them
//! in the standard layout, and says what was asked ([`PadAct`]): Back (B, or Start, as Escape is on
//! a keyboard), a press (A), a step of the focus (the pad's cross or the stick), the step taken
//! again while it is held, after a pause, as a key repeats. A button is heard as it goes down, once.

/// A way the focus moves ([`toward`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

impl Dir {
    /// Its unit step, y down.
    fn step(self) -> [f32; 2] {
        match self {
            Dir::Up => [0.0, -1.0],
            Dir::Down => [0.0, 1.0],
            Dir::Left => [-1.0, 0.0],
            Dir::Right => [1.0, 0.0],
        }
    }
}

/// How much farther a control beside the way counts than one along it ([`toward`]).
const BESIDE: f32 = 2.0;
/// How far a control's middle must lie the way asked to count as lying that way, in the rects' unit:
/// a control level with the one focused (a row's own, a pixel off) is not up or down from it.
const AHEAD: f32 = 1.0;

/// The control among `candidates` (rects `[x, y, w, h]`, y down) the focus goes to from `from`
/// going `dir`: the nearest that lies that way (see the module). None lies that way: none.
pub fn toward(from: [f32; 4], dir: Dir, candidates: &[[f32; 4]]) -> Option<usize> {
    let [sx, sy] = dir.step();
    let mid = |r: &[f32; 4]| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
    let here = mid(&from);
    // The span of a rect along an axis (0: x, 1: y).
    let span = |r: &[f32; 4], axis: usize| (r[axis], r[axis] + r[axis + 2]);
    let (along, across) = if sx != 0.0 { (0, 1) } else { (1, 0) };
    candidates
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            let m = mid(r);
            (m[0] - here[0]) * sx + (m[1] - here[1]) * sy > AHEAD
        })
        .map(|(i, r)| {
            let (f0, f1) = span(&from, along);
            let (c0, c1) = span(r, along);
            // Edge to edge along the way (overlapping: none).
            let ahead = if sx + sy > 0.0 { c0 - f1 } else { f0 - c1 }.max(0.0);
            let (g0, g1) = span(&from, across);
            let (d0, d1) = span(r, across);
            // The gap beside the way (side by side with it: none).
            let beside = (d0 - g1).max(g0 - d1).max(0.0);
            // Last, how far its middle is off the way: of two equally near, the one in line.
            let off = (mid(r)[across] - here[across]).abs();
            (i, (ahead + BESIDE * beside, off))
        })
        .min_by(|(_, a), (_, b)| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(i, _)| i)
}

/// The standard layout's buttons ([`Pad`]): the bottom face button, the right one, Start, and the
/// cross.
pub mod button {
    pub const A: usize = 0;
    pub const B: usize = 1;
    pub const START: usize = 9;
    pub const UP: usize = 12;
    pub const DOWN: usize = 13;
    pub const LEFT: usize = 14;
    pub const RIGHT: usize = 15;
}

/// How far the stick must lean to step the focus (of 1).
pub const STICK_LEAN: f32 = 0.5;
/// How long a way held waits before it steps again, ms.
pub const REPEAT_DELAY_MS: f64 = 380.0;
/// How often a way held steps again after that, ms.
pub const REPEAT_MS: f64 = 110.0;

/// What a gamepad asked for this frame ([`Pad::read`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadAct {
    /// Back (B, Start): as Escape.
    Back,
    /// Press the control that has the focus (A).
    Press,
    /// Step the focus.
    Move(Dir),
}

/// A gamepad as last read ([`Pad::read`]).
#[derive(Clone, Debug, Default)]
pub struct Pad {
    /// The buttons that were down.
    down: Vec<bool>,
    /// The way held, and when it steps again (ms).
    held: Option<(Dir, f64)>,
}

impl Pad {
    /// Read the pad at `now_ms`: its buttons, down or not, in the standard layout, and its left
    /// stick (`[x, y]`, y down, each -1 to 1). Returns what it asks for, in order.
    pub fn read(&mut self, now_ms: f64, buttons: &[bool], stick: [f32; 2]) -> Vec<PadAct> {
        let pressed = |b: usize| buttons.get(b).copied().unwrap_or(false);
        let went_down = |b: usize| pressed(b) && !self.down.get(b).copied().unwrap_or(false);
        let mut acts = Vec::new();
        if went_down(button::B) || went_down(button::START) {
            acts.push(PadAct::Back);
        }
        if went_down(button::A) {
            acts.push(PadAct::Press);
        }
        // The way held: the cross, else the stick leant (its larger lean).
        let cross = [(button::UP, Dir::Up), (button::DOWN, Dir::Down), (button::LEFT, Dir::Left), (button::RIGHT, Dir::Right)]
            .into_iter()
            .find(|&(b, _)| pressed(b))
            .map(|(_, d)| d);
        let [x, y] = stick;
        let leant = (x.abs().max(y.abs()) >= STICK_LEAN).then(|| match x.abs() > y.abs() {
            true if x > 0.0 => Dir::Right,
            true => Dir::Left,
            false if y > 0.0 => Dir::Down,
            false => Dir::Up,
        });
        match (cross.or(leant), self.held) {
            (None, _) => self.held = None,
            (Some(dir), Some((was, at))) if was == dir => {
                if now_ms >= at {
                    acts.push(PadAct::Move(dir));
                    self.held = Some((dir, now_ms + REPEAT_MS));
                }
            }
            (Some(dir), _) => {
                acts.push(PadAct::Move(dir));
                self.held = Some((dir, now_ms + REPEAT_DELAY_MS));
            }
        }
        self.down.clear();
        self.down.extend_from_slice(buttons);
        acts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A column of lines under a bar of three tabs: the M menu's shape.
    fn sheet() -> Vec<[f32; 4]> {
        vec![
            [0.0, 0.0, 100.0, 30.0],   // 0: tab
            [110.0, 0.0, 100.0, 30.0], // 1: tab
            [220.0, 0.0, 100.0, 30.0], // 2: tab
            [10.0, 60.0, 300.0, 40.0], // 3: line
            [10.0, 110.0, 300.0, 40.0], // 4: line
            [10.0, 160.0, 300.0, 40.0], // 5: line
        ]
    }

    #[test]
    fn down_a_column_is_the_next_line_and_up_from_its_top_the_tab_over_it() {
        let s = sheet();
        assert_eq!(toward(s[3], Dir::Down, &s), Some(4));
        assert_eq!(toward(s[4], Dir::Down, &s), Some(5));
        assert_eq!(toward(s[5], Dir::Down, &s), None, "nothing lies that way: the focus stays");
        // The line spans the tabs: the one most in line with its middle.
        assert_eq!(toward(s[3], Dir::Up, &s), Some(1));
        assert_eq!(toward(s[1], Dir::Down, &s), Some(3));
    }

    #[test]
    fn along_a_row_is_its_neighbour_and_a_control_level_with_one_is_not_above_it() {
        let s = sheet();
        assert_eq!(toward(s[0], Dir::Right, &s), Some(1));
        assert_eq!(toward(s[2], Dir::Left, &s), Some(1));
        assert_eq!(toward(s[2], Dir::Right, &s), None);
        assert_eq!(toward(s[0], Dir::Up, &s), None, "the other tabs are level with it");
    }

    #[test]
    fn a_control_beside_the_way_counts_twice_its_distance_off_it() {
        // From a button, down: one far below in line, one nearer but well off to the side.
        let from = [0.0, 0.0, 50.0, 20.0];
        let candidates = [[0.0, 200.0, 50.0, 20.0], [300.0, 60.0, 50.0, 20.0]];
        assert_eq!(toward(from, Dir::Down, &candidates), Some(0));
        // Off to the side by less than it is nearer: it is.
        let candidates = [[0.0, 200.0, 50.0, 20.0], [60.0, 40.0, 50.0, 20.0]];
        assert_eq!(toward(from, Dir::Down, &candidates), Some(1));
    }

    #[test]
    fn a_grid_steps_by_cell() {
        let cell = |c: f32, r: f32| [c * 60.0, r * 60.0, 50.0, 50.0];
        let grid: Vec<_> = (0..3).flat_map(|r| (0..3).map(move |c| cell(c as f32, r as f32))).collect();
        assert_eq!(toward(grid[4], Dir::Up, &grid), Some(1));
        assert_eq!(toward(grid[4], Dir::Down, &grid), Some(7));
        assert_eq!(toward(grid[4], Dir::Left, &grid), Some(3));
        assert_eq!(toward(grid[4], Dir::Right, &grid), Some(5));
    }

    fn buttons(down: &[usize]) -> Vec<bool> {
        (0..17).map(|b| down.contains(&b)).collect()
    }

    #[test]
    fn a_button_is_heard_as_it_goes_down_once() {
        let mut pad = Pad::default();
        assert_eq!(pad.read(0.0, &buttons(&[button::B]), [0.0, 0.0]), [PadAct::Back]);
        assert!(pad.read(16.0, &buttons(&[button::B]), [0.0, 0.0]).is_empty(), "held: once");
        assert!(pad.read(32.0, &buttons(&[]), [0.0, 0.0]).is_empty());
        assert_eq!(pad.read(48.0, &buttons(&[button::START]), [0.0, 0.0]), [PadAct::Back], "Start is Back too");
        assert_eq!(pad.read(64.0, &buttons(&[button::START, button::A]), [0.0, 0.0]), [PadAct::Press]);
    }

    #[test]
    fn a_way_held_steps_at_once_then_again_after_a_pause_then_quickly() {
        let mut pad = Pad::default();
        let down = buttons(&[button::DOWN]);
        assert_eq!(pad.read(0.0, &down, [0.0, 0.0]), [PadAct::Move(Dir::Down)]);
        assert!(pad.read(REPEAT_DELAY_MS - 1.0, &down, [0.0, 0.0]).is_empty());
        assert_eq!(pad.read(REPEAT_DELAY_MS, &down, [0.0, 0.0]), [PadAct::Move(Dir::Down)]);
        assert!(pad.read(REPEAT_DELAY_MS + REPEAT_MS - 1.0, &down, [0.0, 0.0]).is_empty());
        assert_eq!(pad.read(REPEAT_DELAY_MS + REPEAT_MS, &down, [0.0, 0.0]), [PadAct::Move(Dir::Down)]);
        // Another way: at once.
        assert_eq!(pad.read(600.0, &buttons(&[button::LEFT]), [0.0, 0.0]), [PadAct::Move(Dir::Left)]);
        // Let go, and down again: at once.
        assert!(pad.read(620.0, &buttons(&[]), [0.0, 0.0]).is_empty());
        assert_eq!(pad.read(640.0, &down, [0.0, 0.0]), [PadAct::Move(Dir::Down)]);
    }

    #[test]
    fn the_stick_steps_by_its_larger_lean_past_a_threshold() {
        let mut pad = Pad::default();
        assert!(pad.read(0.0, &[], [0.3, 0.2]).is_empty(), "not leant far enough");
        assert_eq!(pad.read(16.0, &[], [0.6, -0.9]), [PadAct::Move(Dir::Up)]);
        assert!(pad.read(32.0, &[], [0.0, 0.0]).is_empty());
        assert_eq!(pad.read(48.0, &[], [-0.8, 0.1]), [PadAct::Move(Dir::Left)]);
    }
}
