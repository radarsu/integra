//! A bad network: UDP on its way to a server, some of it lost, some of it late, and through a router
//! that gives its clients another port now and then.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::UdpSocket;
use tokio::task::JoinHandle;

use crate::Failure;

/// What becomes of each packet: one draw decides, so a run can be had again.
struct Weather {
    state: u64,
    loss: u64,
    reorder: u64,
}

enum Fate {
    Lost,
    Late(Duration),
    Through,
}

impl Weather {
    fn draw(&mut self) -> u64 {
        // SplitMix64.
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.state ^ (self.state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn fate(&mut self) -> Fate {
        let n = self.draw() % 1000;
        if n < self.loss {
            Fate::Lost
        } else if n < self.loss + self.reorder {
            Fate::Late(Duration::from_micros(1000 + self.draw() % 15_000))
        } else {
            Fate::Through
        }
    }
}

/// Sends `packet` on, or not, or later.
fn pass(weather: &Mutex<Weather>, by: &Arc<UdpSocket>, to: SocketAddr, packet: Vec<u8>) {
    let fate = weather.lock().unwrap().fate();
    let by = by.clone();
    tokio::spawn(async move {
        match fate {
            Fate::Lost => return,
            Fate::Late(by) => tokio::time::sleep(by).await,
            Fate::Through => {}
        }
        let _ = by.send_to(&packet, to).await;
    });
}

/// The port by which a client is known to the server.
struct Mapping {
    back: Arc<UdpSocket>,
    /// How many packets went out through it.
    sent: u64,
    hears: JoinHandle<()>,
}

/// A relay before the server at `port`: of 1000 packets either way it loses `loss` and holds
/// `reorder` back past others. After every `moves` packets of a client, unless that is 0, it forgets
/// the port that one had, and gives it another.
pub async fn start(port: u16, loss: u64, reorder: u64, seed: u64, moves: u64) -> Result<u16, Failure> {
    let front = Arc::new(UdpSocket::bind("127.0.0.1:0").await?);
    let here = front.local_addr()?.port();
    let weather = Arc::new(Mutex::new(Weather { state: seed, loss, reorder }));
    let server: SocketAddr = ([127, 0, 0, 1], port).into();
    tokio::spawn(async move {
        let mut backs: HashMap<SocketAddr, Mapping> = HashMap::new();
        let mut buffer = vec![0; 65_536];
        while let Ok((n, client)) = front.recv_from(&mut buffer).await {
            if moves > 0 && backs.get(&client).is_some_and(|known| known.sent >= moves) {
                backs.remove(&client).unwrap().hears.abort();
            }
            if !backs.contains_key(&client) {
                let Ok(back) = UdpSocket::bind("127.0.0.1:0").await else { return };
                let back = Arc::new(back);
                let (front, weather, hearing) = (front.clone(), weather.clone(), back.clone());
                let hears = tokio::spawn(async move {
                    let mut buffer = vec![0; 65_536];
                    while let Ok((n, _)) = hearing.recv_from(&mut buffer).await {
                        pass(&weather, &front, client, buffer[..n].to_vec());
                    }
                });
                backs.insert(client, Mapping { back, sent: 0, hears });
            }
            let known = backs.get_mut(&client).unwrap();
            known.sent += 1;
            pass(&weather, &known.back, server, buffer[..n].to_vec());
        }
    });
    Ok(here)
}
