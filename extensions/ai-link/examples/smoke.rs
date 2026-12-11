//! Run only against a test hub. Never prints credentials or session identifiers.
use sevenpaws_ai_link::{Config, Connection};
use std::{
    io::Write,
    path::Path,
    time::{Duration, Instant},
};

fn main() -> Result<(), &'static str> {
    let mut args = std::env::args().skip(1);
    let file = args.next().ok_or("usage: smoke PATH [COUNT]")?;
    let count = args
        .next()
        .map_or(Ok(1usize), |arg| arg.parse().map_err(|_| "invalid count"))?;
    let config = Config::load(Path::new(&file))?;
    let mut connection = Connection::open(&config)?;
    println!("READY");
    std::io::stdout().flush().map_err(|_| "stdout")?;
    let start = Instant::now();
    let mut received = 0;
    while received < count {
        if start.elapsed() > Duration::from_secs(40) {
            return Err("timeout");
        }
        if let Some(e) = connection.next_event()? {
            println!(
                "{}",
                serde_json::json!({"source":e.source,"state":e.state,"summary":e.summary})
            );
            received += 1;
        }
    }
    Ok(())
}
