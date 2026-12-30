//! Sleeping until the meter sends something.

use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

/// Waits until one of the descriptors can be read, or has failed; `None` waits
/// forever. `false` after the timeout, or earlier if a signal came.
pub(crate) fn readable(fds: &[&dyn AsFd], timeout: Option<Duration>) -> io::Result<bool> {
    let mut fds: Vec<_> = fds.iter().map(|fd| PollFd::new(fd, PollFlags::IN)).collect();
    // A timeout too long for the kernel is as good as none.
    let timeout = timeout.and_then(|t| Timespec::try_from(t).ok());
    match poll(&mut fds, timeout.as_ref()) {
        Ok(n) => Ok(n > 0),
        Err(Errno::INTR) => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Lets a thread sleep until the meter sends something or `wake` is called.
pub(crate) struct Events {
    meter: OwnedFd,
    woken: UnixStream,
    waker: UnixStream,
}

impl Events {
    pub(crate) fn new(meter: OwnedFd) -> io::Result<Self> {
        let (woken, waker) = UnixStream::pair()?;
        woken.set_nonblocking(true)?;
        waker.set_nonblocking(true)?;
        Ok(Events { meter, woken, waker })
    }

    pub(crate) fn wait(&self) -> io::Result<()> {
        readable(&[&self.meter, &self.woken], None)?;
        // Read all, since one look at the meter is enough for many calls.
        while io::Read::read(&mut &self.woken, &mut [0; 64]).is_ok_and(|n| n == 64) {}
        Ok(())
    }

    pub(crate) fn wake(&self) {
        // If this fails, the socket is full, and `wait` returns anyway.
        let _ = io::Write::write(&mut &self.waker, &[0]);
    }
}
