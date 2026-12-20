#![cfg(unix)]

use rng_finder::InterruptiblePipe;
use std::{
    cell::Cell,
    io::{self, BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    time::Duration,
};

thread_local! {
    static POLLS: Cell<usize> = const { Cell::new(0) };
}

fn cancel_on_retry() -> Result<(), Box<dyn std::error::Error>> {
    let polls = POLLS.get() + 1;
    POLLS.set(polls);
    if polls >= 3 {
        return Err("worker cancelled".into());
    }
    Ok(())
}

#[test]
fn cancellation_interrupts_an_unterminated_record() -> io::Result<()> {
    let (reader, mut writer) = UnixStream::pair()?;
    reader.set_read_timeout(Some(Duration::from_secs(2)))?;
    writer.write_all(b"partial")?;
    let mut pipe = BufReader::new(InterruptiblePipe::new(reader, cancel_on_retry)?);
    let mut record = Vec::new();
    let error = pipe.read_until(b'\n', &mut record).unwrap_err();
    assert_eq!(error.to_string(), "worker cancelled");
    assert_eq!(record, b"partial");
    Ok(())
}

#[test]
fn cancellation_interrupts_a_full_input_pipe() -> io::Result<()> {
    let (mut writer, _reader) = UnixStream::pair()?;
    writer.set_nonblocking(true)?;
    writer.set_write_timeout(Some(Duration::from_secs(2)))?;
    loop {
        match writer.write(&[0; 4096]) {
            Ok(0) => panic!("socket closed"),
            Ok(_) => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
            Err(e) => return Err(e),
        }
    }
    writer.set_nonblocking(false)?;
    let mut pipe = InterruptiblePipe::new(writer, cancel_on_retry)?;
    let error = pipe.write_all(&[1; 4096]).unwrap_err();
    assert_eq!(error.to_string(), "worker cancelled");
    Ok(())
}
