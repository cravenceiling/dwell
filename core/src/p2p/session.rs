use std::net::TcpStream;

use serde::{Deserialize, Serialize};

use super::{
    Permit,
    wire::{Role, Wire, network},
};
use crate::{
    DwellError, Inner,
    store::{Vector, meta},
    sync::{Batch, Envelope, Keys, WireDevice, WireFilters},
};

#[derive(Serialize, Deserialize)]
struct Hello {
    proto: u8,
    device: WireDevice,
    vector: Vector,
    filters: WireFilters,
}

#[derive(Serialize, Deserialize)]
enum Message {
    Hello(Hello),
    Batch(Envelope),
    Done,
    Ack,
}

#[derive(Default)]
pub(super) struct Outcome {
    pub device_id: String,
    pub pushed: u64,
    pub pulled: u64,
}

type Result<T> = std::result::Result<T, DwellError>;

struct Session<'a> {
    inner: &'a Inner,
    keys: Keys,
    generation: i64,
    wire: Wire,
}

impl Session<'_> {
    fn hello(&self) -> Result<Hello> {
        self.inner.store().snapshot(|store| {
            if store.meta_i64(meta::SYNC_GENERATION)? != self.generation {
                return Err(network("sync config changed"));
            }
            let device = crate::own_device(store);
            Ok(Hello {
                proto: 1,
                device: WireDevice {
                    id: device.id,
                    name: device.name,
                    platform: device.platform,
                },
                vector: store.vector(&self.keys.space_id)?,
                filters: store.site_filters()?,
            })
        })
    }

    fn receive_hello(&mut self) -> Result<Hello> {
        let Message::Hello(hello) = self.wire.receive()? else {
            return Err(network("expected peer Hello"));
        };
        if hello.proto != 1 {
            return Err(network("unsupported peer protocol"));
        }
        if hello.device.id == self.inner.store().device_id {
            return Err(network("peer is this device"));
        }
        let batch = Batch {
            device: hello.device.clone(),
            spans: vec![],
            filters: Some(hello.filters.clone()),
        };
        let Some(adopted) = self
            .inner
            .store()
            .merge_remote(self.generation, &batch, None)?
        else {
            return Err(network("sync config changed"));
        };
        if adopted {
            self.inner.finish_scrub();
        }
        Ok(hello)
    }

    fn send_delta(&mut self, mut vector: Vector) -> Result<u64> {
        let mut sent = 0;
        loop {
            let batch = self.inner.store().snapshot(|store| {
                if store.meta_i64(meta::SYNC_GENERATION)? != self.generation {
                    return Err(network("sync config changed"));
                }
                store.next_batch(&self.keys.space_id, &vector)
            })?;
            let Some(batch) = batch else {
                break;
            };
            let rev = batch.spans.last().expect("delta is nonempty").rev;
            vector.insert(batch.device.id.clone(), rev);
            sent += batch.spans.len() as u64;
            self.wire
                .send(&Message::Batch(self.keys.seal(&batch.device.id, &batch)))?;
        }
        self.wire.send(&Message::Done)?;
        Ok(sent)
    }

    fn receive_delta(&mut self) -> Result<u64> {
        let mut received = 0;
        loop {
            match self.wire.receive()? {
                Message::Batch(envelope) => {
                    let batch = self.keys.open(&envelope)?;
                    let own = batch.device.id == self.inner.store().device_id;
                    let Some(adopted) =
                        self.inner
                            .store()
                            .merge_remote(self.generation, &batch, None)?
                    else {
                        return Err(network("sync config changed"));
                    };
                    if adopted {
                        self.inner.finish_scrub();
                    }
                    if !own {
                        received += batch.spans.len() as u64;
                    }
                }
                Message::Done => return Ok(received),
                _ => return Err(network("expected peer batch or Done")),
            }
        }
    }
}

pub(super) fn exchange(
    inner: &Inner,
    stream: TcpStream,
    role: Role,
    expected_generation: i64,
    permit: &mut Permit,
) -> Result<Outcome> {
    let address = stream.peer_addr().map_err(network)?;
    let (config, generation) = inner.store().sync_config()?;
    if generation != expected_generation {
        return Err(network("sync config changed"));
    }
    let (_, code) = config.ok_or(DwellError::SyncNotConfigured)?;
    let keys = Keys::derive(&code)?;
    let wire = Wire::handshake(stream, &Keys::peer_key(&code, b"p2p-psk")?, role)?;
    permit.authenticated();
    let mut session = Session {
        inner,
        keys,
        generation,
        wire,
    };
    let (hello, pushed, pulled) = match role {
        Role::Initiator => {
            session.wire.send(&Message::Hello(session.hello()?))?;
            let hello = session.receive_hello()?;
            inner
                .store()
                .note_peer(generation, &hello.device, &address.to_string(), false)?;
            let pulled = session.receive_delta()?;
            let pushed = session.send_delta(hello.vector.clone())?;
            if !matches!(session.wire.receive()?, Message::Ack) {
                return Err(network("expected peer Ack"));
            }
            (hello, pushed, pulled)
        }
        Role::Responder => {
            let hello = session.receive_hello()?;
            inner
                .store()
                .note_peer(generation, &hello.device, "", false)?;
            session.wire.send(&Message::Hello(session.hello()?))?;
            let pushed = session.send_delta(hello.vector.clone())?;
            let pulled = session.receive_delta()?;
            session.wire.send(&Message::Ack)?;
            (hello, pushed, pulled)
        }
    };
    // Only the initiator knows a listening address; the responder sees an ephemeral source port.
    if matches!(role, Role::Initiator) {
        inner
            .store()
            .note_peer(generation, &hello.device, &address.to_string(), true)?;
    } else {
        inner
            .store()
            .mark_peer_synced(generation, &hello.device.id)?;
    }
    Ok(Outcome {
        device_id: hello.device.id,
        pushed,
        pulled,
    })
}
