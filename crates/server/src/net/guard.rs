//! Connection and seat limits shared by every session.

use super::*;

use integra_control::accounts::household;

/// Connection and seat limits shared by every session.
pub struct Guard {
    pub(crate) per_ip: usize,
    pub(crate) open: Mutex<HashMap<IpAddr, usize>>,
    pub(crate) seats: Arc<Semaphore>,
    /// Who is playing: lowercase account name → (claim id, its kick).
    pub(crate) playing: Mutex<HashMap<String, (u64, Arc<Kick>)>>,
    pub(crate) next_claim: AtomicU64,
}

impl Guard {
    pub fn new(max_players: usize, per_ip: usize) -> Arc<Guard> {
        Arc::new(Guard {
            per_ip,
            open: Mutex::new(HashMap::new()),
            seats: Arc::new(Semaphore::new(max_players)),
            playing: Mutex::new(HashMap::new()),
            next_claim: AtomicU64::new(1),
        })
    }

    /// Count a connection from `ip`, unless its household has too many already ([`household`]: of IPv6 it is given
    /// more addresses than any count would hold it to).
    pub(crate) fn connect(self: &Arc<Self>, ip: IpAddr) -> Option<Slot> {
        let ip = household(ip);
        let mut open = self.open.lock().unwrap();
        let count = open.entry(ip).or_default();
        if *count >= self.per_ip {
            return None;
        }
        *count += 1;
        Some(Slot { guard: self.clone(), ip })
    }

    /// `account` is now playing on a new connection; any older session of it is ended. Returns
    /// the claim to release when this connection ends.
    pub(crate) fn claim(&self, account: &str, kick: Arc<Kick>) -> u64 {
        let id = self.next_claim.fetch_add(1, Ordering::Relaxed);
        if let Some((_, older)) = self.playing.lock().unwrap().insert(account.to_ascii_lowercase(), (id, kick)) {
            older.kick(Refusal::Replaced, "you signed in somewhere else");
        }
        id
    }

    pub(crate) fn release(&self, account: &str, id: u64) {
        let mut playing = self.playing.lock().unwrap();
        let key = account.to_ascii_lowercase();
        if playing.get(&key).is_some_and(|(current, _)| *current == id) {
            playing.remove(&key);
        }
    }

    pub(crate) async fn seat(&self) -> Option<OwnedSemaphorePermit> {
        // A moment's wait: a session this one replaces is still giving its seat back.
        timeout(Duration::from_secs(2), self.seats.clone().acquire_owned()).await.ok()?.ok()
    }
}

/// One open connection, counted against its address until dropped.
pub(crate) struct Slot {
    pub(crate) guard: Arc<Guard>,
    pub(crate) ip: IpAddr,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut open = self.guard.open.lock().unwrap();
        if let Some(count) = open.get_mut(&self.ip) {
            *count -= 1;
            if *count == 0 {
                open.remove(&self.ip);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_household_has_so_many_connections_whichever_of_its_addresses_they_come_from() {
        let guard = Guard::new(8, 2);
        let from = |address: &str| guard.connect(address.parse().unwrap());
        let (first, second) = (from("2001:db8:1:2::1"), from("2001:db8:1:2:3:4:5:6"));
        assert!(first.is_some() && second.is_some());
        assert!(from("2001:db8:1:2::9").is_none());
        assert!(from("2001:db8:1:3::1").is_some());
        drop(first);
        assert!(from("2001:db8:1:2::9").is_some());
    }
}
