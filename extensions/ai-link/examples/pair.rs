//! Synthetic integration checks only. Codes come from a pipe, never arguments.
use sevenpaws_ai_link::{pairing, Config, Connection};
use std::{
    fs::{self, OpenOptions},
    io::{self, IsTerminal, Read, Write},
    path::Path,
};

fn create(path: &Path, data: &[u8]) -> Result<(), &'static str> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|_| "save")?;
    file.write_all(data)
        .and_then(|_| file.sync_all())
        .map_err(|_| "save")
}

fn main() -> Result<(), &'static str> {
    let mut args = std::env::args().skip(1);
    let first = args
        .next()
        .ok_or("usage: pair HOST[:PORT] [NEW_STATE_PATH]")?;
    if first == "--change-address" {
        let address = args.next().ok_or("address")?;
        let state = args.next().ok_or("state")?;
        if args.next().is_some() {
            return Err("invalid");
        }
        let path = Path::new(&state);
        let next = Config::load(path)?.relocated(&address)?;
        let _verified = next.pair(None, Connection::open, |bytes| {
            let staged = path.with_extension(format!("{}.pending", std::process::id()));
            create(&staged, bytes)?;
            fs::rename(staged, path).map_err(|_| "save")
        })?;
    } else {
        let save = args.next();
        if args.next().is_some() || io::stdin().is_terminal() {
            return Err("pipe the code on stdin");
        }
        if save
            .as_deref()
            .is_some_and(|p| Path::new(p).symlink_metadata().is_ok())
        {
            return Err("state exists");
        }
        let mut code = String::new();
        io::stdin()
            .take(33)
            .read_to_string(&mut code)
            .map_err(|_| "stdin")?;
        if code.len() > 32 {
            return Err("code");
        }
        let config = pairing::pair(&first, code.trim_end_matches(['\n', '\r']))?;
        let _verified = config.pair(None, Connection::open, |bytes| match save {
            Some(path) => create(Path::new(&path), bytes),
            None => Ok(()),
        })?;
    }
    println!("READY");
    Ok(())
}
