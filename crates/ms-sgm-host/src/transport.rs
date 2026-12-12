//! Layer 4 (transport): async zero-copy network abstraction.
//!
//! Spec targets:
//! - Non-blocking I/O (`io_uring`) so packet send overlaps with CPU crypto.
//! - Zero-copy large-frame (jumbo) transfer.
//! - Tokio runtime integration for async orchestration.
//!
//! Backends:
//! - Linux + `transport-uring` feature: io_uring-backed framed TCP transport.
//! - Fallback: standard TCP (portable).

use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
#[cfg(all(target_os = "linux", feature = "transport-uring"))]
use std::os::fd::AsRawFd;
use std::time::Duration;

pub const DEFAULT_FRAME_SIZE: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportBackend {
    /// Preferred on Linux >= 6.1: io_uring submission queue.
    IoUring,
    /// Portable fallback.
    StdTcp,
}

#[derive(Debug, Clone)]
pub struct TransportConfig {
    pub backend: TransportBackend,
    pub peer: String,
    pub port: u16,
    /// Use jumbo frames when the path MTU allows it.
    pub jumbo_frames: bool,
    /// Frame size used by the streaming pipeline (default 64KB).
    pub frame_size: usize,
    /// Accept/listen mode when peer is empty or party==BOB listener role.
    pub listen: bool,
}

impl Default for TransportConfig {
    fn default() -> Self {
        Self {
            backend: TransportBackend::IoUring,
            peer: "127.0.0.1".to_string(),
            port: 9000,
            jumbo_frames: true,
            frame_size: DEFAULT_FRAME_SIZE,
            listen: false,
        }
    }
}

/// Minimal send/receive contract used by the streaming pipeline.
/// Implementations MUST NOT copy the payload more than once end-to-end.
pub trait ZeroCopyTransport {
    fn send_frame(&mut self, buf: &[u8]) -> io::Result<()>;
    fn recv_frame(&mut self, buf: &mut [u8]) -> io::Result<usize>;
    fn backend_name(&self) -> &'static str;
}

/// Standard TCP fallback (portable). Uses read_exact/write_all on a single
/// connected stream; no userspace re-copy beyond the caller buffer.
pub struct TcpTransport {
    stream: TcpStream,
}

impl TcpTransport {
    pub fn connect(peer: &str, port: u16) -> io::Result<Self> {
        let addr = format!("{}:{}", peer, port);
        let stream = TcpStream::connect(addr)?;
        tune_stream(&stream)?;
        Ok(Self { stream })
    }

    pub fn listen(port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind(("0.0.0.0", port))?;
        let (stream, _) = listener.accept()?;
        tune_stream(&stream)?;
        Ok(Self { stream })
    }

    pub fn from_stream(stream: TcpStream) -> io::Result<Self> {
        tune_stream(&stream)?;
        Ok(Self { stream })
    }
}

fn tune_stream(stream: &TcpStream) -> io::Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    Ok(())
}

impl ZeroCopyTransport for TcpTransport {
    fn send_frame(&mut self, buf: &[u8]) -> io::Result<()> {
        // Length-prefixed framing (u32 LE) + payload.
        let len = (buf.len() as u32).to_le_bytes();
        self.stream.write_all(&len)?;
        self.stream.write_all(buf)?;
        self.stream.flush()
    }

    fn recv_frame(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut len_buf = [0u8; 4];
        self.stream.read_exact(&mut len_buf)?;
        let len = u32::from_le_bytes(len_buf) as usize;
        if len > buf.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("frame too large: {} > {}", len, buf.len()),
            ));
        }
        self.stream.read_exact(&mut buf[..len])?;
        Ok(len)
    }

    fn backend_name(&self) -> &'static str {
        "std-tcp"
    }
}

/// Linux io_uring transport. Submits send/recv operations through the kernel
/// submission queue, avoiding extra userspace copies and allowing overlap with
/// CPU crypto when used in a pipelined loop.
#[cfg(all(target_os = "linux", feature = "transport-uring"))]
pub struct UringTransport {
    stream: TcpStream,
    ring: io_uring::IoUring,
}

#[cfg(all(target_os = "linux", feature = "transport-uring"))]
impl UringTransport {
    pub fn connect(peer: &str, port: u16) -> io::Result<Self> {
        let stream = TcpStream::connect(format!("{}:{}", peer, port))?;
        tune_stream(&stream)?;
        let ring = io_uring::IoUring::new(64)?;
        Ok(Self { stream, ring })
    }

    pub fn listen(port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind(("0.0.0.0", port))?;
        let (stream, _) = listener.accept()?;
        tune_stream(&stream)?;
        let ring = io_uring::IoUring::new(64)?;
        Ok(Self { stream, ring })
    }

    fn submit_send(&mut self, buf: &[u8]) -> io::Result<()> {
        let fd = io_uring::types::Fd(self.stream.as_raw_fd());
        let mut sent = 0usize;
        while sent < buf.len() {
            let ptr = unsafe { buf.as_ptr().add(sent) };
            let len = (buf.len() - sent) as u32;
            let entry = io_uring::opcode::Send::new(fd, ptr, len)
                .build()
                .user_data(0x53454e44); // "SEND"
            unsafe {
                self.ring
                    .submission()
                    .push(&entry)
                    .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "io_uring sq full"))?;
            }
            self.ring.submit_and_wait(1)?;
            let cqe = self
                .ring
                .completion()
                .next()
                .ok_or_else(|| io::Error::new(io::ErrorKind::Other, "missing cqe"))?;
            let res = cqe.result();
            if res < 0 {
                return Err(io::Error::from_raw_os_error(-res));
            }
            if res == 0 {
                return Err(io::Error::new(io::ErrorKind::WriteZero, "send returned 0"));
            }
            sent += res as usize;
        }
        Ok(())
    }

    fn submit_recv_exact(&mut self, buf: &mut [u8]) -> io::Result<()> {
        let fd = io_uring::types::Fd(self.stream.as_raw_fd());
        let mut got = 0usize;
        while got < buf.len() {
            let ptr = unsafe { buf.as_mut_ptr().add(got) };
            let len = (buf.len() - got) as u32;
            let entry = io_uring::opcode::Recv::new(fd, ptr, len)
                .build()
                .user_data(0x52454356); // "RECV"
            unsafe {
                self.ring
                    .submission()
                    .push(&entry)
                    .map_err(|_| io::Error::new(io::ErrorKind::WouldBlock, "io_uring sq full"))?;
            }
            self.ring.submit_and_wait(1)?;
            let cqe = self
                .ring
                .completion()
                .next()
                .ok_or_else(|| io::Error::new(io::ErrorKind::Other, "missing cqe"))?;
            let res = cqe.result();
            if res < 0 {
                return Err(io::Error::from_raw_os_error(-res));
            }
            if res == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "recv returned 0"));
            }
            got += res as usize;
        }
        Ok(())
    }
}

#[cfg(all(target_os = "linux", feature = "transport-uring"))]
impl ZeroCopyTransport for UringTransport {
    fn send_frame(&mut self, buf: &[u8]) -> io::Result<()> {
        let len = (buf.len() as u32).to_le_bytes();
        self.submit_send(&len)?;
        self.submit_send(buf)
    }

    fn recv_frame(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut len_buf = [0u8; 4];
        self.submit_recv_exact(&mut len_buf)?;
        let len = u32::from_le_bytes(len_buf) as usize;
        if len > buf.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("frame too large: {} > {}", len, buf.len()),
            ));
        }
        self.submit_recv_exact(&mut buf[..len])?;
        Ok(len)
    }

    fn backend_name(&self) -> &'static str {
        "io_uring"
    }
}

pub enum TransportHandle {
    Tcp(TcpTransport),
    #[cfg(all(target_os = "linux", feature = "transport-uring"))]
    Uring(UringTransport),
}

impl TransportHandle {
    pub fn connect(config: &TransportConfig) -> io::Result<Self> {
        match config.backend {
            TransportBackend::StdTcp => Ok(Self::Tcp(TcpTransport::connect(&config.peer, config.port)?)),
            TransportBackend::IoUring => {
                #[cfg(all(target_os = "linux", feature = "transport-uring"))]
                {
                    match UringTransport::connect(&config.peer, config.port) {
                        Ok(t) => return Ok(Self::Uring(t)),
                        Err(e) => {
                            log::warn!("io_uring connect failed ({e}), falling back to std tcp");
                        }
                    }
                }
                Ok(Self::Tcp(TcpTransport::connect(&config.peer, config.port)?))
            }
        }
    }

    pub fn listen(config: &TransportConfig) -> io::Result<Self> {
        match config.backend {
            TransportBackend::StdTcp => Ok(Self::Tcp(TcpTransport::listen(config.port)?)),
            TransportBackend::IoUring => {
                #[cfg(all(target_os = "linux", feature = "transport-uring"))]
                {
                    match UringTransport::listen(config.port) {
                        Ok(t) => return Ok(Self::Uring(t)),
                        Err(e) => {
                            log::warn!("io_uring listen failed ({e}), falling back to std tcp");
                        }
                    }
                }
                Ok(Self::Tcp(TcpTransport::listen(config.port)?))
            }
        }
    }

    pub fn backend_name(&self) -> &'static str {
        match self {
            Self::Tcp(t) => t.backend_name(),
            #[cfg(all(target_os = "linux", feature = "transport-uring"))]
            Self::Uring(t) => t.backend_name(),
        }
    }
}

impl ZeroCopyTransport for TransportHandle {
    fn send_frame(&mut self, buf: &[u8]) -> io::Result<()> {
        match self {
            Self::Tcp(t) => t.send_frame(buf),
            #[cfg(all(target_os = "linux", feature = "transport-uring"))]
            Self::Uring(t) => t.send_frame(buf),
        }
    }

    fn recv_frame(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(t) => t.recv_frame(buf),
            #[cfg(all(target_os = "linux", feature = "transport-uring"))]
            Self::Uring(t) => t.recv_frame(buf),
        }
    }

    fn backend_name(&self) -> &'static str {
        TransportHandle::backend_name(self)
    }
}
