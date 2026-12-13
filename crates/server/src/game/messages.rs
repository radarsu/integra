//! What the rules report after a tick: records kept for the characters playing, messages between
//! partitions.

use super::*;

impl<G: Observed + Hosting + Toolkit> Server<G> {
    /// Keep every record the last tick changed (`Hosting::records`) with the session playing its
    /// character here (its next join, a move, hands it over), numbered within the session's claim
    /// for the control plane (the newest of each character goes out about once a second): see
    /// [`Server::keep_record`].
    pub(crate) fn keep_records(&mut self) {
        let changed: Vec<(Key, u64, Record)> = self
            .hosted
            .iter()
            .filter(|h| h.stepped)
            .flat_map(|h| G::records(h.authority.partition().world()).into_iter().map(|(id, r)| (h.key, id, r)))
            .collect();
        let restyled: Vec<(u64, Profile)> = self
            .hosted
            .iter()
            .filter(|h| h.stepped)
            .flat_map(|h| G::profiles(h.authority.partition().world()))
            .collect();
        for (key, identity, record) in changed {
            self.keep_record(key, identity, record);
        }
        for (identity, profile) in restyled {
            self.keep_profile(identity, profile);
        }
    }

    /// Keep `profile`, which the rules gave `identity` (`Hosting::profiles`: a look changed in
    /// play), with the session playing its character here: its next join, a move, hands it over,
    /// and it goes to the control plane with the character's record, under the session's claim.
    /// A character nobody plays here keeps the profile it had (identity 0, nobody in particular,
    /// too).
    pub(crate) fn keep_profile(&mut self, identity: u64, profile: Profile) {
        let Some(session) = self.sessions.values_mut().find(|s| s.identity == identity && identity != 0) else {
            return;
        };
        session.profile = profile;
        match self.records.iter_mut().find(|w| w.identity == identity) {
            Some(pending) => pending.profile = Some(profile),
            None => {
                session.seq += 1;
                let record = session.record.clone();
                self.records.push(RecordWrite { identity, claim: session.claim, seq: session.seq, record, profile: Some(profile) });
            }
        }
    }

    /// Keep `record`, which partition `key`'s rules earned for `identity`, for the control plane.
    /// A record whose session ended this tick is numbered under that session's claim; one for a
    /// character nobody plays here (a battle's result for a player whose connection dropped) under
    /// the partition's lease epoch, numbered within the partition (`fleet`); in a partition hosted
    /// under no lease it has no claim to go under, and is not kept. Records for identity 0 (nobody
    /// in particular) and those longer than [`Record::MAX_LEN`] are dropped.
    pub(crate) fn keep_record(&mut self, key: Key, identity: u64, record: Record) {
        if identity == 0 || record.0.len() > Record::MAX_LEN {
            return;
        }
        let write = if let Some(session) = self.sessions.values_mut().find(|s| s.identity == identity) {
            session.seq += 1;
            session.record = record.clone();
            RecordWrite { identity, claim: session.claim, seq: session.seq, record, profile: None }
        } else if let Some(leaving) = self.leaving.iter_mut().rev().find(|l| l.identity == identity) {
            leaving.seq += 1;
            RecordWrite { identity, claim: leaving.claim, seq: leaving.seq, record, profile: None }
        } else if let Some(hosted) = self.hosted.get_mut(key)
            && let Some(epoch) = hosted.epoch
        {
            hosted.record_seq += 1;
            RecordWrite { identity, claim: epoch, seq: hosted.record_seq, record, profile: None }
        } else {
            return;
        };
        match self.records.iter_mut().find(|w| w.identity == identity) {
            // A profile waiting to go goes with the newer record.
            Some(older) => *older = RecordWrite { profile: older.profile, ..write },
            None => self.records.push(write),
        }
    }

    /// Deliver what every partition's last tick sent (`Hosting::messages`) into its destination's
    /// next tick, as an `Event::Message` naming the sender: senders in hosted order, each one's
    /// in the order it listed them; a partition may send to itself. A message to a partition not
    /// hosted here goes [`Server::mail_away`]; a body longer than [`Message::MAX_LEN`] and what a
    /// partition sends past [`Message::MAX_PER_TICK`] in a tick are dropped, each kind logged once
    /// per partition.
    pub(crate) fn deliver(&mut self) {
        let sent: Vec<(Key, Vec<Message>)> = self
            .hosted
            .iter()
            // One that did not step this tick sends nothing anew (`Server::step_partitions`).
            .filter(|h| h.stepped)
            .map(|h| (h.key, G::messages(h.authority.partition().world())))
            .filter(|(_, messages)| !messages.is_empty())
            .collect();
        for (from, messages) in sent {
            let sender = self.hosted[from].name.clone();
            let mut delivered = 0;
            for message in messages {
                let why = if delivered == Message::MAX_PER_TICK {
                    Some((Dropped::TooMany, sender.clone()))
                } else if message.body.len() > Message::MAX_LEN {
                    Some((Dropped::TooLong, sender.clone()))
                } else {
                    match self.index_of(&message.to) {
                        Some(to) => {
                            self.hosted[to].authority.message(&sender, message.body);
                            delivered += 1;
                            None
                        }
                        None => {
                            self.mail_away(&sender, message);
                            None
                        }
                    }
                };
                let Some(why) = why else { continue };
                if !self.dropped.insert(why.clone()) {
                    continue;
                }
                match why {
                    // Logged where it went (`mail_away`).
                    (Dropped::Unhosted, _) => {}
                    (Dropped::TooLong, _) => eprintln!(
                        "integra-server: `{sender}` sends messages longer than {} bytes: dropped",
                        Message::MAX_LEN
                    ),
                    (Dropped::TooMany, _) => eprintln!(
                        "integra-server: `{sender}` sends more than {} messages a tick: the rest \
                         are dropped",
                        Message::MAX_PER_TICK
                    ),
                }
            }
        }
    }

    /// A message `sender` sent to a partition not hosted here goes to the node that hosts it,
    /// through the fleet (which drops it, logging once, when nobody does).
    pub(crate) fn mail_away(&mut self, sender: &str, message: Message) {
        let Message { to, body } = message;
        self.to_fleet(ToFleet::Mail { from: sender.to_string(), to, body });
    }
}
