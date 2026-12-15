use super::{
    control::{self, Control, Order},
    profile::*,
    storage::error,
    studio::{Edit, Studio},
};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub struct Agent {
    server: Control,
    runtime: Option<tokio::runtime::Runtime>,
}
impl Agent {
    pub fn enable(&mut self, enabled: bool, tx: async_channel::Sender<Value>) -> Result<()> {
        if enabled && self.runtime.is_none() {
            self.runtime = Some(
                tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(1)
                    .enable_all()
                    .build()
                    .map_err(error)?,
            )
        }
        let _entered = self.runtime.as_ref().map(|rt| rt.enter());
        let result = control::listen(&self.server, enabled, move |msg| {
            tx.try_send(msg).map_err(error)
        });
        drop(_entered);
        if !enabled {
            // The listener has been aborted. Release the worker thread too,
            // without waiting on the UI thread.
            if let Some(runtime) = self.runtime.take() {
                runtime.shutdown_background();
            }
        }
        result
    }
    pub fn reply(&self, id: String, value: Result<Value>) {
        let _ = control::reply(
            &self.server,
            id,
            value.unwrap_or_else(|e| json!({"error":e})),
        );
    }
}
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn unique<'a>(names: impl Iterator<Item = &'a str>, needle: &str) -> Result<usize> {
    let mut matched = names
        .enumerate()
        .filter(|(_, n)| n.eq_ignore_ascii_case(needle.trim()));
    let idx = matched
        .next()
        .ok_or_else(|| format!("Unknown name · {needle}"))?
        .0;
    if matched.next().is_some() {
        return Err("Ambiguous name. Assign unique labels first.".into());
    }
    Ok(idx)
}
impl Studio {
    pub fn snapshot(&self, busy: &str) -> Value {
        let p = self.p();
        let s = &self.status;
        let channels:Vec<_>=p.channels.iter().enumerate().map(|(i,c)|{
 let mut plugs=c.inserts.iter().enumerate().map(|(j,fx)|json!({"slot":j+1,"name":fx.name,"bypassed":fx.bypass,"unavailable":fx.reason,"overrides":fx.parameters})).collect::<Vec<_>>();
 if let Some(path)=&c.plugin{plugs.push(json!({"slot":plugs.len()+1,"name":label(path),"bypassed":false}))}
 json!({"name":c.bus.name,"level":c.bus.level,"effects":c.effects,"sources":c.bus.devices.iter().map(|d|&d.name).collect::<Vec<_>>(),"detected":self.detected.get(i).into_iter().flatten().map(|d|&d.name).collect::<Vec<_>>(),"plugins":plugs,"sends":c.sends.iter().enumerate().map(|(j,level)|json!({"mix":p.mixes[j].name,"level":level})).collect::<Vec<_>>()})
 }).collect();
        json!({"running":s.running,"busy":busy,"dropped":s.dropped,"underruns":s.underruns,"glitches":s.glitches,
 "faults":{"mixer":(!self.warning.is_empty()).then_some("Review the mixer warning in HYPEWave."),"devices":s.device_faults,"apps":s.app_faults,"plugins":s.plugin_faults},
 "channels":channels,"mixes":p.mixes.iter().enumerate().map(|(i,m)|json!({"name":m.name,"level":m.level,"outputs":p.outputs(i).map(|d|&d.name).collect::<Vec<_>>()})).collect::<Vec<_>>(),
 "inputs":self.sources().iter().map(|d|&d.name).collect::<Vec<_>>(),"outputs":self.inventory.outputs.iter().map(|d|&d.name).collect::<Vec<_>>(),"pads":self.bank.clips().iter().map(|c|&c.name).collect::<Vec<_>>()})
    }
    pub fn order(&mut self, order: Order, expires: u64) -> Result<Value> {
        if now() >= expires {
            return Err("Command expired.".into());
        }
        let action = serde_json::to_value(&order).map_err(error)?["action"].clone();
        let mut p = self.p().clone();
        let channel = |n: &str| unique(self.p().channels.iter().map(|c| c.bus.name.as_str()), n);
        let mix = |n: &str| unique(self.p().mixes.iter().map(|m| m.name.as_str()), n);
        let adjust = |l: &mut hypewave::dsp::Level, g: Option<f64>, m: Option<bool>| {
            if let Some(g) = g {
                l.gain = g as f32
            }
            if let Some(m) = m {
                l.mute = m
            }
        };
        match order {
            Order::Snapshot {} => return Ok(self.snapshot("")),
            Order::Pad { name } => {
                let clips = self.bank.clips();
                let id = if let Some(n) = name {
                    Some(clips[unique(clips.iter().map(|c| c.name.as_str()), &n)?].id)
                } else {
                    None
                };
                self.play(id)?;
                return Ok(json!({"queued":true}));
            }
            Order::Channel {
                channel: n,
                gain,
                mute,
            } => adjust(&mut p.channels[channel(&n)?].bus.level, gain, mute),
            Order::Mix { mix: n, gain, mute } => adjust(&mut p.mixes[mix(&n)?].level, gain, mute),
            Order::Route {
                channel: n,
                mix: m,
                connected,
                gain,
                mute,
            } => {
                let send = &mut p.channels[channel(&n)?].sends[mix(&m)?];
                if connected == Some(false) {
                    if gain.is_some() || mute.is_some() {
                        return Err("A disconnected send has no level.".into());
                    }
                    *send = None;
                } else {
                    if send.is_none() && connected != Some(true) {
                        return Err("Set connected to true first.".into());
                    }
                    adjust(send.get_or_insert(level(1.)), gain, mute)
                }
            }
            Order::Effects {
                channel: n,
                high_pass,
                compressor,
                gate,
                bass,
                treble,
            } => {
                let e = &mut p.channels[channel(&n)?].effects;
                if let Some(b) = high_pass {
                    e.high_pass = b
                }
                if let Some(b) = compressor {
                    e.compressor = b
                }
                if let Some(v) = gate {
                    e.gate = (v != 0.).then_some(v as f32)
                }
                if let Some(v) = bass {
                    e.bass = v as f32
                }
                if let Some(v) = treble {
                    e.treble = v as f32
                }
            }
            Order::Source {
                channel: n,
                source: d,
                attach,
            }
            | Order::Output {
                mix: n,
                output: d,
                attach,
            } => {
                let out = action == "output";
                let i = if out { mix(&n)? } else { channel(&n)? };
                let list = if !attach {
                    p.bus(out, i).devices.clone()
                } else if out {
                    self.inventory.outputs.clone()
                } else {
                    self.sources()
                };
                let idx = unique(list.iter().map(|d| d.name.as_str()), &d)?;
                self.assigned(out, i, list[idx].clone(), attach)?;
                return Ok(json!({"accepted":true,"action":action}));
            }
            Order::PluginParameters { ref channel, slot }
            | Order::SetParameter {
                ref channel, slot, ..
            } => {
                let i = unique(p.channels.iter().map(|c| c.bus.name.as_str()), channel)?;
                let c = &mut p.channels[i];
                c.pin();
                let fx = c
                    .inserts
                    .get_mut(slot.wrapping_sub(1) as usize)
                    .filter(|f| f.active())
                    .ok_or("Choose an enabled plugin first.")?;
                let parameters = hypewave::plugins::preset_parameters(
                    fx.path.as_deref().unwrap(),
                    fx.state.as_deref(),
                )?;
                if now() >= expires {
                    return Err("Command expired.".into());
                }
                if let Order::SetParameter {
                    parameter, value, ..
                } = order
                {
                    if !parameters.as_array().is_some_and(|a| {
                        a.iter()
                            .any(|v| v["id"] == parameter && v["readOnly"] == false)
                    }) {
                        return Err("Use a writable parameter ID.".into());
                    }
                    fx.parameters.insert(parameter, value);
                    self.apply(p, Edit::Effects(i))?;
                    return Ok(
                        json!({"applied":self.status.running,"savedForNextStart":true,"parameter":parameter,"value":value}),
                    );
                }
                return Ok(json!({"parameters":parameters,"overrides":fx.parameters}));
            }
        }
        self.apply(p, Edit::Levels)?;
        Ok(json!({"accepted":true,"action":action}))
    }
}
