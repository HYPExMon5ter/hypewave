//! Fixed-size, versioned datagrams. The 128-bit sender salt derives a
//! fresh key for every invitation use. Counters are never accepted twice.
//! Message type is part of the nonce, separating replies from requests.
use super::*;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ring::{
    aead, hkdf,
    rand::{SecureRandom, SystemRandom},
};

pub(super) const HELLO: u8 = 1;
pub(super) const AUDIO: u8 = 2;
pub(super) const ACK: u8 = 3;
const MAGIC: &[u8; 4] = b"HWP1";
const HEADER: usize = 4 + 16 + 1 + 8;
const TAG: usize = 16;
const DATA: usize = FRAMES * 2 * 2;
pub(super) const SIZE: usize = HEADER + TAG + DATA;
const ERROR: &str = "Cannot prepare an encrypted audio packet.";
const INVALID: &str = "Paste a current HYPEWave invitation from the receiving computer.";

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "Randomness unavailable. Try again.")?;
    Ok(bytes)
}

pub fn private(address: Ipv4Addr) -> bool {
    address.is_private() || address.is_loopback()
}

// Deliberately no Debug or Serialize. An invitation is a temporary private
// pairing secret and never part of the workspace, diagnostics or agent API.
pub struct Invitation {
    pub address: SocketAddrV4,
    secret: [u8; 32],
}

impl Invitation {
    pub(super) fn generate(address: SocketAddrV4) -> Result<Self, String> {
        Ok(Self {
            address,
            secret: random()?,
        })
    }

    pub fn text(&self) -> String {
        format!(
            "hypewave1:{}:{}",
            self.address,
            URL_SAFE_NO_PAD.encode(self.secret)
        )
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.len() > 100 {
            return Err(INVALID.into());
        }
        let (addr, token) = text
            .strip_prefix("hypewave1:")
            .and_then(|s| s.rsplit_once(':'))
            .ok_or(INVALID)?;
        let address: SocketAddrV4 = addr.parse().map_err(|_| INVALID)?;
        if !private(*address.ip()) || address.port() < 1024 {
            return Err("Use a private IPv4 network address and a non-system port.".into());
        }
        let secret = URL_SAFE_NO_PAD
            .decode(token)
            .map_err(|_| INVALID)?
            .try_into()
            .map_err(|_| INVALID)?;
        Ok(Self { address, secret })
    }
}

pub(super) struct Cipher {
    salt: [u8; 16],
    key: aead::LessSafeKey,
}

impl Cipher {
    pub(super) fn sender(invite: &Invitation) -> Result<Self, String> {
        Self::new(invite, random()?)
    }

    pub(super) fn receiver(invite: &Invitation, packet: &[u8]) -> Option<Self> {
        if packet.len() != HEADER + TAG || &packet[..4] != MAGIC || packet[20] != HELLO {
            return None;
        }
        Self::new(invite, packet[4..20].try_into().ok()?).ok()
    }

    fn new(invite: &Invitation, salt: [u8; 16]) -> Result<Self, String> {
        let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, &salt).extract(&invite.secret);
        let address = invite.address.to_string();
        let info: &[&[u8]] = &[b"HYPEWave LAN v1", address.as_bytes()];
        let derived = prk
            .expand(info, &aead::CHACHA20_POLY1305)
            .map_err(|_| ERROR)?;
        Ok(Self {
            salt,
            key: aead::LessSafeKey::new(derived.into()),
        })
    }

    fn nonce(kind: u8, seq: u64) -> aead::Nonce {
        let mut bytes = [0; 12];
        bytes[0] = kind;
        bytes[4..].copy_from_slice(&seq.to_be_bytes());
        aead::Nonce::assume_unique_for_key(bytes)
    }

    // A single sender uses strictly increasing sequence numbers, and the
    // receiver only acknowledges a validated, increasing number once.
    pub(super) fn seal<'a>(
        &self,
        seq: u64,
        kind: u8,
        samples: Option<&Block>,
        out: &'a mut [u8; SIZE],
    ) -> Result<&'a [u8], String> {
        let (header, body) = out.split_at_mut(HEADER);
        header[..4].copy_from_slice(MAGIC);
        header[4..20].copy_from_slice(&self.salt);
        header[20] = kind;
        header[21..].copy_from_slice(&seq.to_be_bytes());
        let n = if let Some(block) = samples {
            for (raw, &v) in body[..DATA]
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(block.iter().flatten())
            {
                let finite = if v.is_finite() { v } else { 0. };
                let pcm = (finite.clamp(-1., 1.) * 32767.).round() as i16;
                raw.copy_from_slice(&pcm.to_le_bytes())
            }
            DATA
        } else {
            0
        };
        let tag = self
            .key
            .seal_in_place_separate_tag(
                Self::nonce(kind, seq),
                aead::Aad::from(&*header),
                &mut body[..n],
            )
            .map_err(|_| ERROR)?;
        body[n..n + TAG].copy_from_slice(tag.as_ref());
        Ok(&out[..HEADER + n + TAG])
    }

    pub(super) fn open<'a>(&self, packet: &'a mut [u8], last: u64) -> Option<(u8, u64, &'a [u8])> {
        if packet.len() < HEADER + TAG || &packet[..4] != MAGIC || packet[4..20] != self.salt {
            return None;
        }
        let (header, body) = packet.split_at_mut(HEADER);
        let kind = header[20];
        let seq = u64::from_be_bytes(header[21..].try_into().ok()?);
        let size = match kind {
            AUDIO => DATA,
            ACK | HELLO => 0,
            _ => return None,
        };
        if seq <= last || body.len() != size + TAG {
            return None;
        }
        let data = self
            .key
            .open_in_place(Self::nonce(kind, seq), aead::Aad::from(&*header), body)
            .ok()?;
        Some((kind, seq, data))
    }
}

pub(super) fn decode(bytes: &[u8]) -> impl ExactSizeIterator<Item = Frame> + '_ {
    bytes.as_chunks::<4>().0.iter().map(|raw| {
        [
            i16::from_le_bytes([raw[0], raw[1]]) as f32 / 32768.,
            i16::from_le_bytes([raw[2], raw[3]]) as f32 / 32768.,
        ]
    })
}
