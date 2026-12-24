//! What `ig.cluster` (`../../cluster`) is checked against: the Rust crate `integra-cluster`.
//!
//! `oracle-cluster golden` prints the hashes `cluster/golden_tests.blood` holds. `oracle-cluster serve` listens on
//! a loopback port, prints it, and plays on each connection the part its first line asks for in a conversation with
//! a test of `cluster/interop_tests.blood` (`run.sh`).

mod live;
mod load;
mod messages;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

pub type Failure = Box<dyn std::error::Error + Send + Sync>;

#[tokio::main]
async fn main() -> Result<(), Failure> {
    match std::env::args().nth(1).as_deref() {
        Some("golden") => messages::golden(),
        Some("serve") => serve().await?,
        Some("load") => load::run().await?,
        _ => return Err("oracle-cluster golden | serve | load".into()),
    }
    Ok(())
}

async fn serve() -> Result<(), Failure> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    println!("{}", listener.local_addr()?.port());
    loop {
        let (stream, _) = listener.accept().await?;
        tokio::spawn(async move {
            if let Err(why) = converse(stream).await { eprintln!("oracle-cluster: {why}"); }
        });
    }
}

async fn converse(stream: TcpStream) -> Result<(), Failure> {
    let mut stream = BufReader::new(stream);
    let mut asked = String::new();
    stream.read_line(&mut asked).await?;
    let words: Vec<&str> = asked.split_whitespace().collect();
    let outcome = match words[..] {
        // A server: where it is, and there it stays for as long as the asker does.
        ["server", kind, key] => {
            let port = live::server(kind, key).await?;
            stream.write_all(format!("{port}\n").as_bytes()).await?;
            let _ = stream.read_u8().await;
            return Ok(());
        }
        // Clients: `ok`, or what they found wrong.
        ["client", "control", port, key] => live::control_client(port.parse()?, key).await,
        ["client", "peer", port, key] => live::peer_client(port.parse()?, key).await,
        ["client", "stranger", port, key] => live::stranger(port.parse()?, key).await,
        _ => Err(format!("asked for {asked:?}").into()),
    };
    let line = outcome.map_or_else(|why| format!("{why:?}").replace('\n', " "), |()| "ok".to_string());
    stream.write_all(format!("{line}\n").as_bytes()).await?;
    Ok(())
}

/// `right`, or a failure saying `what`.
pub fn ensure(right: bool, what: &str) -> Result<(), Failure> {
    if right { Ok(()) } else { Err(what.to_string().into()) }
}
