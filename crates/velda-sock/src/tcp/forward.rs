use std::sync::atomic::{AtomicBool, Ordering};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;

use crate::connection::Connection;
use crate::error::{Result, SockError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TransferStats {
    pub client_to_server_bytes: u64,
    pub server_to_client_bytes: u64,
}

impl TransferStats {
    #[inline]
    pub const fn new(client_to_server_bytes: u64, server_to_client_bytes: u64) -> Self {
        Self {
            client_to_server_bytes,
            server_to_client_bytes,
        }
    }

    #[inline]
    pub const fn total_bytes(&self) -> u64 {
        self.client_to_server_bytes + self.server_to_client_bytes
    }
}

pub async fn forward_bidirectional<C, S>(
    client: &mut C,
    server: &mut S,
    buffer_size: usize,
) -> Result<TransferStats>
where
    C: AsyncRead + AsyncWrite + Unpin + ?Sized,
    S: AsyncRead + AsyncWrite + Unpin + ?Sized,
{
    let (client_to_server, server_to_client) =
        tokio::io::copy_bidirectional_with_sizes(client, server, buffer_size, buffer_size)
            .await
            .map_err(SockError::Forward)?;

    Ok(TransferStats::new(client_to_server, server_to_client))
}

#[cfg(target_os = "linux")]
struct SplicePipe {
    read_fd: libc::c_int,
    write_fd: libc::c_int,
}

#[cfg(target_os = "linux")]
impl SplicePipe {
    fn new(pipe_size: usize) -> std::io::Result<Self> {
        let mut fds = [0 as libc::c_int; 2];
        // SAFETY: `fds` is a valid 2-element stack array writable by `pipe2`.
        let ret = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) };
        if ret != 0 {
            return Err(std::io::Error::last_os_error());
        }

        let pipe = Self {
            read_fd: fds[0],
            write_fd: fds[1],
        };

        if pipe_size > 0 {
            // SAFETY: `pipe.write_fd` is a valid open pipe fd owned by `pipe`.
            unsafe {
                libc::fcntl(pipe.write_fd, libc::F_SETPIPE_SZ, pipe_size as libc::c_int);
            }
        }

        Ok(pipe)
    }
}

#[cfg(target_os = "linux")]
impl Drop for SplicePipe {
    fn drop(&mut self) {
        // SAFETY: `read_fd` and `write_fd` are valid fds exclusively owned by `self`.
        unsafe {
            libc::close(self.read_fd);
            libc::close(self.write_fd);
        }
    }
}

#[cfg(target_os = "linux")]
async fn splice_stream_to_stream(
    from: &TcpStream,
    to: &TcpStream,
    pipe: &SplicePipe,
    chunk_size: usize,
    has_activity: Option<&AtomicBool>,
) -> std::io::Result<u64> {
    use std::os::fd::AsRawFd;
    let from_fd = from.as_raw_fd();
    let to_fd = to.as_raw_fd();
    let mut total_bytes = 0u64;

    loop {
        let n = from
            .async_io(tokio::io::Interest::READABLE, || {
                // SAFETY: `from_fd` and `pipe.write_fd` are live fds for the duration of the borrow.
                let res = unsafe {
                    libc::splice(
                        from_fd,
                        std::ptr::null_mut(),
                        pipe.write_fd,
                        std::ptr::null_mut(),
                        chunk_size,
                        libc::SPLICE_F_MOVE | libc::SPLICE_F_NONBLOCK,
                    )
                };
                if res < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(res as usize)
            })
            .await?;

        if n == 0 {
            break;
        }

        if let Some(act) = has_activity {
            // Relaxed: liveness hint for the idle watchdog; no ordering required.
            act.store(true, Ordering::Relaxed);
        }

        let mut written = 0;
        while written < n {
            let m = to
                .async_io(tokio::io::Interest::WRITABLE, || {
                    // SAFETY: `pipe.read_fd` and `to_fd` are live fds for the duration of the borrow.
                    let res = unsafe {
                        libc::splice(
                            pipe.read_fd,
                            std::ptr::null_mut(),
                            to_fd,
                            std::ptr::null_mut(),
                            n - written,
                            libc::SPLICE_F_MOVE | libc::SPLICE_F_NONBLOCK,
                        )
                    };
                    if res < 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(res as usize)
                })
                .await?;

            if m == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::WriteZero,
                    "zero bytes spliced to target socket",
                ));
            }
            written += m;
        }

        total_bytes += n as u64;
    }

    Ok(total_bytes)
}

#[cfg(target_os = "linux")]
async fn splice_bidirectional(
    client: &mut TcpStream,
    server: &mut TcpStream,
    chunk_size: usize,
    has_activity: Option<&AtomicBool>,
) -> std::io::Result<TransferStats> {
    use std::os::fd::AsRawFd;
    let client_fd = client.as_raw_fd();
    let server_fd = server.as_raw_fd();

    let pipe_c2s = SplicePipe::new(chunk_size)?;
    let pipe_s2c = SplicePipe::new(chunk_size)?;

    let (client_to_server, server_to_client) = tokio::try_join!(
        async {
            let res =
                splice_stream_to_stream(client, server, &pipe_c2s, chunk_size, has_activity).await;
            if res.is_ok() {
                // SAFETY: `server_fd` is live for the duration of `splice_bidirectional`.
                unsafe {
                    libc::shutdown(server_fd, libc::SHUT_WR);
                }
            }
            res
        },
        async {
            let res =
                splice_stream_to_stream(server, client, &pipe_s2c, chunk_size, has_activity).await;
            if res.is_ok() {
                // SAFETY: `client_fd` is live for the duration of `splice_bidirectional`.
                unsafe {
                    libc::shutdown(client_fd, libc::SHUT_WR);
                }
            }
            res
        }
    )?;

    Ok(TransferStats::new(client_to_server, server_to_client))
}

pub async fn forward_connection(
    mut client: Connection,
    mut server: TcpStream,
    buffer_size: usize,
    idle_timeout: Option<std::time::Duration>,
) -> Result<TransferStats> {
    let has_activity = AtomicBool::new(false);

    let forward_fut = async {
        #[cfg(target_os = "linux")]
        {
            let act_ref = idle_timeout.is_some().then_some(&has_activity);
            match splice_bidirectional(client.stream_mut(), &mut server, buffer_size, act_ref).await
            {
                Ok(stats) => return Ok(stats),
                Err(err) => {
                    tracing::debug!(
                        error = %err,
                        "splice_bidirectional unavailable, falling back to copy_bidirectional"
                    );
                }
            }
        }

        forward_bidirectional(client.stream_mut(), &mut server, buffer_size).await
    };

    let stats = if let Some(timeout) = idle_timeout {
        let watchdog = async {
            loop {
                tokio::time::sleep(timeout).await;
                // Relaxed: liveness hint cleared once per watchdog period.
                if has_activity.swap(false, Ordering::Relaxed) {
                    continue;
                }
                return Err(SockError::Forward(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "L4 raw TCP stream idle timeout exceeded",
                )));
            }
        };

        tokio::select! {
            res = forward_fut => res?,
            err = watchdog => err?,
        }
    } else {
        forward_fut.await?
    };

    client.add_bytes_transferred(stats.client_to_server_bytes, stats.server_to_client_bytes);
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_stats() {
        let stats = TransferStats::new(1024, 2048);
        assert_eq!(stats.client_to_server_bytes, 1024);
        assert_eq!(stats.server_to_client_bytes, 2048);
        assert_eq!(stats.total_bytes(), 3072);
    }
}
