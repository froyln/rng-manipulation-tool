use std::{
    io::{self, Read, Write},
    os::fd::AsRawFd,
};

/// Keep worker cancellation and deadlines responsive even if a child stalls
/// during a partial line or before it consumes all of its input.
pub struct InterruptiblePipe<T>(T, fn() -> Result<(), Box<dyn std::error::Error>>);

impl<T: AsRawFd> InterruptiblePipe<T> {
    pub fn new(pipe: T, check: fn() -> Result<(), Box<dyn std::error::Error>>) -> io::Result<Self> {
        let fd = pipe.as_raw_fd();
        // SAFETY: pipe owns this descriptor. Both calls use integer flags.
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags < 0 || libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(Self(pipe, check))
    }

    fn transfer(
        &mut self,
        events: libc::c_short,
        mut op: impl FnMut(&mut T) -> io::Result<usize>,
    ) -> io::Result<usize> {
        let mut poll = libc::pollfd {
            fd: self.0.as_raw_fd(),
            events,
            revents: 0,
        };
        loop {
            (self.1)().map_err(|error| io::Error::other(error.to_string()))?;
            match op(&mut self.0) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                result => return result,
            }
            // SAFETY: poll describes the one live pipe owned by self.
            if unsafe { libc::poll(&mut poll, 1, 50) } < 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error);
                }
            }
        }
    }
}

impl<T: Read + AsRawFd> Read for InterruptiblePipe<T> {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        self.transfer(libc::POLLIN, |pipe| pipe.read(bytes))
    }
}

impl<T: Write + AsRawFd> Write for InterruptiblePipe<T> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.transfer(libc::POLLOUT, |pipe| pipe.write(bytes))
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}
