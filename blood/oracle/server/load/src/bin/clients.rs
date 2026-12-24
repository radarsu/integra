//! Clients of the engine's own (`integra netcheck`) playing the toy on any server that speaks the
//! engine's protocol: `clients URL DATA [--clients 32] [--seconds 30] [--webtransport]
//! [--latency 0] [--jitter 0] [--reconnect-after S]`. Says what they saw, as JSON, without each
//! client's own report unless `--each`.

#[path = "../../../../../../crates/cli/src/netcheck.rs"]
mod netcheck;
#[allow(dead_code)]
#[path = "../../../../../../crates/cli/src/predict.rs"]
mod predict;

fn main() -> Result<(), String> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let [url, data, rest @ ..] = &words[..] else { return Err("clients URL DATA [options]".into()) };
    let is = |name: &str| rest.iter().any(|word| word == name);
    let number = |name: &str, default: u64| match rest.iter().position(|word| word == name) {
        Some(at) => rest.get(at + 1).and_then(|n| n.parse().ok()).ok_or(format!("{name} takes a number")),
        None => Ok(default),
    };
    integra_data::load(std::path::Path::new(data))?;
    let mut said = netcheck::run::<integra_toy::Toy>(url, &netcheck::Options {
        webtransport: is("--webtransport"),
        clients: number("--clients", 32)? as u32,
        seconds: number("--seconds", 30)?,
        latency_ms: number("--latency", 0)?,
        jitter_ms: number("--jitter", 0)?,
        state_interval: 1,
        lite: false,
        replay_budget_ms: None,
        reconnect_after: is("--reconnect-after").then(|| number("--reconnect-after", 0)).transpose()?,
        accounts: netcheck::Accounts { prefix: "caller".into(), password: "a long password".into() },
    })?;
    if !is("--each") {
        said.as_object_mut().ok_or("netcheck says an object")?.remove("per_client");
    }
    println!("{said}");
    Ok(())
}
