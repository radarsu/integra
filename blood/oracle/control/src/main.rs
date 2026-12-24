//! What `ig.control` (`../../control`) is checked against: the Rust crate `integra-control`, playing the toy game.
//!
//! `oracle-control golden` prints what `control/golden_tests.blood` holds. `oracle-control serve` listens on a loopback
//! port, prints it, and plays on each connection the part its first line asks for in a conversation with a test of
//! `control/interop_tests.blood` (`run.sh`).

mod live;
mod load;
mod passwords;
mod script;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

pub type Failure = Box<dyn std::error::Error + Send + Sync>;

#[tokio::main]
async fn main() -> Result<(), Failure> {
    match std::env::args().nth(1).as_deref() {
        Some("golden") => {
            passwords::golden();
            for seed in 1..=3 { script::golden(seed, 8_000).await; }
        }
        Some("serve") => serve().await?,
        Some("fill") => load::fill(&std::env::args().nth(2).ok_or("which database?")?)?,
        Some("load") => load::run(&std::env::args().nth(2).ok_or("which database?")?).await?,
        _ => return Err("oracle-control golden | serve | fill DATABASE | load DATABASE".into()),
    }
    Ok(())
}

async fn serve() -> Result<(), Failure> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    println!("{}", listener.local_addr()?.port());
    loop {
        let (stream, _) = listener.accept().await?;
        tokio::spawn(async move {
            if let Err(why) = converse(stream).await { eprintln!("oracle-control: {why}"); }
        });
    }
}

async fn converse(stream: TcpStream) -> Result<(), Failure> {
    let mut stream = BufReader::new(stream);
    let mut asked = String::new();
    stream.read_line(&mut asked).await?;
    let words: Vec<&str> = asked.split_whitespace().collect();
    let outcome = match words[..] {
        // A control plane over `db`: where it is, and there it stays for as long as the asker does.
        ["plane", key, db] => {
            let (port, served) = live::plane(key, db).await?;
            stream.write_all(format!("{port}\n").as_bytes()).await?;
            let _ = stream.read_u8().await;
            served.abort();
            return Ok(());
        }
        // `ok`, or what is wrong.
        ["node", port, key] => live::node(port.parse()?, key).await,
        ["write", db] => live::write(db).await,
        ["read", db] => live::read(db).await,
        ["verify", phc, password] => passwords::verify(phc, password),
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
