//! What `ig.net` (`../../net`) is checked against: the Rust crates the engine used before it.
//!
//! `oracle-net golden` prints the transcripts `net/noise_tests.blood` holds. `oracle-net serve`
//! listens on a loopback port, prints it, and does on each connection what its first line asks:
//! one end of a conversation whose other end is a test of `net/interop_tests.blood` (`run.sh`).
//! `oracle-net server` and `oracle-net load` are the two halves of the load test (`load.sh`).

mod load;
mod noise;
mod objects;
mod relay;
mod socket;
mod transport;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

pub type Failure = Box<dyn std::error::Error + Send + Sync>;

#[tokio::main]
async fn main() -> Result<(), Failure> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words[..] {
        ["golden"] => noise::golden(),
        ["serve"] => serve().await,
        ["server", "ws"] => {
            println!("{} -", socket::server().await?);
            std::future::pending().await
        }
        ["server", "wt"] => {
            let (port, hash) = transport::server().await?;
            println!("{port} {hash}");
            std::future::pending().await
        }
        ["load", carrier, port, hash, pid, connections, rate, seconds, bytes] => {
            let shape = load::Shape {
                connections: connections.parse()?,
                rate: rate.parse()?,
                seconds: seconds.parse()?,
                bytes: bytes.parse()?,
            };
            load::run(carrier, port.parse()?, hash, pid.parse()?, shape).await
        }
        _ => Err("oracle-net golden | serve | server ws|wt | load ws|wt|wt-stream PORT HASH PID CONNECTIONS RATE SECONDS BYTES".into()),
    }
}

async fn serve() -> Result<(), Failure> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    println!("{}", listener.local_addr()?.port());
    loop {
        let (stream, _) = listener.accept().await?;
        stream.set_nodelay(true)?;
        tokio::spawn(async move {
            if let Err(why) = converse(stream).await {
                eprintln!("oracle-net: {why}");
            }
        });
    }
}

async fn converse(stream: TcpStream) -> Result<(), Failure> {
    let mut stream = BufReader::new(stream);
    let mut asked = String::new();
    stream.read_line(&mut asked).await?;
    let words: Vec<&str> = asked.split_whitespace().collect();
    match words[..] {
        ["noise", role] => return noise::echo(stream, role == "initiate").await,
        // Servers: where they are, and there they stay for as long as the asker does.
        ["ws-server"] => {
            let port = socket::server().await?;
            stream.write_all(format!("{port}\n").as_bytes()).await?;
        }
        ["wt-server"] => {
            let (port, hash) = transport::server().await?;
            stream.write_all(format!("{port} {hash}\n").as_bytes()).await?;
        }
        ["relay", port, loss, reorder, seed, moves] => {
            let (loss, reorder, seed, moves) = (loss.parse()?, reorder.parse()?, seed.parse()?, moves.parse()?);
            let port = relay::start(port.parse()?, loss, reorder, seed, moves).await?;
            stream.write_all(format!("{port}\n").as_bytes()).await?;
        }
        // Clients: `ok`, or what they found wrong.
        _ => {
            let outcome = match words[..] {
                ["s3", port] => objects::client(port.parse()?).await,
                ["ws-client", port] => socket::client(port.parse()?).await,
                ["wt-client", port, hash] => transport::client(port.parse()?, hash, false).await,
                ["wt-client-lossy", port, hash] => transport::client(port.parse()?, hash, true).await,
                _ => Err(format!("asked for {asked:?}").into()),
            };
            let line = outcome.map_or_else(|why| format!("{why:?}").replace('\n', " "), |()| "ok".to_string());
            stream.write_all(format!("{line}\n").as_bytes()).await?;
            return Ok(());
        }
    }
    let _ = stream.read_u8().await;
    Ok(())
}

/// Bytes a test can tell from any other's: a message of `length`, the `seed`th.
pub fn sample(length: usize, seed: usize) -> Vec<u8> {
    (0..length).map(|i| (i * 31 + (i >> 8) + seed * 7) as u8).collect()
}

/// `right`, or a failure saying `what`.
pub fn ensure(right: bool, what: &str) -> Result<(), Failure> {
    if right { Ok(()) } else { Err(what.to_string().into()) }
}
