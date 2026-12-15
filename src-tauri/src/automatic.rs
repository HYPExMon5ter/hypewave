//! A control-side collection of process taps. Changing the desired set never
//! reopens physical streams or blocks rendering while a new process activates.
use crate::audio::{Health, Reader};
use crate::dsp::Block;
use std::collections::{HashMap, HashSet};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc, Arc, OnceLock,
};
use std::thread;

const OFF: usize = usize::MAX;

struct Tap {
    stop: Arc<AtomicBool>,
    target: Arc<AtomicUsize>,
    error: Arc<OnceLock<String>>,
}
impl Drop for Tap {
    fn drop(&mut self) {
        self.target.store(OFF, Ordering::Release);
        self.stop.store(true, Ordering::Release);
    }
}
struct Port {
    target: Arc<AtomicUsize>,
    reader: Reader,
}

pub struct Registry {
    manual: HashSet<String>,
    active: HashMap<String, Tap>,
    send: mpsc::Sender<Port>,
    retired: mpsc::Receiver<Port>,
    health: Health,
}
pub struct Ports {
    receive: mpsc::Receiver<Port>,
    retire: mpsc::SyncSender<Port>,
    active: Vec<Port>,
}

// The command thread holds the registry until the mixer confirms the edit.
// Applying these stores in the mixer prevents even one block of an app
// landing on the channel that moved into a deleted channel's position.
pub(crate) struct Retarget(Vec<(Arc<AtomicUsize>, usize)>);
impl Retarget {
    pub fn apply(&self) {
        for (target, index) in &self.0 {
            target.store(*index, Ordering::Release);
        }
    }
}

pub fn pair(manual: HashSet<String>, health: Health) -> (Registry, Ports) {
    let (send, receive) = mpsc::channel();
    let (retire, retired) = mpsc::sync_channel(48);
    (
        Registry {
            manual,
            active: HashMap::new(),
            send,
            retired,
            health,
        },
        Ports {
            receive,
            retire,
            active: Vec::with_capacity(48),
        },
    )
}

impl Registry {
    pub fn prepare_edit(&self, manual: &HashSet<String>, removed: Option<usize>) -> Retarget {
        let mut changes = Vec::new();
        let mut available = 48 - manual.len();
        for (id, tap) in &self.active {
            let old = tap.target.load(Ordering::Acquire);
            let new = if manual.contains(id) || Some(old) == removed || available == 0 {
                OFF
            } else {
                available -= 1;
                old - usize::from(removed.is_some_and(|i| i < old))
            };
            if old != new {
                changes.push((tap.target.clone(), new));
            }
        }
        Retarget(changes)
    }

    pub fn finish_edit(&mut self, manual: HashSet<String>) {
        self.manual = manual;
        self.active
            .retain(|_, t| t.target.load(Ordering::Acquire) != OFF);
    }

    pub fn errors(&self) -> Vec<String> {
        self.active
            .values()
            .filter_map(|t| t.error.get().cloned())
            .collect()
    }

    pub fn sync(&mut self, routes: Vec<Vec<String>>) -> Result<(), String> {
        let mut wanted = HashMap::new();
        for (i, sources) in routes.into_iter().enumerate() {
            for id in sources {
                if !id.starts_with("app:")
                    || self.manual.contains(&id)
                    || wanted.insert(id, i).is_some()
                {
                    return Err("Auto-detection requires distinct app sources.".into());
                }
            }
        }
        if wanted.len() + self.manual.len() > 48 {
            return Err(
                "Too many detected apps. Disable a category or exclude unused apps.".into(),
            );
        }
        self.retired.try_iter().for_each(drop);
        // A new device inventory or an explicit refresh can reconnect an
        // ended tap. Healthy streams stay open and there is no retry loop.
        self.active
            .retain(|id, t| wanted.contains_key(id) && t.error.get().is_none());
        for (id, channel) in wanted {
            if let Some(t) = self.active.get(&id) {
                t.target.store(channel, Ordering::Release);
                continue;
            }
            let stop = Arc::new(AtomicBool::new(false));
            let target = Arc::new(AtomicUsize::new(channel));
            let error = Arc::new(OnceLock::new());
            let tap = Tap {
                stop: stop.clone(),
                target: target.clone(),
                error: error.clone(),
            };
            let (feed, reader) = crate::audio::app_pipe(&self.health);
            self.send
                .send(Port { target, reader })
                .map_err(|_| "Mixer stopped")?;
            let key = id.clone();
            thread::Builder::new()
                .name("Detected app".into())
                .spawn(move || {
                    let (ready, _rx) = mpsc::channel();
                    let result = crate::apps::capture(&key, feed, stop.clone(), ready);
                    if !stop.load(Ordering::Acquire) {
                        let label = key.splitn(4, ':').nth(3).unwrap_or("App");
                        let detail = result.err().unwrap_or_else(|| "Audio stopped".into());
                        let _ = error.set(format!("{label} · {detail}"));
                    }
                })
                .map_err(|e| e.to_string())?;
            self.active.insert(id, tap);
        }
        Ok(())
    }
}

impl Ports {
    pub fn render(&mut self, blocks: &mut [Block]) {
        let mut i = 0;
        while let Some(port) = self.active.get(i) {
            if port.target.load(Ordering::Acquire) == OFF {
                // Let the control side free the buffer. A full channel is
                // unexpected and only costs one deallocation here.
                let _ = self.retire.try_send(self.active.swap_remove(i));
            } else {
                i += 1;
            }
        }
        while let Ok(p) = self.receive.try_recv() {
            if p.target.load(Ordering::Acquire) != OFF {
                self.active.push(p);
            }
        }
        for p in &mut self.active {
            let Some(block) = blocks.get_mut(p.target.load(Ordering::Acquire)) else {
                continue;
            };
            p.reader.begin(block.len());
            p.reader.add_into(block);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::RATE;
    #[test]
    fn manual_claims_and_channel_removal_apply_together_at_the_boundary() {
        let (mut registry, _ports) = pair(HashSet::new(), Health::default());
        let slots: Vec<_> = (0..4).map(|i| Arc::new(AtomicUsize::new(i))).collect();
        for (i, target) in slots.iter().enumerate() {
            registry.active.insert(
                format!("app:{i}"),
                Tap {
                    stop: Default::default(),
                    target: target.clone(),
                    error: Default::default(),
                },
            );
        }
        let manual = HashSet::from(["app:3".to_string()]);
        let edit = registry.prepare_edit(&manual, Some(1));
        assert_eq!(slots[2].load(Ordering::Acquire), 2);
        edit.apply();
        assert_eq!(
            slots
                .iter()
                .map(|s| s.load(Ordering::Acquire))
                .collect::<Vec<_>>(),
            [0, OFF, 1, OFF]
        );
        registry.finish_edit(manual);
        assert_eq!(registry.active.len(), 2);
        assert!(registry.sync(vec![vec!["app:3".into()]]).is_err());
    }

    #[test]
    fn only_unique_apps_can_be_added_to_the_graph() {
        let (mut r, _) = pair(HashSet::from(["app:1".into()]), Health::default());
        for source in ["tone", "board", "app:1", ""] {
            assert!(r.sync(vec![vec![source.into()]]).is_err());
        }
        assert!(r.sync(vec![vec!["app:2".into()]; 2]).is_err());
    }
    #[test]
    fn reroutes_then_disconnects_at_block_boundaries() {
        let (mut registry, mut ports) = pair(HashSet::new(), Health::default());
        let (mut tx, reader) = crate::audio::pipe(RATE, RATE, &registry.health);
        for _ in 0..1200 {
            tx.push([0.2, 0.4]);
        }
        let target = Arc::new(AtomicUsize::new(0));
        registry
            .send
            .send(Port {
                target: target.clone(),
                reader,
            })
            .unwrap();
        registry.active.insert(
            "app:2".into(),
            Tap {
                stop: Default::default(),
                target,
                error: Default::default(),
            },
        );
        let mut frames = [crate::dsp::SILENCE; 2];
        ports.render(&mut frames);
        assert_eq!(frames[0][0], [0.2, 0.4]);
        registry.sync(vec![vec![], vec!["app:2".into()]]).unwrap();
        frames.fill(crate::dsp::SILENCE);
        ports.render(&mut frames);
        assert_eq!(frames[0][0], [0.; 2]);
        assert_eq!(frames[1][0], [0.2, 0.4]);
        registry.sync(vec![]).unwrap();
        ports.render(&mut frames);
        assert!(ports.active.is_empty());
        assert_eq!(registry.retired.try_iter().count(), 1);
    }
}
