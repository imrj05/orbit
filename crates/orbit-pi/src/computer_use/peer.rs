//! Who is on the other end of the relay socket: the kernel's own answer.

use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;

/// The process id of the peer that connected `stream`, as recorded by the
/// kernel at `connect` time (`LOCAL_PEERPID`). Not spoofable by the peer.
pub(crate) fn peer_pid(stream: &UnixStream) -> std::io::Result<i32> {
    let mut pid: libc::pid_t = 0;
    let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
    // SAFETY: the fd is a live Unix-domain socket borrowed from `stream` for
    // the duration of the call; `pid` and `len` are valid, writable locals,
    // and `len` holds the exact size of the `pid_t` buffer the kernel fills.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&mut pid as *mut libc::pid_t).cast::<libc::c_void>(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    if len as usize != std::mem::size_of::<libc::pid_t>() || pid <= 0 {
        return Err(std::io::Error::other("no peer pid"));
    }
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peer_of_a_local_pair_is_this_process() {
        let (a, _b) = UnixStream::pair().unwrap();
        assert_eq!(peer_pid(&a).unwrap(), std::process::id() as i32);
    }
}
