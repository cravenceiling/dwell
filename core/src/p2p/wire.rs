use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use serde::{Serialize, de::DeserializeOwned};

use crate::DwellError;

const CHUNK: usize = 60 * 1024;
pub(super) const MAX_FRAME: usize = 8 * 1024 * 1024;
const PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_SHA256";

type Result<T> = std::result::Result<T, DwellError>;

#[derive(Clone, Copy)]
pub(super) enum Role {
    Initiator,
    Responder,
}

struct TimedStream {
    stream: TcpStream,
    deadline: Option<Instant>,
}

impl TimedStream {
    fn timeout(&self) -> std::io::Result<Duration> {
        self.deadline.map_or(Ok(Duration::from_secs(30)), |end| {
            end.checked_duration_since(Instant::now())
                .filter(|left| !left.is_zero())
                .ok_or_else(|| {
                    std::io::Error::new(std::io::ErrorKind::TimedOut, "peer handshake timed out")
                })
        })
    }
}

impl Read for TimedStream {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        self.stream.set_read_timeout(Some(self.timeout()?))?;
        self.stream.read(bytes)
    }
}

impl Write for TimedStream {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.stream.set_write_timeout(Some(self.timeout()?))?;
        self.stream.write(bytes)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.stream.flush()
    }
}

pub(super) struct Wire {
    io: TimedStream,
    noise: snow::TransportState,
}

impl Wire {
    pub fn handshake(stream: TcpStream, psk: &[u8; 32], role: Role) -> Result<Self> {
        let mut io = TimedStream {
            stream,
            deadline: Some(Instant::now() + Duration::from_secs(5)),
        };
        let builder = snow::Builder::new(PATTERN.parse().expect("valid Noise pattern"))
            .psk(0, psk)
            .map_err(|_| DwellError::PeerRefused)?;
        let mut noise = match role {
            Role::Initiator => builder.build_initiator(),
            Role::Responder => builder.build_responder(),
        }
        .map_err(|_| DwellError::PeerRefused)?;
        let mut buf = [0; 1024];
        let mut payload = [0; 1024];
        let mut send = |noise: &mut snow::HandshakeState, io: &mut TimedStream| -> Result<()> {
            let size = noise
                .write_message(&[], &mut buf)
                .map_err(|_| DwellError::PeerRefused)?;
            io.write_all(&(size as u16).to_be_bytes())
                .map_err(|_| DwellError::PeerRefused)?;
            io.write_all(&buf[..size])
                .map_err(|_| DwellError::PeerRefused)
        };
        let mut receive = |noise: &mut snow::HandshakeState, io: &mut TimedStream| -> Result<()> {
            let mut header = [0; 2];
            io.read_exact(&mut header)
                .map_err(|_| DwellError::PeerRefused)?;
            let size = u16::from_be_bytes(header) as usize;
            if size > 1024 {
                return Err(DwellError::PeerRefused);
            }
            let mut incoming = [0; 1024];
            io.read_exact(&mut incoming[..size])
                .map_err(|_| DwellError::PeerRefused)?;
            noise
                .read_message(&incoming[..size], &mut payload)
                .map_err(|_| DwellError::PeerRefused)?;
            Ok(())
        };
        match role {
            Role::Initiator => {
                send(&mut noise, &mut io)?;
                receive(&mut noise, &mut io)?;
            }
            Role::Responder => {
                receive(&mut noise, &mut io)?;
                send(&mut noise, &mut io)?;
            }
        }
        io.deadline = None;
        Ok(Self {
            io,
            noise: noise
                .into_transport_mode()
                .map_err(|_| DwellError::PeerRefused)?,
        })
    }

    pub fn send(&mut self, value: &impl Serialize) -> Result<()> {
        let bytes = serde_json::to_vec(value).map_err(network)?;
        if bytes.is_empty() || bytes.len() > MAX_FRAME {
            return Err(network("peer frame too large"));
        }
        self.io
            .write_all(&(bytes.len() as u32).to_be_bytes())
            .map_err(network)?;
        let mut encrypted = [0; CHUNK + 16];
        for chunk in bytes.chunks(CHUNK) {
            let size = self
                .noise
                .write_message(chunk, &mut encrypted)
                .map_err(network)?;
            self.io.write_all(&encrypted[..size]).map_err(network)?;
        }
        Ok(())
    }

    pub fn receive<T: DeserializeOwned>(&mut self) -> Result<T> {
        let mut header = [0; 4];
        self.io.read_exact(&mut header).map_err(network)?;
        let size = u32::from_be_bytes(header) as usize;
        if size == 0 || size > MAX_FRAME {
            return Err(network("invalid peer frame length"));
        }
        let mut bytes = Vec::with_capacity(size);
        let mut encrypted = [0; CHUNK + 16];
        let mut plaintext = [0; CHUNK];
        while bytes.len() < size {
            let take = (size - bytes.len()).min(CHUNK);
            self.io
                .read_exact(&mut encrypted[..take + 16])
                .map_err(network)?;
            let received = self
                .noise
                .read_message(&encrypted[..take + 16], &mut plaintext)
                .map_err(network)?;
            if received != take {
                return Err(network("invalid peer chunk length"));
            }
            bytes.extend_from_slice(&plaintext[..received]);
        }
        serde_json::from_slice(&bytes).map_err(network)
    }

    #[cfg(test)]
    pub fn send_header(&mut self, size: u32) {
        self.io.write_all(&size.to_be_bytes()).unwrap();
    }
}

pub(super) fn network(error: impl std::fmt::Display) -> DwellError {
    DwellError::Network(error.to_string())
}
