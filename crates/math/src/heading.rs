//! Which way something goes or looks along the ground, for what is shown of it: as a compass
//! bearing (degrees from north, for a compass, a map turned with the view, an arrow on its rim)
//! or a yaw (radians, for a figure drawn turned that way).
//!
//! **Presentation only.** These use the platform's `atan2`, `sin` and `cos`, which may differ in
//! the last bit from one target to another: never for rules, whose angles must be the same to the
//! bit everywhere.
//!
//! The ground's axes are the world's: +Y up, north −Z, east +X.

/// The compass bearing of the way `(x, z)` along the ground: degrees clockwise from north (−Z)
/// seen from above (0 north, 90 east, ±180 south); 0 for no way at all.
#[inline]
pub fn bearing(x: f32, z: f32) -> f32 {
    if x == 0.0 && z == 0.0 { 0.0 } else { x.atan2(-z).to_degrees() }
}

/// The yaw of the way `(x, z)` along the ground: radians about +Y, 0 along +Z, turning towards +X
/// (a figure's facing).
#[inline]
pub fn yaw(x: f32, z: f32) -> f32 {
    x.atan2(z)
}

/// Where a point `r` from a dial's middle stands on it at `turn` degrees clockwise from its top:
/// its offset from the middle, x right and y down (a screen's axes).
#[inline]
pub fn on_dial(turn: f32, r: f32) -> [f32; 2] {
    let (sin, cos) = turn.to_radians().sin_cos();
    [r * sin, -(r * cos)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bearings_go_clockwise_from_north_and_yaws_from_plus_z() {
        assert_eq!(bearing(0.0, -1.0), 0.0);
        assert!((bearing(1.0, 0.0) - 90.0).abs() < 1e-4);
        assert!((bearing(-1.0, 0.0) + 90.0).abs() < 1e-4);
        assert!((bearing(0.0, 1.0).abs() - 180.0).abs() < 1e-4);
        assert_eq!(bearing(0.0, 0.0), 0.0, "no way: north");
        assert_eq!(yaw(0.0, 1.0), 0.0);
        assert!((yaw(1.0, 0.0) - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    }

    #[test]
    fn a_dial_turns_clockwise_from_its_top() {
        let close = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5;
        assert!(close(on_dial(0.0, 10.0), [0.0, -10.0]), "up");
        assert!(close(on_dial(90.0, 10.0), [10.0, 0.0]), "right");
        assert!(close(on_dial(180.0, 10.0), [0.0, 10.0]), "down");
    }
}
