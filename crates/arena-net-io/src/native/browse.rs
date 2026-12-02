//! Read-only discovery of previously admitted hosts on their authenticated endpoint.
use super::{Endpoint, EndpointId, Quic, RoomCode, Runtime, presets, timeout};
use crate::udp::Advertisement;
use std::{sync::mpsc, time::Duration};
use tokio::sync::watch;

pub(super) const ALPN: &[u8] = b"ra2-rs/lobby/1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contact {
    pub id: EndpointId,
    pub code: RoomCode,
}
pub(super) struct Listing {
    pub code: RoomCode,
    pub ad: Option<Advertisement>,
}

pub(super) async fn send_code(link: &Quic, code: RoomCode) -> Result<(), String> {
    let mut stream = link.open_uni().await.map_err(|e| e.to_string())?;
    stream
        .write_all(code.to_string().as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    stream.finish().map_err(|e| e.to_string())
}
pub(super) async fn read_code(link: &Quic) -> Result<RoomCode, String> {
    let mut stream = link.accept_uni().await.map_err(|e| e.to_string())?;
    let bytes = stream.read_to_end(9).await.map_err(|e| e.to_string())?;
    std::str::from_utf8(&bytes)
        .map_err(|e| e.to_string())?
        .parse()
        .map_err(String::from)
}

pub(super) async fn answer(link: Quic, live: watch::Receiver<Listing>) -> Option<()> {
    let (mut output, mut input) = link.accept_bi().await.ok()?;
    let request = input.read_to_end(9).await.ok()?;
    let bytes = {
        let listing = live.borrow();
        if request != listing.code.to_string().as_bytes() {
            return None;
        }
        listing.ad.as_ref()?.encode().ok()?
    };
    output.write_all(&bytes).await.ok()?;
    output.finish().ok()?;
    output.stopped().await.ok()?;
    Some(())
}

pub(super) async fn probe(endpoint: Endpoint, contact: Contact) -> Option<Advertisement> {
    let link = endpoint.connect(contact.id, ALPN).await.ok()?;
    let (mut output, mut input) = link.open_bi().await.ok()?;
    output
        .write_all(contact.code.to_string().as_bytes())
        .await
        .ok()?;
    output.finish().ok()?;
    let bytes = input.read_to_end(256).await.ok()?;
    Advertisement::decode(&bytes, 0).ok()
}

/// A refresh owns its endpoint and pending probes. Dropping it cancels all remaining work.
pub struct ContactSearch {
    runtime: Option<Runtime>,
    pub results: mpsc::Receiver<(Contact, Advertisement)>,
}
impl ContactSearch {
    pub fn start(contacts: Vec<Contact>) -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("ra2-lobby-search")
            .build()?;
        let (tx, results) = mpsc::channel();
        runtime.spawn(async move {
            let Ok(endpoint) = Endpoint::builder(presets::N0).bind().await else {
                return;
            };
            let mut queue = contacts.into_iter();
            let mut probes = tokio::task::JoinSet::new();
            loop {
                while probes.len() < 12 {
                    let Some(contact) = queue.next() else { break };
                    let endpoint = endpoint.clone();
                    probes.spawn(async move {
                        let ad = timeout(Duration::from_secs(10), probe(endpoint, contact))
                            .await
                            .ok()??;
                        Some((contact, ad))
                    });
                }
                match probes.join_next().await {
                    None => break,
                    Some(Ok(Some(found))) => {
                        if tx.send(found).is_err() {
                            break;
                        }
                    }
                    _ => {}
                }
            }
        });
        Ok(Self {
            runtime: Some(runtime),
            results,
        })
    }
}
impl Drop for ContactSearch {
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown_background();
        }
    }
}
