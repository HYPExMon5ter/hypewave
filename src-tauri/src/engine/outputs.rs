//! Open new destinations off the render thread, then transfer the fully
//! prepared set at a block boundary. Unchanged devices keep their queues.
use super::*;
use crate::dsp::Level;
use std::collections::HashMap;
use std::sync::atomic::AtomicU32;

// A user can listen quietly on one endpoint and send the same mix at full
// level to another. These trims never modify the operating system's volume.
fn trim(level: Level) -> Result<f32, String> {
    if !(0.0..=1.0).contains(&level.gain) {
        return Err("Output volume must be between 0% and 100%.".into());
    }
    Ok(if level.mute { 0. } else { level.gain })
}

const LIMIT: usize = 16;
pub(super) fn validate(outputs: &[Vec<String>], mixes: usize) -> Result<(), String> {
    if outputs.len() != mixes {
        return Err("The mix layout changed.".into());
    }
    let mut ids = HashSet::new();
    for id in outputs.iter().flatten() {
        if id.is_empty() || !ids.insert(id) {
            return Err("Choose a different output for each mix.".into());
        }
    }
    if ids.len() > LIMIT {
        return Err("Choose at most 16 output devices.".into());
    }
    Ok(())
}

#[derive(Clone)]
struct Route {
    mix: usize,
    failed: Arc<AtomicBool>,
    target: Arc<AtomicU32>,
}

type Routes = HashMap<String, Route>;
struct Writer {
    id: String,
    mix: usize,
    feed: Feed,
    target: Arc<AtomicU32>,
    applied: f32,
    _stream: Option<cpal::Stream>,
}

struct Prepared {
    next: Vec<Writer>,
    keep: HashMap<String, (usize, f32)>,
    routes: Routes,
}

struct Change {
    keep: HashMap<String, (usize, f32)>,
    next: Vec<Writer>,
    confirmed: mpsc::SyncSender<Vec<Writer>>,
}

pub(super) struct Outputs {
    active: Vec<Writer>,
    receive: mpsc::Receiver<Change>,
}

pub struct OutputControl {
    mixes: usize,
    health: Health,
    stop: Arc<AtomicBool>,
    current: Mutex<Routes>,
    changing: Mutex<()>,
    send: mpsc::SyncSender<Change>,
}

impl OutputControl {
    pub(super) fn open(
        outputs: &[Vec<String>],
        devices: &Devices,
        health: &Health,
        stop: &Arc<AtomicBool>,
        levels: &BTreeMap<String, Level>,
    ) -> Result<(Arc<Self>, Outputs), String> {
        let (send, receive) = mpsc::sync_channel(1);
        let control = Self {
            mixes: outputs.len(),
            health: health.clone(),
            stop: stop.clone(),
            current: Mutex::new(Routes::new()),
            changing: Mutex::new(()),
            send,
        };
        let Prepared {
            next: active,
            routes,
            ..
        } = control.prepare(outputs, devices, true, levels)?;
        *control.current.lock().unwrap() = routes;
        Ok((Arc::new(control), Outputs { active, receive }))
    }

    /// Open the outputs that aren't playing yet. When `lenient`, one that
    /// can't be opened only counts as failed.
    fn prepare(
        &self,
        outputs: &[Vec<String>],
        devices: &Devices,
        lenient: bool,
        levels: &BTreeMap<String, Level>,
    ) -> Result<Prepared, String> {
        validate(outputs, self.mixes)?;
        let previous = self.current.lock().unwrap().clone();
        let mut next = Vec::with_capacity(LIMIT);
        let mut keep = HashMap::new();
        let mut routes = Routes::new();
        for (mix, ids) in outputs.iter().enumerate() {
            for id in ids {
                if self.stop.load(Ordering::Acquire) {
                    return Err("Mixer stopped".into());
                }
                let gain = levels.get(id).copied().map(trim).transpose()?.unwrap_or(1.);
                let (failed, target) = if let Some(old) = previous
                    .get(id)
                    .filter(|r| !r.failed.load(Ordering::Acquire))
                {
                    keep.insert(id.clone(), (mix, gain));
                    (old.failed.clone(), old.target.clone())
                } else {
                    let target = Arc::new(AtomicU32::new(gain.to_bits()));
                    let local = Health {
                        failed: Default::default(),
                        ..self.health.clone()
                    };
                    match audio::output(devices, id, &local) {
                        Ok((feed, stream)) => next.push(Writer {
                            id: id.clone(),
                            mix,
                            feed,
                            target: target.clone(),
                            applied: gain,
                            _stream: Some(stream),
                        }),
                        Err(_) if lenient => local.failed.store(true, Ordering::Release),
                        Err(e) => {
                            return Err(format!("Cannot open output for mix {}. {e}", mix + 1))
                        }
                    }
                    (local.failed, target)
                };
                routes.insert(
                    id.clone(),
                    Route {
                        mix,
                        failed,
                        target,
                    },
                );
            }
        }
        Ok(Prepared { next, keep, routes })
    }

    /// Run on the command worker. Device activation and stream teardown may block.
    pub fn set(&self, outputs: Vec<Vec<String>>) -> Result<(), String> {
        self.set_with_levels(outputs, &BTreeMap::new())
    }
    pub fn set_with_levels(
        &self,
        outputs: Vec<Vec<String>>,
        levels: &BTreeMap<String, Level>,
    ) -> Result<(), String> {
        self.change(&outputs, false, levels)
    }
    /// Open outputs that failed, came back or joined the plan, and close
    /// those that left it. The others keep playing. An output that still
    /// can't be opened only counts as failed.
    pub fn recover(
        &self,
        outputs: &[Vec<String>],
        levels: &BTreeMap<String, Level>,
    ) -> Result<(), String> {
        self.change(outputs, true, levels)
    }
    fn change(
        &self,
        outputs: &[Vec<String>],
        lenient: bool,
        levels: &BTreeMap<String, Level>,
    ) -> Result<(), String> {
        let _changing =
            exclusive(&self.changing).ok_or("An output change is already in progress.")?;
        let Prepared { next, keep, routes } =
            self.prepare(outputs, &Devices::default(), lenient, levels)?;
        let failed = |r: &Route| r.failed.load(Ordering::Acquire);
        if self.stop.load(Ordering::Acquire) || !lenient && routes.values().any(failed) {
            return Err("The mixer or a selected output is unavailable. Refresh devices.".into());
        }
        let (confirmed, confirmation) = mpsc::sync_channel(1);
        self.send
            .try_send(Change {
                keep,
                next,
                confirmed,
            })
            .map_err(|_| "Mixer stopped")?;
        // Only the render loop owns the receiver. On shutdown any unapplied
        // change is dropped with it, disconnecting the confirmation channel.
        let retired = confirmation
            .recv()
            .map_err(|_| "Mixer stopped before changing outputs.")?;
        *self.current.lock().unwrap() = routes;
        drop(retired);
        Ok(())
    }

    /// Publish a new target without opening a device or touching its queue.
    pub fn level(&self, id: &str, level: Level) -> Result<(), String> {
        let gain = trim(level)?;
        let _changing = exclusive(&self.changing).ok_or("Outputs are switching.")?;
        let routes = self
            .current
            .lock()
            .map_err(|_| "Output state is unavailable.")?;
        let route = routes.get(id).ok_or("This output is unavailable.")?;
        route.target.store(gain.to_bits(), Ordering::Relaxed);
        Ok(())
    }

    /// Whether this routed output stopped and needs to be opened again.
    pub fn failed(&self, id: &str) -> bool {
        self.current.lock().is_ok_and(|routes| {
            routes
                .get(id)
                .is_some_and(|r| r.failed.load(Ordering::Acquire))
        })
    }

    pub(super) fn warnings(&self, messages: &mut Vec<String>) {
        for r in self.current.lock().unwrap().values() {
            if r.failed.load(Ordering::Acquire) {
                messages.push(format!(
                    "Mix {} · Output disconnected. Refresh devices and choose an output.",
                    r.mix + 1
                ));
            }
        }
    }
}

impl Outputs {
    #[cfg(test)]
    pub(super) fn attach_test(&mut self, mix: usize, feed: Feed) {
        self.active.push(Writer {
            id: format!("test-{mix}"),
            mix,
            feed,
            target: Arc::new(AtomicU32::new(1f32.to_bits())),
            applied: 1.,
            _stream: None,
        });
    }
    pub(super) fn begin(&mut self) {
        if let Ok(mut change) = self.receive.try_recv() {
            for i in (0..self.active.len()).rev() {
                if let Some(&(mix, gain)) = change.keep.get(&self.active[i].id) {
                    let mut writer = self.active.swap_remove(i);
                    writer.mix = mix;
                    writer.target.store(gain.to_bits(), Ordering::Relaxed);
                    change.next.push(writer);
                }
            }
            let retired = std::mem::replace(&mut self.active, change.next);
            let _ = change.confirmed.try_send(retired);
        }
    }

    pub(super) fn write(&mut self, mixes: &[Block]) {
        for writer in &mut self.active {
            if writer.feed.failed() {
                continue;
            }
            let frames = mixes[writer.mix].iter().copied();
            let target = f32::from_bits(writer.target.load(Ordering::Relaxed));
            let start = writer.applied;
            if start == target {
                if target == 1. {
                    writer.feed.write(frames);
                } else if target == 0. {
                    writer.feed.write(SILENCE.iter().copied());
                } else {
                    writer
                        .feed
                        .write(frames.map(|frame| frame.map(|sample| sample * target)));
                }
            } else {
                // Smooth a change over one block. Keep sending silent blocks on
                // mute so device timing and underrun reports stay meaningful.
                let step = (target - start) / FRAMES as f32;
                writer.feed.write(frames.enumerate().map(|(i, frame)| {
                    let gain = start + step * (i + 1) as f32;
                    frame.map(|sample| sample * gain)
                }));
                writer.applied = target;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switching_honors_device_and_mix_limits() {
        let valid = vec![vec!["one".into()], vec!["two".into()]];
        assert!(validate(&valid, 2).is_ok());
        assert!(validate(&valid, 3).is_err());
        assert!(validate(&[vec!["a".into()], vec!["a".into()]], 2).is_err());
        assert!(validate(&[vec![String::new()]], 1).is_err());
        assert!(validate(&[(0..17).map(|n| n.to_string()).collect()], 1).is_err());
    }
    #[test]
    fn endpoint_gain_smooths_independently_without_new_streams() {
        let health = Health::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (control, mut ports) = OutputControl::open(
            &[vec![]],
            &Devices::default(),
            &health,
            &stop,
            &BTreeMap::new(),
        )
        .unwrap();
        let (feed, mut phones) = audio::pipe(RATE, RATE, &health);
        ports.attach_test(0, feed);
        let (feed, mut stream) = audio::pipe(RATE, RATE, &health);
        ports.attach_test(0, feed);
        control.current.lock().unwrap().insert(
            "phones".into(),
            Route {
                mix: 0,
                failed: Default::default(),
                target: ports.active[0].target.clone(),
            },
        );
        let mut volume = Level {
            gain: 0.5,
            mute: false,
        };
        assert!(control.level("missing", volume).is_err());
        assert!(control
            .level(
                "phones",
                Level {
                    gain: f32::NAN,
                    mute: true
                }
            )
            .is_err());
        control.level("phones", volume).unwrap();
        let mix = [[[0.8, -0.4]; FRAMES]];
        ports.write(&mix);
        ports.write(&mix);
        volume.mute = true;
        control.level("phones", volume).unwrap();
        ports.write(&mix);
        ports.write(&mix);
        // Four queued blocks center the drift compensator for a 10 ms callback.
        let adjusted = [phones.take(FRAMES * 2), phones.take(FRAMES * 2)].concat();
        assert!(adjusted[0][0] > 0.79 && adjusted[0][0] < 0.8);
        assert!(adjusted[FRAMES..FRAMES * 2]
            .iter()
            .all(|frame| *frame == [0.4, -0.2]));
        assert!(adjusted[FRAMES * 3..]
            .iter()
            .all(|frame| *frame == [0., 0.]));
        for _ in 0..2 {
            assert_eq!(stream.take(FRAMES * 2), [[0.8, -0.4]; FRAMES * 2]);
        }
    }
    #[test]
    fn a_live_change_is_confirmed_only_at_the_boundary_and_keeps_other_outputs() {
        let health = Health::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (control, mut ports) = OutputControl::open(
            &[vec![], vec![]],
            &Devices::default(),
            &health,
            &stop,
            &BTreeMap::new(),
        )
        .unwrap();
        let mut receivers = Vec::new();
        for i in 0..3 {
            let (feed, rx) = audio::pipe(RATE, RATE, &health);
            ports.attach_test(i, feed);
            receivers.push(rx);
        }
        let (confirmed, ack) = mpsc::sync_channel(1);
        let keep = HashMap::from([
            ("test-0".to_owned(), (1, 1.)),
            ("test-1".to_owned(), (1, 1.)),
        ]);
        control
            .send
            .send(Change {
                next: Vec::with_capacity(LIMIT),
                keep,
                confirmed,
            })
            .unwrap();
        assert!(ack.try_recv().is_err());
        ports.begin();
        let retired = ack.try_recv().unwrap();
        assert_eq!(retired.len(), 1);
        assert_eq!(retired[0].id, "test-2");
        for _ in 0..4 {
            ports.write(&[[[0.6; 2]; FRAMES], [[0.2; 2]; FRAMES]]);
        }
        for (i, rx) in receivers.iter_mut().enumerate() {
            let expected = if i == 2 { [0.; 2] } else { [0.2; 2] };
            assert_eq!(rx.take(FRAMES), [expected; FRAMES]);
        }
        drop(ports);
        assert!(control.set(vec![vec![], vec![]]).is_err());
    }
}
