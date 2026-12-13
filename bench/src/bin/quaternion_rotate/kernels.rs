//! Scalar baseline, formula probes and fixtures recovered from daisy-b9jw.
use integra_model::{Quat, V3};

pub(super) const MAX: usize = 32_768;

#[derive(Clone, Copy, Debug)]
pub(super) struct Input {
    pub q: Quat,
    pub v: V3,
}

#[inline(always)]
pub(super) fn previous(i: Input) -> V3 {
    let q = V3::new(i.q.x, i.q.y, i.q.z);
    let t = q.cross(i.v) * 2.0;
    i.v + t * i.q.w + q.cross(t)
}

#[inline(always)]
pub(super) fn production(i: Input) -> V3 {
    i.q.rotate(i.v)
}
