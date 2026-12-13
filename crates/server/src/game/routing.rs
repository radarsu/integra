//! Seating a signing-in client where the network side says, once the control plane routed it
//! and claimed its character: in a partition hosted here, or one being made here (founded for it,
//! say), once it is hosted.

use super::*;

impl<G: Observed + Hosting + Toolkit> Server<G> {
    /// The hosted partition called `name`.
    pub(crate) fn index_of(&self, name: &str) -> Option<Key> {
        self.hosted.by_name(name)
    }

    /// Seat a signing-in client in `partition`, or in the place `found` says to make (founded for
    /// it), and answer once it is seated, or why not. Fails only if the save writer has stopped.
    pub(crate) fn join(
        &mut self,
        seat: Seat,
        partition: String,
        found: Option<PartitionSpec>,
        reply: JoinReply,
        writes: &Writes,
    ) -> Result<(), SaveError> {
        let bound = Bound::Join { seat: Box::new(seat), reply };
        if let Some(spec) = found {
            return self.host(spec, vec![bound], writes);
        }
        match self.index_of(&partition) {
            Some(key) => self.serve(key, bound),
            None => self.wait_for(partition, bound),
        }
        Ok(())
    }

    /// Seat a client in partition `index`.
    pub(crate) fn seat(&mut self, index: Key, seat: Seat) -> Joined {
        let Seat { who, rates, states, content, controls, kick, peer } = seat;
        let Playing { account, account_id, token, admin, claim, name, identity, profile, record, arrival, origin, provisional } =
            who;
        let hosted = &mut self.hosted[index];
        hosted.routed += 1;
        let actor = hosted.authority.join_as(identity, &name, arrival, profile, record.clone(), origin, provisional);
        hosted.log_account(actor, &account, &name);
        self.accounts.insert(identity, account_id);
        let session = self.next_session;
        self.next_session += 1;
        println!(
            "integra-server: {actor} joined `{}` as `{name}` of `{account}` ({} connected)",
            hosted.name,
            self.sessions.len() + 1
        );
        let partition = hosted.name.clone();
        let signals_from = hosted.authority.partition().tick();
        let rate = Rate::new(rates.wanted, self.state_every);
        let health = rate.health.clone();
        // Before any state: the client paces its timeline and rate control by it.
        let _ = controls.try_send(Control::Message(ServerMsg::Rate { interval: rate.interval as u8 }));
        self.sessions.insert(
            session,
            Session {
                account,
                account_id,
                name,
                identity,
                token,
                admin,
                claim,
                seq: 0,
                origin,
                provisional,
                profile,
                record,
                partition: index,
                actor,
                epoch: 0,
                states,
                content,
                // What the client says it holds already (from its last session in this page),
                // and everything under it, is not sent again, even when a root it named has
                // changed since and names much of it anew; a false claim only leaves the client
                // unable to restore its states.
                known: Known::holding(&rates.known),
                margin: None,
                commands: CommandTimes::default(),
                view: ViewCache::default(),
                controls,
                kick,
                screening: None,
                rate,
                signals_from,
                peer,
                since: Instant::now(),
            },
        );
        Joined { session, actor, partition, health }
    }

    /// Answer a join; if nobody is waiting for the answer any more, the seat it took is let go.
    pub(crate) fn reply(&mut self, reply: JoinReply, result: Result<Joined, NotSeated>) {
        if let Err(Ok(joined)) = reply.send(result) {
            self.end_session(joined.session, Ended::NeverSeated);
        }
    }
}
