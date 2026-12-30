//! A phone's connection, plain or through TLS (rustls). With
//! [`super::certificate`] the only place that knows of rustls: its next
//! version changes its interface.
//!
//! TLS 1.3 alone: every browser that runs the page's script has it.

use std::io::{self, ErrorKind, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

use rustls::{ServerConfig, ServerConnection};

use crate::control::http::Timed;

/// The first byte of a TLS connection: the type of its handshake record.
/// No HTTP request begins with it.
pub(super) const HANDSHAKE: u8 = 0x16;

/// What a server without TLS says to one, so that the browser gives up at
/// once: an alert record, fatal, `handshake_failure` (RFC 8446, 6).
pub(super) const NO_TLS: [u8; 7] = [21, 3, 3, 0, 2, 2, 40];

/// How many times [`Wire::gone`] reads what the phone sent: a phone that
/// goes says it in one record.
const RECORDS: usize = 16;

pub(super) struct Wire {
    tcp: Timed,
    tls: Option<Box<ServerConnection>>,
    /// A write failed: the phone reads no more, and a goodbye would wait for
    /// it once again.
    stuck: bool,
}

impl Wire {
    pub fn plain(tcp: Timed) -> Self {
        Self {
            tcp,
            tls: None,
            stuck: false,
        }
    }

    /// Shakes hands within the time the request has; `None` when that
    /// fails (the browser has heard why).
    pub fn secure(mut tcp: Timed, config: &Arc<ServerConfig>) -> Option<Self> {
        let mut tls = Box::new(ServerConnection::new(Arc::clone(config)).ok()?);
        while tls.is_handshaking() {
            tls.complete_io(&mut tcp).ok()?;
        }
        Some(Self {
            tcp,
            tls: Some(tls),
            stuck: false,
        })
    }

    /// Whether the phone closed its connection, without waiting. (A browser
    /// that only ends its sending half does not exist; it would hear
    /// nothing.)
    pub fn gone(&mut self) -> bool {
        let tcp = self.tcp.tcp();
        if tcp.set_nonblocking(true).is_err() {
            return true;
        }
        let gone = match &mut self.tls {
            None => match tcp.peek(&mut [0]) {
                Ok(count) => count == 0,
                Err(error) => error.kind() != ErrorKind::WouldBlock,
            },
            Some(tls) => said_goodbye(tls, tcp),
        };
        // Blocking again, or the answer could not be written.
        tcp.set_nonblocking(false).is_err() || gone
    }

    /// Ends the connection. After an early answer, what the phone still
    /// sends is read for a while ([`crate::control::linger`]).
    pub fn close(mut self, linger: Option<Duration>) {
        if let Some(tls) = &mut self.tls
            && !self.stuck
        {
            tls.send_close_notify();
            while tls.wants_write() && tls.write_tls(&mut self.tcp).is_ok() {}
        }
        if let Some(wait) = linger {
            crate::control::linger(self.tcp.tcp(), wait);
        }
    }
}

/// Through TLS the end may come as a record first, so that bytes there say
/// nothing: they are read.
fn said_goodbye(tls: &mut ServerConnection, tcp: &mut TcpStream) -> bool {
    for _ in 0..RECORDS {
        match tls.read_tls(tcp) {
            Ok(0) => return true,
            Ok(_) => match tls.process_new_packets() {
                Ok(state) if !state.peer_has_closed() => {}
                _ => return true,
            },
            Err(error) => return error.kind() != ErrorKind::WouldBlock,
        }
    }
    // It sends without end what no browser does.
    true
}

impl Read for Wire {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        match &mut self.tls {
            None => self.tcp.read(bytes),
            Some(tls) => rustls::Stream::new(tls.as_mut(), &mut self.tcp).read(bytes),
        }
    }
}

impl Write for Wire {
    /// Not through [`rustls::Stream`]: that takes the bytes as written when
    /// the phone does not, and waits for each limit of a write again.
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let Some(tls) = &mut self.tls else {
            return self.tcp.write(bytes);
        };
        let taken = tls.writer().write(bytes)?;
        while tls.wants_write() {
            match tls.write_tls(&mut self.tcp) {
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Ok(0) => {
                    self.stuck = true;
                    return Err(ErrorKind::WriteZero.into());
                }
                Ok(_) => {}
                Err(error) => {
                    self.stuck = true;
                    return Err(error);
                }
            }
        }
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.tcp.flush()
    }
}
