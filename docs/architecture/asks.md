# Asks

What a player asks of the rules once (buy this, join that party, set out for there): a typed value, carried out exactly once, predicted, and answered with done or why not.

A game has two kinds of input. A **command** (`ig.kernel.Play`) is what a player does all the time:
one a tick, repeated while none arrives, folded with its neighbours when a link stalls, continued
for everyone else by a guess. An **ask** (`blood/kernel/ask.blood`) is made once, and none of that may
happen to it. So an ask is no field of the command: it is a value of a type of its own, and the engine
owns everything between the press and the answer.

This is what a reliable server RPC is in Unreal Engine, with three things an RPC leaves to the game:
it is predicted by the code the server runs, it is recorded and replayed as input, and its result
comes back typed.

```blood
@derive(Copy, Eq, std.Json, ig.kernel.Wire, ig.kernel.Ask)
@ig.kernel.Ask(name: "game.Party")
pub enum Order { Invite { whom: EntityId }, Accept, Leave }

fn carry_out_orders(mut world: World<State>, input: TickInput<Input>) {
    // `body_of` says whom an actor's asks are carried out for; the closure answers a Result<(), Refused>.
    ig.kernel.carry_out(mut world, input, body_of) { mut world, who, move order: Order =>
        match order {
            .Invite { whom } => invite(mut world, who, whom),
            .Accept => accept(mut world, who),
            .Leave => leave(mut world, who),
        }
    }
}

// In the feature's plugin: a system of its own, placed as any system is. `Refused` is at most 16 bytes.
rules.ask(ig.kernel.ask_info<Order, Refused>(), carry_out_orders, When { after: ["progression"], before: ["parties"] })
```

The game says whom an actor's asks are carried out for (`body_of` here): the entity it plays,
or none while none may be.

A client asks with `Predictor.ask(Order.Accept)` and reads what became of it with
`Predictor.asks()`:

| Call | Says |
|---|---|
| `last<Order>()` | the newest ask of that kind: `Unknown`, `Done`, `Refused(why)` or `Void`, and whether the server said so (`settled`) or the client's own prediction did |
| `is_pending<Order>()` | it is on its way: the server has not said |
| `refused<Order>()` | why the server refused it, if it did |
| `forget<Order>()` | the panel that asked is shut: say nothing of it any more |

## What the engine guarantees

- **Exactly once, in order.** Each ask has a number, counted from 1 for its actor (`Asked.serial`).
  It rides a command (`Sent { command, asks }`, at most `MAX_ASKS` each, `MAX_ASK_BYTES` an ask) and
  the server's `Authority` takes only the number after the last it took, whichever copy arrives
  first: none twice, none before an earlier one that was lost, whatever becomes of the command it
  came with (one dropped from a full inbox leaves its asks to the next). The rules
  never see a repeat, so they keep no serial and need not be idempotent.
- **It arrives.** Every state says the last number taken (`StateMsg.asked`). An ask whose command the
  server passed over goes again with the next one, in its place in the order.
- **It is input.** Asks are in the tick's `TickInput`, so a recording has them and a replay carries
  them out, and a client predicts its own by stepping the same schedule.
- **It is answered to whoever asked, alone.** The answer is a signal (`Answered`, `Signal.OWN`): sent
  to the asker's client and nobody else's, and in no component. A refusal must leave the world as it
  was.
- **Anything may arrive.** A client chooses the bytes. Those that are no value of their kind, whole,
  do nothing; the number is taken so the client stops sending it, and it learns the ask came to
  nothing (`Outcome.Void`).

## What it costs

An ask is a few bytes in the one command that carries it, against a field in every command of every
player and in every state sent of them. A kind of ask is one system, which returns at once on a tick
nobody asked anything.

## When it is not an ask

- **Held or repeated** (steering, a button, what the crosshair is on): the command.
- **Pressed in a fight, where a tick matters**: a button of the command, which the rules read as
  fresh by its edge, so lag compensation and prediction treat it as part of the movement it came
  with. An ask is carried out on the same tick as its command, but nobody else's client guesses it.
- **An operator's** (a developer's tool, an agent's): `Game.tools`.

## Tools

`integra rpc` makes asks as JSON beside a step's commands (`asks`) and gives back their answers
(`answers`); its `schema` lists every kind with its variants. Drivers with no client of their own (a
test, a bot's harness) put one straight in a tick: `TickInput.ask(actor, &ask)`, and read
`Signals.answers<Order, Refused>()` after it.
