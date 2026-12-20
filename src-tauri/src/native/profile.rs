//! Native mixer model. The wire shape is the existing .hypewave mixer schema.
use hypewave::{
    audio::Inventory,
    dsp::{Effects, Level, Levels, Strip},
    engine::{Input, Insert, Plan},
    plugins::Overrides,
    Device,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use uuid::Uuid;

pub type Result<T> = std::result::Result<T, String>;
pub fn device(id: &str, name: &str) -> Device {
    Device {
        id: id.into(),
        name: name.into(),
        default: false,
        game: false,
    }
}
pub fn board() -> Device {
    device("board", "Soundboard")
}
pub fn tone() -> Device {
    device("tone", "Test tone · 440 Hz")
}
pub fn level(gain: f32) -> Level {
    Level { gain, mute: false }
}
pub fn label(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}
pub fn db(value: f32) -> String {
    if value == 0.0 {
        "−∞ dB".into()
    } else {
        format!("{:+.1} dB", 20. * value.log10())
    }
}

pub const KINDS: [(&str, &str, u32); 16] = [
    ("mic", "mic", 0xf2f4f7),
    ("system", "monitor", 0x419afa),
    ("game", "gamepad-2", 0xff5a65),
    ("chat", "message-circle-more", 0xffc948),
    ("browser", "panels-top-left", 0xac82ff),
    ("effects", "audio-lines", 0xff9646),
    ("music", "music-2", 0xff62b0),
    ("stream", "radio", 0x56dcbc),
    ("personal", "headphones", 0x75caff),
    ("group", "users-round", 0xf5f6f8),
    ("voice", "speech", 0xffc948),
    ("video", "tv-minimal-play", 0xee7461),
    ("cable", "cable", 0x71d2fa),
    ("speaker", "volume-2", 0x49daa5),
    ("synth", "audio-waveform", 0xac93fd),
    ("other", "disc-3", 0x9aabba),
];
pub fn badge(kind: &str) -> (&'static str, u32) {
    let &(_, name, color) = KINDS.iter().find(|k| k.0 == kind).unwrap_or(&KINDS[15]);
    (name, color)
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Bus {
    pub name: String,
    pub kind: String,
    pub level: Level,
    pub devices: Vec<Device>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
}
impl Bus {
    pub fn new(name: &str, kind: &str) -> Self {
        Self {
            name: name.into(),
            kind: kind.into(),
            level: level(1.),
            devices: vec![],
            purpose: None,
        }
    }
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Fx {
    pub name: String,
    pub file: String,
    pub path: Option<String>,
    pub state: Option<String>,
    pub bypass: bool,
    pub reason: Option<String>,
    #[serde(default)]
    pub parameters: Overrides,
}
impl Fx {
    pub fn new(path: String) -> Self {
        let file = label(&path).to_owned();
        Self {
            name: file.clone(),
            file,
            path: Some(path),
            state: None,
            bypass: false,
            reason: None,
            parameters: Overrides::new(),
        }
    }
    pub fn active(&self) -> bool {
        !self.bypass && self.path.is_some() && self.reason.is_none()
    }
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct DuckRoute {
    pub enabled: bool,
    pub triggers: Vec<String>,
}
#[derive(Clone, Copy, Default, Serialize, Deserialize, PartialEq)]
pub struct DuckSettings {
    pub sensitivity: usize,
    pub amount: usize,
    pub speed: usize,
}
impl DuckSettings {
    fn compile(self, triggers: u32) -> hypewave::dsp::Duck {
        let (attack, release) = [(30., 350.), (10., 160.), (90., 700.)][self.speed.min(2)];
        let coefficient = |ms: f32| {
            1. - (-1000. * hypewave::dsp::FRAMES as f32 / (hypewave::dsp::RATE as f32 * ms)).exp()
        };
        hypewave::dsp::Duck {
            triggers,
            threshold: [0.032, 0.1, 0.01][self.sensitivity.min(2)],
            gain: [0.25, 0.5, 0.063][self.amount.min(2)],
            attack: coefficient(attack),
            release: coefficient(release),
        }
    }
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    #[serde(flatten)]
    pub bus: Bus,
    pub uid: String,
    pub sends: Vec<Option<Level>>,
    #[serde(default)]
    pub ducking: Vec<Option<DuckRoute>>,
    pub effects: Effects,
    pub plugin: Option<String>,
    #[serde(default)]
    pub inserts: Vec<Fx>,
    #[serde(default)]
    pub linked: Vec<String>,
    #[serde(default)]
    pub music_source: bool,
}
impl Channel {
    pub fn new(name: &str, kind: &str, gains: &[f32]) -> Self {
        let mut bus = Bus::new(name, kind);
        if kind == "effects" {
            bus.devices.push(board())
        }
        Self {
            bus,
            uid: Uuid::new_v4().simple().to_string(),
            ducking: vec![None; gains.len()],
            sends: gains
                .iter()
                .map(|g| (*g > 0.).then_some(level(*g)))
                .collect(),
            effects: Effects::default(),
            plugin: None,
            inserts: vec![],
            linked: vec![],
            music_source: kind == "music",
        }
    }
    pub fn strip(&self) -> Strip {
        Strip {
            ducking: [None; 5],
            level: self.bus.level,
            sends: self.sends.clone(),
            effects: self.effects.clone(),
        }
    }
    pub fn input(&self) -> Input {
        Input {
            sources: self.bus.devices.iter().map(|d| d.id.clone()).collect(),
            plugin: self.plugin.clone(),
            inserts: self
                .inserts
                .iter()
                .filter(|f| f.active())
                .map(|f| Insert {
                    path: f.path.clone().unwrap(),
                    state: f.state.clone(),
                    parameters: f.parameters.clone(),
                })
                .collect(),
        }
    }
    pub fn pin(&mut self) {
        if let Some(path) = self.plugin.take() {
            self.inserts.push(Fx::new(path))
        }
    }
    pub fn active_slot(&self, j: usize) -> Result<usize> {
        if !self.inserts.get(j).is_some_and(Fx::active) {
            return Err("Enable this effect before opening its editor.".into());
        }
        // The live chain omits disabled/unresolved inserts. Audition is last.
        Ok(self.inserts[..j].iter().filter(|f| f.active()).count())
    }
    pub fn is_music(&self) -> bool {
        self.music_source
            || self.bus.kind == "music"
            || self.bus.name.to_lowercase().contains("music")
    }
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Rule {
    pub enabled: bool,
    pub target: String,
    pub names: String,
}
pub const GROUPS: [(&str, &str, &str); 4] = [
    ("games", "Games", "game"),
    ("browsers", "Browsers", "browser"),
    ("music", "Music", "music"),
    ("voice", "Voice chat", "chat"),
];
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Auto {
    pub enabled: bool,
    pub excluded: String,
    #[serde(default)]
    pub linked_only: bool,
    pub rules: BTreeMap<String, Rule>,
}
impl Default for Auto {
    fn default() -> Self {
        Self {
            enabled: false,
            linked_only: false,
            excluded: String::new(),
            rules: GROUPS
                .iter()
                .map(|g| {
                    (
                        g.0.into(),
                        Rule {
                            enabled: true,
                            target: String::new(),
                            names: String::new(),
                        },
                    )
                })
                .collect(),
        }
    }
}
fn enabled() -> bool {
    true
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    #[serde(default, rename = "duckSettings")]
    pub duck_settings: DuckSettings,
    pub mixes: Vec<Bus>,
    pub channels: Vec<Channel>,
    pub listen: usize,
    pub monitor: Option<Device>,
    #[serde(default, rename = "deviceLevels")]
    pub device_levels: BTreeMap<String, Level>,
    pub auto: Auto,
    pub compact: bool,
    #[serde(default, rename = "hideSliders")]
    pub hide_sliders: bool,
    #[serde(default, rename = "smartSwitch")]
    pub smart_switch: Vec<Device>,
    #[serde(default, rename = "smartSwitchEnabled")]
    pub smart_switch_enabled: bool,
    pub collapsed: bool,
    #[serde(default = "enabled")]
    pub overlap: bool,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Route {
    Channel(usize),
    Master(usize),
    Send(usize, usize),
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout {
    Default,
    Everyday,
    Stream,
    Board,
}
impl Default for Profile {
    fn default() -> Self {
        Self::new(Layout::Default)
    }
}
impl Profile {
    pub fn new(layout: Layout) -> Self {
        let personal = Bus::new("Personal Mix", "personal");
        let call = Bus::new("Call Mix", "group");
        let c = Channel::new;
        let (mixes, channels) = match layout {
            Layout::Default => (
                vec![
                    personal,
                    Bus::new("Discord Mix", "group"),
                    Bus::new("Stream Mix", "stream"),
                    Bus::new("Chat Mix", "voice"),
                ],
                vec![
                    c("Microphone", "mic", &[0., 1., 1., 1.]),
                    c("System", "system", &[1., 0., 0.8, 0.]),
                    c("Game", "game", &[0.9, 0., 0.7, 0.]),
                    c("Voice chat", "chat", &[1., 0., 0.8, 0.]),
                    c("Browser", "browser", &[0.8, 0., 0.5, 0.]),
                    c("SFX", "effects", &[0.7, 0.5, 0.6, 0.]),
                    c("Music", "music", &[0.7, 0., 0.35, 0.]),
                ],
            ),
            Layout::Stream => {
                let mut live = Bus::new("Live Mix", "stream");
                live.purpose = Some("live".into());
                let mut vod = Bus::new("VOD Mix", "video");
                vod.purpose = Some("vod".into());
                (
                    vec![personal, live, vod],
                    vec![
                        c("Microphone", "mic", &[0., 1., 1.]),
                        c("Game", "game", &[0.85, 0.8, 0.8]),
                        c("Voice chat", "chat", &[0.9, 0.8, 0.8]),
                        c("Music", "music", &[0.55, 0.35, 0.]),
                        c("SFX", "effects", &[0.7, 0.6, 0.6]),
                        c("Browser", "browser", &[0.8, 0., 0.]),
                        c("System", "system", &[0.8, 0., 0.]),
                    ],
                )
            }
            Layout::Everyday => (
                vec![personal, call],
                vec![
                    c("Microphone", "mic", &[0., 1.]),
                    c("System", "system", &[1., 0.]),
                    c("Voice chat", "chat", &[1., 0.]),
                    c("Browser", "browser", &[0.8, 0.]),
                    c("Music", "music", &[0.7, 0.]),
                    c("Game", "game", &[0.85, 0.]),
                    c("SFX", "effects", &[0.65, 0.55]),
                ],
            ),
            Layout::Board => (
                vec![personal, call],
                vec![c("SFX", "effects", &[0.65, 0.55])],
            ),
        };
        Self {
            channels,
            mixes,
            listen: 0,
            monitor: None,
            device_levels: BTreeMap::new(),
            compact: false,
            hide_sliders: false,
            smart_switch: Vec::new(),
            smart_switch_enabled: false,
            collapsed: false,
            overlap: true,
            auto: Auto::default(),
            duck_settings: Default::default(),
        }
    }
    pub fn levels(&self) -> Levels {
        Levels {
            channels: self
                .channels
                .iter()
                .map(|c| {
                    let mut strip = c.strip();
                    for (dest, rule) in strip.ducking.iter_mut().zip(&c.ducking) {
                        if let Some(rule) = rule.as_ref().filter(|r| r.enabled) {
                            let mask = self
                                .channels
                                .iter()
                                .take(32)
                                .enumerate()
                                .filter(|(_, k)| rule.triggers.contains(&k.uid))
                                .fold(0u32, |m, (i, _)| m | (1 << i));
                            if mask != 0 {
                                *dest = Some(self.duck_settings.compile(mask));
                            }
                        }
                    }
                    strip
                })
                .collect(),
            masters: self.mixes.iter().map(|m| m.level).collect(),
        }
    }
    pub fn restrict_plugins(&mut self, blocked: &[String]) {
        const MESSAGE: &str = "Blocked in Settings → Effects.";
        for ch in &mut self.channels {
            if ch
                .plugin
                .as_ref()
                .is_some_and(|path| blocked.contains(path))
            {
                ch.plugin = None;
            }
            for fx in &mut ch.inserts {
                if fx.reason.as_deref() == Some(MESSAGE) {
                    fx.reason = None
                }
                if fx.reason.is_none()
                    && fx.path.as_ref().is_some_and(|path| blocked.contains(path))
                {
                    fx.reason = Some(MESSAGE.into());
                    fx.bypass = true;
                }
            }
        }
    }
    pub fn bus(&self, output: bool, i: usize) -> &Bus {
        if output {
            &self.mixes[i]
        } else {
            &self.channels[i].bus
        }
    }
    pub fn bus_mut(&mut self, output: bool, i: usize) -> &mut Bus {
        if output {
            &mut self.mixes[i]
        } else {
            &mut self.channels[i].bus
        }
    }
    pub fn route(&mut self, r: Route) -> Option<&mut Level> {
        match r {
            Route::Channel(i) => Some(&mut self.channels.get_mut(i)?.bus.level),
            Route::Master(i) => Some(&mut self.mixes.get_mut(i)?.level),
            Route::Send(i, j) => self.channels.get_mut(i)?.sends.get_mut(j)?.as_mut(),
        }
    }
    pub fn sources(&self) -> impl Iterator<Item = &Device> {
        self.channels.iter().flat_map(|c| &c.bus.devices)
    }
    /// The first connected priority that is free and passes `usable`.
    pub fn preferred_output<'a>(
        &self,
        inv: &'a Inventory,
        usable: impl Fn(&str) -> bool,
    ) -> Option<&'a Device> {
        self.smart_switch.iter().find_map(|priority| {
            inv.outputs.iter().find(|d| {
                d.id == priority.id
                    && usable(&d.id)
                    && !self
                        .mixes
                        .iter()
                        .any(|m| m.devices.iter().any(|a| a.id == d.id))
            })
        })
    }
    pub fn select_smart_output(&mut self, inv: &Inventory) -> bool {
        if !self.smart_switch_enabled || self.smart_switch.is_empty() {
            return false;
        }
        let selected = self.preferred_output(inv, |_| true).cloned();
        let changed = self.monitor.as_ref().map(|d| &d.id) != selected.as_ref().map(|d| &d.id);
        self.monitor = selected;
        changed
    }
    pub fn device_level(&self, id: &str) -> Level {
        self.device_levels
            .get(id)
            .copied()
            .unwrap_or_else(|| level(1.))
    }
    pub fn outputs(&self, i: usize) -> impl Iterator<Item = &Device> {
        self.mixes[i]
            .devices
            .iter()
            .chain(self.monitor.iter().filter(move |_| self.listen == i))
    }
    pub fn plan(&self, devices: Option<&Inventory>) -> Plan {
        let mut inputs: Vec<Input> = self.channels.iter().map(Channel::input).collect();
        if let Some(d) = devices {
            for input in &mut inputs {
                input.sources.retain(|id| available(d, id, false))
            }
        }
        let outputs = (0..self.mixes.len())
            .map(|i| {
                self.outputs(i)
                    .filter(|d| devices.is_none_or(|inv| available(inv, &d.id, true)))
                    .map(|d| d.id.clone())
                    .collect()
            })
            .collect();
        Plan {
            inputs,
            outputs,
            levels: self.levels(),
        }
    }
    pub fn validate(&self) -> Result<()> {
        let valid = |s: &str| !s.trim().is_empty() && s.len() <= 4096;
        let mut ids = HashSet::new();
        if self.listen >= self.mixes.len()
            || self.device_levels.len() > 512
            || self
                .device_levels
                .iter()
                .any(|(id, l)| !valid(id) || !(0.0..=1.0).contains(&l.gain))
            || self.smart_switch.len() > 128
            || self
                .smart_switch
                .iter()
                .any(|d| !valid(&d.name) || !valid(&d.id))
            || [
                self.duck_settings.amount,
                self.duck_settings.speed,
                self.duck_settings.sensitivity,
            ]
            .iter()
            .any(|n| *n > 2)
            || !GROUPS.iter().all(|g| self.auto.rules.contains_key(g.0))
            || self
                .mixes
                .iter()
                .chain(self.channels.iter().map(|c| &c.bus))
                .any(|b| {
                    !valid(&b.name)
                        || !KINDS.iter().any(|k| k.0 == b.kind)
                        || b.devices.iter().any(|d| !valid(&d.id) || !valid(&d.name))
                })
            || self.channels.iter().any(|c| {
                !valid(&c.uid)
                    || c.ducking.len() > self.mixes.len()
                    || c.ducking.iter().flatten().any(|r| {
                        r.triggers.len() > 31
                            || r.triggers.iter().any(|id| {
                                id == &c.uid || !self.channels.iter().any(|k| &k.uid == id)
                            })
                    })
                    || !ids.insert(&c.uid)
                    || c.linked.len() > 1024
                    || c.inserts.len() + usize::from(c.plugin.is_some()) > 32
                    || c.inserts.iter().any(|f| {
                        !valid(&f.name)
                            || f.state.as_ref().is_some_and(|s| s.len() > 750_000)
                            || f.parameters.len() > 128
                            || f.parameters.values().any(|v| !(0.0..=1.).contains(v))
                    })
            })
        {
            return Err("Invalid mixer settings or duplicate channel IDs.".into());
        }
        self.plan(None).validate()
    }
    pub fn remove(&mut self, output: bool, i: usize) -> Result<()> {
        if output {
            if self.mixes.len() == 1 {
                return Err("Keep at least one mix.".into());
            }
            self.mixes.remove(i);
            for ch in &mut self.channels {
                ch.sends.remove(i);
                if i < ch.ducking.len() {
                    ch.ducking.remove(i);
                }
            }
            if i == self.listen {
                self.listen = 0;
                self.monitor = None;
            } else if i < self.listen {
                self.listen -= 1
            }
        } else {
            if self.channels.len() == 1 {
                return Err("Keep at least one channel.".into());
            }
            let old = self.channels.remove(i);
            for c in &mut self.channels {
                for rule in c.ducking.iter_mut().flatten() {
                    rule.triggers.retain(|id| id != &old.uid);
                }
            }
            for rule in self.auto.rules.values_mut() {
                if rule.target == old.uid {
                    rule.target.clear()
                }
            }
        }
        Ok(())
    }
    pub fn add(&mut self, output: bool) {
        if output {
            self.mixes.push(Bus::new("New Mix", "personal"));
            for ch in &mut self.channels {
                ch.sends.push(None)
            }
        } else {
            self.channels.push(Channel::new(
                "New channel",
                "other",
                &vec![0.; self.mixes.len()],
            ))
        }
    }
    pub fn vod(&self) -> Option<usize> {
        self.mixes.iter().position(|m| {
            m.purpose.as_deref() == Some("vod") || m.name.to_lowercase().contains("vod")
        })
    }
    pub fn music_warning(&self) -> Option<String> {
        let i = self.vod()?;
        let channel = self.channels.iter().find(|c| {
            c.is_music()
                && !c.bus.level.mute
                && c.bus.level.gain > 0.
                && c.sends[i].is_some_and(|l| !l.mute && l.gain > 0.)
        })?;
        Some(format!(
            "{} is routed to {}. Disconnect that cell to leave music out of replays.",
            channel.bus.name, self.mixes[i].name
        ))
    }
    pub fn offline(&self, inv: &Inventory) -> Vec<String> {
        self.sources()
            .filter(|d| !available(inv, &d.id, false))
            .chain(
                (0..self.mixes.len())
                    .flat_map(|j| self.outputs(j))
                    .filter(|d| !available(inv, &d.id, true)),
            )
            .map(|d| d.name.clone())
            .collect()
    }
    /// IDs of the inputs and outputs in use that the device list does not
    /// show. App sources come and go with their apps and are not included.
    pub fn missing<'a>(&'a self, inv: &Inventory) -> Vec<&'a str> {
        self.sources()
            .filter(|d| !d.id.starts_with("app:") && !available(inv, &d.id, false))
            .chain(
                (0..self.mixes.len())
                    .flat_map(|j| self.outputs(j))
                    .filter(|d| !available(inv, &d.id, true)),
            )
            .map(|d| d.id.as_str())
            .collect()
    }
    /// Point saved HYPEWave cable endpoints at the ones attached this session.
    /// Linux cables get new IDs every session, and Windows can give a
    /// reattached cable a new endpoint. Only a single listed endpoint with the
    /// same cable number and direction replaces an offline one.
    pub fn rebind_cables(&mut self, inv: &Inventory) {
        use super::broadcast::native_cable;
        let mut used: HashSet<String> = self
            .mixes
            .iter()
            .chain(self.channels.iter().map(|c| &c.bus))
            .flat_map(|b| &b.devices)
            .map(|d| d.id.clone())
            .collect();
        let mut moved = Vec::new();
        // A mix destination or channel source is used once. The monitor and
        // the priority list can name a device that a mix also uses.
        let mut rebind = |d: &mut Device, out: bool, exclusive: bool| {
            let Some(n) = native_cable(&d.name) else {
                return;
            };
            if available(inv, &d.id, out) {
                return;
            }
            let listed = if out { &inv.outputs } else { &inv.inputs };
            let mut same = listed.iter().filter(|x| native_cable(&x.name) == Some(n));
            let (Some(now), None) = (same.next(), same.next()) else {
                return;
            };
            if exclusive && !used.insert(now.id.clone()) {
                return;
            }
            moved.push((std::mem::replace(&mut d.id, now.id.clone()), now.id.clone()));
            d.name.clone_from(&now.name);
        };
        for d in self.mixes.iter_mut().flat_map(|m| &mut m.devices) {
            rebind(d, true, true)
        }
        for d in self.channels.iter_mut().flat_map(|c| &mut c.bus.devices) {
            rebind(d, false, true)
        }
        for d in self.monitor.iter_mut().chain(&mut self.smart_switch) {
            rebind(d, true, false)
        }
        for (old, new) in moved {
            if let Some(level) = self.device_levels.remove(&old) {
                self.device_levels.insert(new, level);
            }
        }
    }
}
pub fn available(inv: &Inventory, id: &str, out: bool) -> bool {
    if out {
        inv.outputs.iter().any(|d| d.id == id)
    } else {
        matches!(id, "board" | "tone") || inv.inputs.iter().chain(&inv.apps).any(|d| d.id == id)
    }
}
