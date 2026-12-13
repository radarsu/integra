//! What the fleet's directory keeps of every hosted partition, reported as it changes.
//!
//! About once a second, every partition that stepped since its last report (and every one never
//! reported) is asked who it calls home (`Hosting::homes`), what it lists as (`Hosting::listing`)
//! and how many newcomers it takes (`Hosting::admission` of nobody in particular), counted how
//! many players are seated in it (what a move waits for to be none), and a
//! [`PartitionReport`] holding only what changed since its last report is queued (its first:
//! everything; nothing changed: none). Until they are taken ([`Server::take_reports`]), the
//! reports of one partition are merged into one, so the queue never holds more than one a
//! partition. A partition let go takes its report with it. Those of partitions hosted under a
//! lease go to the control plane, as each partition is hosted and about once a second
//! (`Server::send_reports`).

use integra_cluster::PartitionReport;

use super::*;

/// What a partition's last report said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reported {
    homes: Vec<u64>,
    listing: String,
    vacancies: Option<u32>,
    present: u32,
}

impl Reported {
    fn of<G: Hosting>(world: &World, present: u32) -> Reported {
        let vacancies = match G::admission(world, 0) {
            Admission::Open { vacancies } if vacancies > 0 => Some(vacancies),
            Admission::Open { .. } | Admission::Home | Admission::Closed => None,
        };
        Reported { homes: G::homes(world), listing: G::listing(world).to_string(), vacancies, present }
    }
}

/// `now` where it differs from `before` (all of it without a `before`).
fn changed<T: PartialEq + Clone>(before: Option<&T>, now: &T) -> Option<T> {
    (before != Some(now)).then(|| now.clone())
}

impl<G: Observed + Hosting + Toolkit> Server<G> {
    /// Queue the report of every partition that stepped since its last one (see the module docs).
    pub(crate) fn report_directory(&mut self) {
        let mut seated: HashMap<Key, u32> = HashMap::new();
        for session in self.sessions.values() {
            *seated.entry(session.partition).or_default() += 1;
        }
        for hosted in &mut self.hosted {
            let present = seated.get(&hosted.key).copied().unwrap_or(0);
            // A partition only steps while someone is in it: one just left still reports so.
            if !hosted.unreported && hosted.reported.as_ref().is_some_and(|r| r.present == present) {
                continue;
            }
            hosted.unreported = false;
            let now = Reported::of::<G>(hosted.authority.partition().world(), present);
            let before = hosted.reported.as_ref();
            let report = PartitionReport {
                name: hosted.name.clone(),
                // None for a partition known to this node only (a visit's level).
                epoch: hosted.epoch.unwrap_or_default(),
                homes: changed(before.map(|r| &r.homes), &now.homes),
                listing: changed(before.map(|r| &r.listing), &now.listing),
                vacancies: changed(before.map(|r| &r.vacancies), &now.vacancies),
                present: changed(before.map(|r| &r.present), &now.present),
            };
            hosted.reported = Some(now);
            if report.homes.is_none() && report.listing.is_none() && report.vacancies.is_none() && report.present.is_none()
            {
                continue;
            }
            match self.directory.iter_mut().find(|queued| queued.name == report.name) {
                Some(queued) => {
                    queued.epoch = report.epoch;
                    queued.homes = report.homes.or(queued.homes.take());
                    queued.listing = report.listing.or(queued.listing.take());
                    queued.vacancies = report.vacancies.or(queued.vacancies.take());
                    queued.present = report.present.or(queued.present.take());
                }
                None => self.directory.push(report),
            }
        }
    }

    /// The directory reports queued since they were last taken, in the order first queued.
    pub fn take_reports(&mut self) -> Vec<PartitionReport> {
        std::mem::take(&mut self.directory)
    }
}
