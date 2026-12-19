//! A managed process whose lifetime is observable without PID reuse or OS-specific signals.
use std::{
    env,
    io::{Read, Write},
    net::TcpStream,
    time::Duration,
};

fn main() -> std::io::Result<()> {
    assert_eq!(env::args().nth(5).as_deref(), Some("start"));
    let mut parent = TcpStream::connect((
        "127.0.0.1",
        env::var("TEST_PARENT_PORT")
            .unwrap()
            .parse::<u16>()
            .unwrap(),
    ))?;
    parent.set_read_timeout(Some(Duration::from_secs(30)))?;
    parent.write_all(b"started")?;
    // Closing the test harness also releases the child on test failure.
    parent.read_exact(&mut [0])?;
    Ok(())
}
