//! Cached intersections of canonical component rows. Membership changes invalidate a plan;
//! value writes do not. Plans contain row numbers, never pointers or duplicated component values.

use crate::EntityId;
use crate::column::Rows;
use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

#[derive(Default)]
pub(crate) struct JoinCache(RwLock<BTreeMap<(usize, usize), Arc<Matches>>>);

pub(crate) struct Matches {
    layouts: (u64, u64),
    pub(crate) pairs: Vec<[u32; 2]>,
    pub(crate) stripes: Vec<Stripe>,
}

impl JoinCache {
    pub(crate) fn get(&self, key: (usize, usize), a: &Rows, b: &Rows) -> Arc<Matches> {
        let layouts = (a.layout(), b.layout());
        if let Some(plan) = self.0.read().unwrap().get(&key).filter(|plan| plan.layouts == layouts) {
            return plan.clone();
        }
        let mut pairs = Vec::with_capacity(a.len().min(b.len()));
        let (mut i, mut j) = (0, 0);
        while i < a.ids.len() && j < b.ids.len() {
            match a.ids[i].cmp(&b.ids[j]) {
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
                std::cmp::Ordering::Equal => {
                    if !a.is_gone(i) && (!b.is_gone(j) || crate::fault!("kernel.join_plan_keeps_removed_rows")) {
                        pairs.push([
                            u32::try_from(i).expect("component row fits u32"),
                            u32::try_from(j).expect("component row fits u32"),
                        ]);
                    }
                    i += 1;
                    j += 1;
                }
            }
        }
        let mut stripes: Vec<Stripe> = Vec::new();
        for &[a, b] in &pairs {
            if let Some(last) = stripes.last_mut() {
                if last.repeats == 1 && a == last.a + last.len && b == last.b + last.len {
                    last.len += 1;
                    continue;
                }
            }
            stripes.push(Stripe { a, b, len: 1, repeats: 1, da: 0, db: 0 });
        }
        let mut compressed: Vec<Stripe> = Vec::new();
        for run in stripes {
            if let Some(last) = compressed.last_mut() {
                let da = run.a - (last.a + (last.repeats - 1) * last.da);
                let db = run.b - (last.b + (last.repeats - 1) * last.db);
                if run.len == last.len && (last.repeats == 1 || (da == last.da && db == last.db)) {
                    last.da = da;
                    last.db = db;
                    last.repeats += 1;
                    continue;
                }
            }
            compressed.push(run);
        }
        // Compress only genuinely regular intersections. Irregular ones use the compact gather.
        if compressed.len() * 8 >= pairs.len() {
            compressed.clear();
        }
        let plan = Arc::new(Matches { layouts, pairs, stripes: compressed });
        self.0.write().unwrap().insert(key, plan.clone());
        plan
    }
}

pub(crate) struct Stripe {
    pub(crate) a: u32,
    pub(crate) b: u32,
    pub(crate) len: u32,
    repeats: u32,
    da: u32,
    db: u32,
}

impl Stripe {
    pub(crate) fn ranges(&self) -> (std::ops::Range<usize>, std::ops::Range<usize>, usize, usize, usize) {
        let (a, b, len, n) = (self.a as usize, self.b as usize, self.len as usize, self.repeats as usize);
        let (da, db) = if n == 1 { (len, len) } else { (self.da as usize, self.db as usize) };
        (a..a + (n - 1) * da, b..b + (n - 1) * db, da, db, len)
    }
}

impl Matches {
    pub(crate) fn visit_mut<A, B>(
        &self,
        ids: &[EntityId],
        a: &mut [A],
        b: &mut [B],
        mut visit: impl FnMut(EntityId, &mut A, &mut B),
    ) {
        if !self.stripes.is_empty() {
            for stripe in &self.stripes {
                let (ar, br, da, db, len) = stripe.ranges();
                // All repeated strides are full slices. Handle the final run separately so
                // inner iterations have invariant bounds, even when no trailing gap exists.
                for ((ids, a), b) in ids[ar.clone()]
                    .chunks_exact(da)
                    .zip(a[ar.clone()].chunks_exact_mut(da))
                    .zip(b[br.clone()].chunks_exact_mut(db))
                {
                    visit_run(&ids[..len], &mut a[..len], &mut b[..len], &mut visit);
                }
                visit_run(
                    &ids[ar.end..ar.end + len],
                    &mut a[ar.end..ar.end + len],
                    &mut b[br.end..br.end + len],
                    &mut visit,
                );
            }
            return;
        }
        let (mut a, mut b) = (a.iter_mut(), b.iter_mut());
        let (mut next_a, mut next_b) = (0, 0);
        for &[i, j] in &self.pairs {
            let (i, j) = (i as usize, j as usize);
            visit(ids[i], a.nth(i - next_a).unwrap(), b.nth(j - next_b).unwrap());
            next_a = i + 1;
            next_b = j + 1;
        }
    }
}

#[inline]
fn visit_run<A, B>(ids: &[EntityId], a: &mut [A], b: &mut [B], visit: &mut impl FnMut(EntityId, &mut A, &mut B)) {
    if ids.len() == 2 {
        let [x, xx] = a.first_chunk_mut::<2>().unwrap();
        let [y, yy] = b.first_chunk_mut::<2>().unwrap();
        visit(ids[0], x, y);
        visit(ids[1], xx, yy);
    } else {
        for ((&id, x), y) in ids.iter().zip(a).zip(b) {
            visit(id, x, y);
        }
    }
}

#[inline]
pub(crate) fn fold_run<'w, A, B, S>(
    mut acc: S,
    ids: &[EntityId],
    a: &'w [A],
    b: &'w [B],
    f: &mut impl FnMut(S, (EntityId, &'w A, &'w B)) -> S,
) -> S {
    if ids.len() == 2 {
        let [x, xx] = a.first_chunk::<2>().unwrap();
        let [y, yy] = b.first_chunk::<2>().unwrap();
        acc = f(acc, (ids[0], x, y));
        acc = f(acc, (ids[1], xx, yy));
    } else {
        for ((&id, x), y) in ids.iter().zip(a).zip(b) {
            acc = f(acc, (id, x, y));
        }
    }
    acc
}
