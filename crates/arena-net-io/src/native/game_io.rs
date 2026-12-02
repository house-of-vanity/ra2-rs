use super::{GAME_MTU, IrohIo};
use crate::{ip::SocketIo, udp::UdpIo};
use arena_net::{
    Error, PeerId, Result,
    transport::{Datagram, DatagramIo, MTU},
};
use iroh::EndpointId;
use std::{io, net::SocketAddr};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Address {
    Lan(SocketAddr),
    Iroh(EndpointId),
}

/// Both routes feed the same admission table, player slots and game node.
pub(super) struct GameIo {
    pub lan: Option<UdpIo>,
    pub iroh: IrohIo,
}
impl GameIo {
    fn lan(&self) -> &UdpIo {
        self.lan
            .as_ref()
            .expect("LAN address originated from this socket")
    }
}
impl SocketIo for GameIo {
    type Address = Address;
    fn mtu(&self, address: Address) -> usize {
        match address {
            Address::Lan(_) => MTU,
            Address::Iroh(_) => GAME_MTU,
        }
    }
    fn raw_send(&self, address: Address, bytes: &[u8]) -> io::Result<usize> {
        match address {
            Address::Lan(ip) => self.lan().raw_send(ip, bytes),
            Address::Iroh(id) => self.iroh.raw_send(id, bytes),
        }
    }
    fn take_unadmitted(&mut self) -> Vec<(Address, Vec<u8>)> {
        let mut packets: Vec<_> = self
            .iroh
            .take_unadmitted()
            .into_iter()
            .map(|(id, b)| (Address::Iroh(id), b))
            .collect();
        if let Some(lan) = &mut self.lan {
            packets.extend(
                lan.take_unadmitted()
                    .into_iter()
                    .map(|(ip, b)| (Address::Lan(ip), b)),
            );
        }
        packets
    }
    fn set_local(&mut self, peer: PeerId) {
        self.iroh.set_local(peer);
        if let Some(lan) = &mut self.lan {
            lan.set_local(peer);
        }
    }
    fn add_route(&mut self, peer: PeerId, address: Address) -> Result<()> {
        if self.route(peer).is_some() {
            return Err(Error::Conflict);
        }
        match address {
            Address::Lan(ip) => self.lan.as_mut().ok_or(Error::Phase)?.add_route(peer, ip),
            Address::Iroh(id) => self.iroh.add_route(peer, id),
        }
    }
    fn remove_route(&mut self, peer: PeerId) {
        if let Some(lan) = &mut self.lan {
            lan.remove_route(peer);
        }
        self.iroh.remove_route(peer);
    }
    fn route(&self, peer: PeerId) -> Option<Address> {
        self.iroh
            .route(peer)
            .map(Address::Iroh)
            .or_else(|| self.lan.as_ref()?.route(peer).map(Address::Lan))
    }
}
impl DatagramIo for GameIo {
    fn send(&mut self, now: u64, packet: Datagram) -> Result<()> {
        if let Some(lan) = &mut self.lan
            && lan.route(packet.to).is_some()
        {
            return lan.send(now, packet);
        }
        self.iroh.send(now, packet)
    }
    fn receive(&mut self, now: u64, peer: PeerId) -> Vec<Datagram> {
        let mut packets = self.iroh.receive(now, peer);
        if let Some(lan) = &mut self.lan {
            packets.extend(lan.receive(now, peer));
        }
        packets
    }
}
