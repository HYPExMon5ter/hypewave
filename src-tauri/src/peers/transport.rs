//! One UDP worker per direction, opened only by an explicit user action.
use super::*;
use crate::audio::Feed;
use rtrb::Consumer;
use std::{
    io,
    net::{SocketAddr, UdpSocket},
    time::{Duration, Instant},
};
use wire::{Cipher, ACK, AUDIO, HELLO, SIZE};

const TIMEOUT: Duration = Duration::from_secs(3);
const KEEPALIVE: Duration = Duration::from_millis(250);

fn failure(e: io::Error) -> String {
    format!("Network audio stopped. {e}")
}

/// One datagram, if any arrived. A socket error here is momentary, such as an
/// unreachable reply or an adapter waking up, and counts as a lost datagram.
/// The callers' time limits decide when the other side is really gone.
fn packet(socket: &UdpSocket, data: &mut [u8]) -> Option<(usize, SocketAddrV4)> {
    match socket.recv_from(data) {
        Ok((n, SocketAddr::V4(src))) if wire::private(*src.ip()) => Some((n, src)),
        Ok(_) => None,
        Err(e) => {
            if !matches!(
                e.kind(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) {
                // Never spin on an error that returns immediately.
                thread::sleep(Duration::from_millis(2));
            }
            None
        }
    }
}

pub(super) fn destination(local: Ipv4Addr) -> Result<(UdpSocket, Invitation), String> {
    if !wire::private(local) {
        return Err("Choose your computer’s private LAN IPv4 address.".into());
    }
    let socket =
        UdpSocket::bind((local, 0)).map_err(|e| format!("Cannot listen on this adapter. {e}"))?;
    socket
        .set_read_timeout(Some(Duration::from_millis(60)))
        .map_err(failure)?;
    socket
        .set_write_timeout(Some(Duration::from_millis(60)))
        .map_err(failure)?;
    let SocketAddr::V4(endpoint) = socket.local_addr().map_err(failure)? else {
        return Err("A LAN IPv4 adapter is required.".into());
    };
    let invite = Invitation::generate(endpoint)?;
    Ok((socket, invite))
}

pub(super) fn receive(
    signal: &Signals,
    socket: UdpSocket,
    invitation: Invitation,
    mut feed: Feed,
) -> Result<(), String> {
    let mut data = [0u8; 65536];
    let mut out = [0; SIZE];
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut last = 0;
    let (peer, cipher) = loop {
        if signal.stopped() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("Invitation expired. Create a new one.".into());
        }
        let Some((n, address)) = packet(&socket, &mut data) else {
            continue;
        };
        let Some(cipher) = Cipher::receiver(&invitation, &data[..n]) else {
            continue;
        };
        let Some((HELLO, seq, _)) = cipher.open(&mut data[..n], last) else {
            continue;
        };
        if signal.stopped() || Instant::now() >= deadline {
            return Err("Invitation closed before pairing.".into());
        }
        last = seq;
        // The sender repeats its greeting until a reply arrives.
        let _ = socket.send_to(cipher.seal(seq, ACK, None, &mut out)?, address);
        break (address, cipher);
    };
    signal.set(Phase::Paired(peer));
    let mut seen = Instant::now();
    let mut ack = seen;
    let mut flowing = false;
    while !signal.stopped() {
        if seen.elapsed() > TIMEOUT {
            return Err("Sender stopped responding. Create a new invitation.".into());
        }
        let Some((n, address)) = packet(&socket, &mut data) else {
            continue;
        };
        if signal.stopped() {
            break;
        }
        if peer != address {
            continue;
        }
        let Some((kind, seq, pcm)) = cipher.open(&mut data[..n], last) else {
            continue;
        };
        if kind == ACK || (flowing && kind != AUDIO) {
            continue;
        }
        seen = Instant::now();
        if kind == AUDIO {
            if !flowing {
                signal.connected.store(true, Ordering::Release);
                signal.set(Phase::Streaming(peer));
                flowing = true;
            }
            let skipped = seq - last - 1;
            signal.skipped.fetch_add(skipped, Ordering::Relaxed);
            // Compensate short gaps. Do not replay a long backlog after a pause.
            for _ in 0..skipped.min(3) {
                feed.write(SILENCE.into_iter())
            }
            feed.write(wire::decode(pcm));
            signal.packets.fetch_add(1, Ordering::Relaxed);
        }
        last = seq;
        if kind == HELLO || ack.elapsed() >= KEEPALIVE {
            let _ = socket.send_to(cipher.seal(seq, ACK, None, &mut out)?, peer);
            ack = seen;
        }
    }
    Ok(())
}

pub(super) fn send(
    signal: &Signals,
    invitation: Invitation,
    mut samples: Consumer<Block>,
) -> Result<(), String> {
    let endpoint = invitation.address;
    let local = if endpoint.ip().is_loopback() {
        Ipv4Addr::LOCALHOST
    } else {
        Ipv4Addr::UNSPECIFIED
    };
    let socket = UdpSocket::bind((local, 0)).map_err(failure)?;
    socket.connect(endpoint).map_err(failure)?;
    socket.set_nonblocking(true).map_err(failure)?;
    let cipher = Cipher::sender(&invitation)?;
    let mut data = [0; 65536];
    let mut out = [0; SIZE];
    let mut seq = 0u64;
    let mut ack = 0;
    let mut since = Instant::now();
    let mut hello = since;
    let mut next_read = since;
    while !signal.stopped() {
        if Instant::now() >= next_read {
            // Bound processing even if flooded with malformed traffic.
            for _ in 0..8 {
                let Some((n, peer)) = packet(&socket, &mut data) else {
                    break;
                };
                if peer != endpoint {
                    continue;
                }
                let Some((ACK, reply, _)) = cipher.open(&mut data[..n], ack) else {
                    continue;
                };
                if reply > seq {
                    continue;
                }
                if ack == 0 {
                    signal.set(Phase::Paired(peer));
                    signal.connected.store(true, Ordering::Release);
                } else if signal.packets.load(Ordering::Relaxed) > 0 {
                    signal.set(Phase::Streaming(peer));
                }
                ack = reply;
                since = Instant::now();
            }
            next_read = Instant::now() + Duration::from_millis(10);
        }
        if since.elapsed() > TIMEOUT {
            return Err(
                "Receiver unavailable. Check the LAN address and get a fresh invitation.".into(),
            );
        }
        let mut audio = None;
        // Every dropped block keeps its number, so the receiver can fill the gap.
        let mut number = 1;
        if ack == 0 {
            if Instant::now() >= hello {
                hello = Instant::now() + KEEPALIVE;
            } else {
                thread::sleep(Duration::from_millis(5));
                continue;
            }
        } else {
            while samples.slots() > 2 {
                let _ = samples.pop();
                number += 1;
                signal.skipped.fetch_add(1, Ordering::Relaxed);
            }
            match samples.pop() {
                Ok(block) => {
                    // Mute can change while blocks are queued. Suppress
                    // those waiting for the worker as well as new captures.
                    audio = Some(
                        if signal.muted.load(Ordering::Acquire)
                            || signal.feedback.load(Ordering::Acquire)
                        {
                            SILENCE
                        } else {
                            block
                        },
                    );
                }
                Err(_) => {
                    // The mixer unparks this thread with every block. The
                    // timeout only bounds acknowledgement and stop checks.
                    thread::park_timeout(Duration::from_millis(10));
                    continue;
                }
            }
        }
        seq = seq
            .checked_add(number)
            .ok_or("Pair again to continue sending.")?;
        let kind = if audio.is_some() { AUDIO } else { HELLO };
        let bytes = cipher.seal(seq, kind, audio.as_ref(), &mut out)?;
        if signal.stopped() {
            break;
        }
        match socket.send(bytes) {
            Ok(_) if kind == AUDIO => {
                signal.packets.fetch_add(1, Ordering::Relaxed);
            }
            Ok(_) => (),
            // A busy queue or a momentary network error loses this datagram
            // only. Missing replies end the link above.
            Err(_) => {
                signal.skipped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
    Ok(())
}
