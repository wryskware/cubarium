//! ORDERS-UI-LIVE-5 probe: load a save, paused, and time one `paint` edit sent as the HUD's
//! brush sends it (`edit_send`, then `take_reply` until it lands), printing the reply.
//!
//!   cargo run -p cubarium-session --example paint_probe -- <save dir> '<edit json>' [<edit json> ...]

use std::path::Path;
use std::time::{Duration, Instant};

use cubarium_observatory::Command;
use cubarium_session::{Reply, Session, SessionOptions, SimParams};
use serde_json::Value;

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().expect("a save dir");
    let exec = SimParams { threads: 4, ..Default::default() };
    let session = Session::new(SessionOptions { feed: false, exec, ..Default::default() });
    let t = Instant::now();
    session.load_blocking(Path::new(&dir), Duration::from_secs(120)).expect("load");
    session.command(Command::Pause);
    println!("loaded in {:.1} s", t.elapsed().as_secs_f64());
    for raw in args {
        let cmd: Value = serde_json::from_str(&raw).expect("edit json");
        let t = Instant::now();
        let ticket = session.edit_send(&cmd);
        let reply = loop {
            match session.take_reply(ticket) {
                Reply::Pending => std::thread::sleep(Duration::from_millis(5)),
                other => break other,
            }
        };
        let s = format!("{reply:?}");
        println!("{:.3} s: {}", t.elapsed().as_secs_f64(), &s[..s.len().min(600)]);
    }
}
