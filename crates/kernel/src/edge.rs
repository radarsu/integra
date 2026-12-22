//! Edges: the moments a component changes, emitted as signals by the rules themselves.
//!
//! What a client shows happening (someone jumped, landed, was knocked out, came to; a beast began
//! to hunt) is often no single rule's doing but the edge of some state: a flag set, a mood
//! changed. A client that found those edges by comparing the frames it draws would find them on
//! whichever world it happened to read (the predicted present, the timeline's past), each feature
//! its own way, with nothing to tell its own predicted edge from the server's confirmed one, and
//! nothing to withdraw one the prediction got wrong. So the rules emit them, as
//! [signals](crate::signal) like any other, and presentation only listens (as Unreal's gameplay
//! cues flow from abilities to presentation, never inferred by it).
//!
//! An [`Edge`] reads one component: registered with the schema ([`SchemaBuilder::edge`],
//! `Rules::edge`), it is shown every entity whose value of that component changed over a step
//! ([`Edge::changed`]: as it was when the step began, as it is when it ended, `None` where the
//! entity had none), in id order, and says what to emit ([`Emits`]). The step's own systems do the
//! rest: a game built with [`Rules`](crate::Rules) gets a system that keeps the watched
//! components first in every tick (`edges.before`) and one that compares and emits last
//! (`edges`), so an edge sees everything every system did. The two live within one step, so what
//! the edges emit is a function of the world the step began from and its input, as every signal
//! is: replays, forks and the client's prediction emit the same, with the same keys (predicted
//! once, confirmed once: `integra_client::signals`). A column no system touched (its stamp the
//! same, [`World::column_stamp`](crate::World::column_stamp)) is not compared at all.
//!
//! What a step's [ops](crate::tool) changed before its systems ran is not an edge (they are
//! applied before the watched components are kept).

use std::any::Any;
use std::sync::Mutex;

use bytemuck::Pod;

use crate::component::{Component, Schema};
use crate::id::EntityId;
use crate::signal::Signal;
use crate::world::World;

/// An edge of one component (see the [module docs](self)).
pub trait Edge: 'static {
    /// The component whose changes it reads.
    type Of: Component;

    /// What `id`'s change over a step emits: `before` its `Of` as the step began, `after` as it
    /// ended (`None`: it had none then). Called for each entity whose value changed, in id order,
    /// with the world as the step left it.
    fn changed(world: &World, id: EntityId, before: Option<&Self::Of>, after: Option<&Self::Of>, emit: &mut Emits<'_>);
}

/// What an [`Edge`] emits, added to the step's signals in the order emitted.
pub struct Emits<'a> {
    schema: &'a Schema,
    out: Vec<(u16, [EntityId; 2], Vec<u8>)>,
}

impl Emits<'_> {
    /// Emit `signal` in this tick. Panics if its kind is not in the schema.
    pub fn emit<T: Signal>(&mut self, signal: T) {
        let kind = self.schema.signal_index::<T>() as u16;
        self.out.push((kind, signal.parties(), bytemuck::bytes_of(&signal).to_vec()));
    }
}

/// One edge as the schema holds it.
pub struct EdgeInfo {
    pub name: &'static str,
    pub(crate) capture: fn(&World) -> Captured,
    pub(crate) detect: fn(&World, Captured, &mut Emits<'_>),
}

impl EdgeInfo {
    pub(crate) fn of<E: Edge>() -> EdgeInfo {
        EdgeInfo { name: std::any::type_name::<E>(), capture: capture::<E::Of>, detect: detect::<E> }
    }
}

/// A watched column as a step began: its stamp and its rows.
pub(crate) struct Captured {
    stamp: u64,
    rows: Box<dyn Any + Send>,
}

fn capture<T: Component>(world: &World) -> Captured {
    let stamp = world.column_stamp(world.schema().index_of::<T>());
    let rows: Vec<(EntityId, T)> = world.iter::<T>().map(|(e, v)| (e, *v)).collect();
    Captured { stamp, rows: Box::new(rows) }
}

fn same<T: Pod>(a: &T, b: &T) -> bool {
    bytemuck::bytes_of(a) == bytemuck::bytes_of(b)
}

fn detect<E: Edge>(world: &World, before: Captured, emits: &mut Emits<'_>) {
    if world.column_stamp(world.schema().index_of::<E::Of>()) == before.stamp {
        return;
    }
    let before = before.rows.downcast::<Vec<(EntityId, E::Of)>>().expect("captured as its own type");
    let mut was = before.iter().peekable();
    for (id, now) in world.iter::<E::Of>() {
        while let Some((gone, value)) = was.next_if(|(e, _)| *e < id) {
            E::changed(world, *gone, Some(value), None, emits);
        }
        match was.next_if(|(e, _)| *e == id) {
            Some((_, value)) if same(value, now) => {}
            Some((_, value)) => E::changed(world, id, Some(value), Some(now), emits),
            None => E::changed(world, id, None, Some(now), emits),
        }
    }
    for (gone, value) in if crate::fault!("kernel.edge_drops_trailing") { [].iter().peekable() } else { was } {
        E::changed(world, *gone, Some(value), None, emits);
    }
}

/// What the edges keep between the two systems of one step (`World::derived`: it lives only from
/// the first system of a step to its last, so a world stepped with or without it is the same).
#[derive(Default)]
struct Kept(Mutex<Vec<Captured>>);

/// The first system of every tick of rules with edges (`edges.before`): keep every watched column.
pub fn before<C>(world: &mut World, _: &crate::TickInput<C>) {
    let captured: Vec<Captured> = world.schema().edges().iter().map(|e| (e.capture)(world)).collect();
    *world.derived::<Kept>().0.lock().expect("no panic holds it") = captured;
}

/// The last system of every tick of rules with edges (`edges`): compare every watched column with
/// what [`before`] kept, and emit what the edges say.
pub fn after<C>(world: &mut World, _: &crate::TickInput<C>) {
    let kept = std::mem::take(&mut *world.derived::<Kept>().0.lock().expect("no panic holds it"));
    if kept.is_empty() {
        return;
    }
    let schema = world.schema().clone();
    let mut emits = Emits { schema: &schema, out: Vec::new() };
    for (edge, captured) in schema.edges().iter().zip(kept) {
        (edge.detect)(world, captured, &mut emits);
    }
    for (kind, parties, bytes) in emits.out {
        world.push_signal(kind, parties, &bytes);
    }
}
