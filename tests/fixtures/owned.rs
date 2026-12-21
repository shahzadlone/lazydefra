//! The PTY harness controls when a CLI reply arrives and observes managed shutdown.
use std::{
    env,
    io::{Read, Write},
    net::TcpStream,
    time::Duration,
};

fn main() -> std::io::Result<()> {
    let mut parent = TcpStream::connect((
        "127.0.0.1",
        env::var("TEST_PARENT_PORT")
            .unwrap()
            .parse::<u16>()
            .unwrap(),
    ))?;
    parent.set_read_timeout(Some(Duration::from_secs(30)))?;
    match env::args().nth(5).as_deref() {
        Some("start") => {
            parent.write_all(b"started")?;
            // Closing the harness also releases the child on test failure.
            parent.read_exact(&mut [0])?;
        }
        Some("client") => {
            parent.write_all(b"pending")?;
            parent.read_exact(&mut [0])?;
            println!("alpha-only reply");
        }
        _ => panic!("expected a start or client command"),
    }
    Ok(())
}
