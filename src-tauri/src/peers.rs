//! One opt-in LAN route in each direction per audio session.
//! Frame transfer is bounded. No socket, serialization, crypto, thread
//! creation or blocking lock ever runs on the real-time path.
use crate::{
    audio::{self, Health, Reader},
    dsp::{Block, Frame, Levels, FRAMES, RATE, SILENCE},
};
use rtrb::{Producer, RingBuffer};
use std::{
    net::{Ipv4Addr, SocketAddrV4},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
};
mod transport;
mod wire;
pub use wire::Invitation;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Buffer {
    Fast,
    #[default]
    Balanced,
    Stable,
}

impl Buffer {
    fn extra_blocks(self) -> usize {
        match self {
            Self::Fast => 0,
            Self::Balanced => 2,
            Self::Stable => 5,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Waiting(SocketAddrV4),
    Connecting(SocketAddrV4),
    Paired(SocketAddrV4),
    Streaming(SocketAddrV4),
    Ended(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub phase: Phase,
    pub packets: u64,
    pub skipped: u64,
    pub underruns: u64,
    pub muted: bool,
    pub feedback: bool,
}

struct Signals {
    mixer_stopped: Arc<AtomicBool>,
    generation: Arc<AtomicUsize>,
    original: usize,
    cancel: AtomicBool,
    connected: AtomicBool,
    muted: AtomicBool,
    feedback: AtomicBool,
    phase: Mutex<Phase>,
    packets: AtomicU64,
    skipped: AtomicU64,
    health: Health,
}

impl Signals {
    fn stopped(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
            || self.mixer_stopped.load(Ordering::Acquire)
            || self.original != self.generation.load(Ordering::Acquire)
    }
    fn active(&self) -> bool {
        self.connected.load(Ordering::Acquire) && !self.stopped()
    }
    fn set(&self, phase: Phase) {
        *self.phase.lock().unwrap_or_else(|e| e.into_inner()) = phase;
    }
}

struct Receive {
    channel: usize,
    reader: Reader,
    signal: Arc<Signals>,
}

struct SendMix {
    index: usize,
    producer: Producer<Block>,
    signal: Arc<Signals>,
    /// Woken for each queued block instead of polling the queue.
    worker: thread::Thread,
}

#[derive(Default)]
struct Routes {
    incoming: Option<Receive>,
    outgoing: Option<SendMix>,
}

struct Inner {
    channels: AtomicUsize,
    mixes: usize,
    generation: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    routes: Mutex<Routes>,
    attached: AtomicBool,
}

#[derive(Clone)]
pub struct Port(Arc<Inner>);

pub struct Link {
    signal: Arc<Signals>,
    port: Port,
    worker: thread::JoinHandle<()>,
    invitation: Option<String>,
}

impl Link {
    pub fn connected(&self) -> bool {
        self.signal.active() && !self.worker.is_finished()
    }

    pub fn snapshot(&self) -> Snapshot {
        let s = &self.signal;
        let phase = if s.mixer_stopped.load(Ordering::Acquire)
            || s.original != s.generation.load(Ordering::Acquire)
        {
            Phase::Ended("Mixer layout changed or session ended. Pair again.".into())
        } else if self.worker.is_finished() && !s.cancel.load(Ordering::Acquire) {
            Phase::Ended("Network worker ended unexpectedly. Pair again.".into())
        } else {
            s.phase.lock().unwrap_or_else(|e| e.into_inner()).clone()
        };
        Snapshot {
            phase,
            packets: s.packets.load(Ordering::Relaxed),
            skipped: s.skipped.load(Ordering::Relaxed)
                + s.health
                    .lost
                    .load(Ordering::Relaxed)
                    .div_ceil(FRAMES as u64),
            underruns: s.health.underruns.load(Ordering::Relaxed),
            muted: s.muted.load(Ordering::Acquire),
            feedback: s.feedback.load(Ordering::Relaxed),
        }
    }

    pub fn invitation(&self) -> Option<&str> {
        if self.signal.stopped() {
            return None;
        }
        if matches!(*self.signal.phase.lock().ok()?, Phase::Waiting(_)) {
            self.invitation.as_deref()
        } else {
            None
        }
    }

    pub fn mute(&self, muted: bool) {
        self.signal.muted.store(muted, Ordering::Release);
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        // Stop immediately. Any pending network read has a short timeout.
        // Discard the buffers here rather than on the audio callback.
        self.signal.cancel.store(true, Ordering::Release);
        let inner = &self.port.0;
        let mut routes = inner.routes.lock().unwrap_or_else(|e| e.into_inner());
        if routes
            .incoming
            .as_ref()
            .is_some_and(|r| Arc::ptr_eq(&r.signal, &self.signal))
        {
            routes.incoming = None;
        }
        if routes
            .outgoing
            .as_ref()
            .is_some_and(|r| Arc::ptr_eq(&r.signal, &self.signal))
        {
            routes.outgoing = None;
        }
        inner.attached.store(
            routes.incoming.is_some() || routes.outgoing.is_some(),
            Ordering::Release,
        );
    }
}

impl Port {
    pub(crate) fn new(channels: usize, mixes: usize, stop: &Arc<AtomicBool>) -> Self {
        Self(Arc::new(Inner {
            channels: AtomicUsize::new(channels),
            mixes,
            generation: Default::default(),
            stop: stop.clone(),
            routes: Default::default(),
            attached: AtomicBool::new(false),
        }))
    }
    fn signals(&self, phase: Phase) -> Arc<Signals> {
        Arc::new(Signals {
            mixer_stopped: self.0.stop.clone(),
            generation: self.0.generation.clone(),
            original: self.0.generation.load(Ordering::Acquire),
            phase: Mutex::new(phase),
            cancel: AtomicBool::new(false),
            connected: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            feedback: AtomicBool::new(false),
            packets: AtomicU64::new(0),
            skipped: AtomicU64::new(0),
            health: Health::default(),
        })
    }
    fn start(
        &self,
        signal: Arc<Signals>,
        invitation: Option<String>,
        run: impl FnOnce(&Signals) -> Result<(), String> + Send + 'static,
    ) -> Result<Link, String> {
        if signal.stopped() {
            return Err("Mixer changed during pairing. Try again.".into());
        }
        let status = signal.clone();
        let worker = thread::Builder::new()
            .name("HYPEWave network audio".into())
            .spawn(move || {
                let _realtime = crate::realtime::Realtime::enter();
                let result = run(&status);
                status.connected.store(false, Ordering::Release);
                if let Err(e) = result {
                    status.set(Phase::Ended(e))
                }
                status.cancel.store(true, Ordering::Release);
            })
            .map_err(|e| format!("Cannot start network audio. {e}"))?;
        Ok(Link {
            signal,
            port: self.clone(),
            worker,
            invitation,
        })
    }

    pub fn receive(&self, channel: usize, local: Ipv4Addr, buffer: Buffer) -> Result<Link, String> {
        let original = self.0.generation.load(Ordering::Acquire);
        if channel >= self.0.channels.load(Ordering::Acquire) {
            return Err("Select an input channel.".into());
        }
        let (socket, invite) = transport::destination(local)?;
        let signal = self.signals(Phase::Waiting(invite.address));
        let (feed, mut reader) = audio::pipe(RATE, RATE, &signal.health);
        reader.reserve_network_blocks(buffer.extra_blocks());
        let mut routes = self.0.routes.lock().map_err(|_| "Mixer unavailable.")?;
        if routes.incoming.is_some() {
            return Err("Disconnect the current receiver first.".into());
        }
        if signal.original != original {
            return Err("Mixer changed during pairing. Try again.".into());
        }
        let link = self.start(signal.clone(), Some(invite.text()), move |s| {
            transport::receive(s, socket, invite, feed)
        })?;
        routes.incoming = Some(Receive {
            channel,
            reader,
            signal,
        });
        self.0.attached.store(true, Ordering::Release);
        Ok(link)
    }

    pub fn send(&self, index: usize, invite: Invitation) -> Result<Link, String> {
        if index >= self.0.mixes {
            return Err("Select a mix to send.".into());
        }
        if !wire::private(*invite.address.ip()) || invite.address.port() < 1024 {
            return Err("Invalid LAN destination.".into());
        }
        let signal = self.signals(Phase::Connecting(invite.address));
        let (producer, consumer) = RingBuffer::new(6);
        let mut routes = self.0.routes.lock().map_err(|_| "Mixer unavailable.")?;
        if routes.outgoing.is_some() {
            return Err("Disconnect the current sender first.".into());
        }
        let link = self.start(signal.clone(), None, move |s| {
            transport::send(s, invite, consumer)
        })?;
        routes.outgoing = Some(SendMix {
            index,
            producer,
            signal,
            worker: link.worker.thread().clone(),
        });
        self.0.attached.store(true, Ordering::Release);
        Ok(link)
    }

    pub(crate) fn resize(&self, channels: usize) {
        if self.0.channels.swap(channels, Ordering::AcqRel) > channels {
            // A removed input shifts indices. Never inject into its successor.
            self.0.generation.fetch_add(1, Ordering::AcqRel);
        }
    }

    pub(crate) fn read(&self, channels: &mut [Block]) {
        if !self.0.attached.load(Ordering::Acquire) {
            return;
        }
        let Ok(mut routes) = self.0.routes.try_lock() else {
            return;
        };
        let Some(rx) = routes.incoming.as_mut().filter(|r| r.signal.active()) else {
            return;
        };
        let Some(block) = channels.get_mut(rx.channel) else {
            return;
        };
        rx.reader.begin(FRAMES);
        if rx.signal.muted.load(Ordering::Acquire) {
            // Keep consuming in step with the sender while muted.
            let mut discard = SILENCE;
            rx.reader.add_into(&mut discard);
        } else {
            rx.reader.add_into(block);
        }
    }

    pub(crate) fn write(&self, mixes: &[Block], levels: &Levels) {
        if !self.0.attached.load(Ordering::Acquire) {
            return;
        }
        let Ok(mut routes) = self.0.routes.try_lock() else {
            return;
        };
        let Routes { incoming, outgoing } = &mut *routes;
        let Some(tx) = outgoing.as_mut().filter(|r| r.signal.active()) else {
            return;
        };
        let Some(block) = mixes.get(tx.index) else {
            return;
        };
        let feedback = incoming.as_ref().is_some_and(|rx| {
            rx.signal.active()
                && levels
                    .channels
                    .get(rx.channel)
                    .and_then(|ch| ch.sends.get(tx.index))
                    .is_some_and(Option::is_some)
        });
        tx.signal.feedback.store(feedback, Ordering::Relaxed);
        let frame = if feedback || tx.signal.muted.load(Ordering::Acquire) {
            SILENCE
        } else {
            *block
        };
        if tx.producer.push(frame).is_err() {
            tx.signal.skipped.fetch_add(1, Ordering::Relaxed);
        }
        tx.worker.unpark();
    }
}

#[cfg(test)]
mod tests;
