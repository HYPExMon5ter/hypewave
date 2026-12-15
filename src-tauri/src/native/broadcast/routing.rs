use super::*;
use hypewave::{audio::Inventory, dsp::Level};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Existing {
    index: usize,
    name: String,
    kind: String,
}

impl Existing {
    fn at(p: &Profile, index: usize) -> Self {
        let bus = &p.mixes[index];
        Self {
            index,
            name: bus.name.clone(),
            kind: bus.kind.clone(),
        }
    }
    fn resolve(&self, p: &Profile) -> Result<usize> {
        let matches = |m: &Bus| m.name == self.name && m.kind == self.kind;
        if p.mixes.get(self.index).is_some_and(matches) {
            return Ok(self.index);
        }
        let mut found = p.mixes.iter().enumerate().filter(|(_, m)| matches(m));
        if let Some((i, _)) = found.next() {
            if found.next().is_none() {
                return Ok(i);
            }
        }
        Err(format!("“{}” changed. Choose the mix again.", self.name))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Choice {
    pub role: Role,
    pub target: Option<Existing>,
    pub pair: Option<Pair>,
    // Channel IDs survive row moves. Only explicit edits change existing sends.
    pub edits: BTreeMap<String, bool>,
}

impl Role {
    fn preferred(self, goal: Goal, p: &Profile) -> Option<usize> {
        let by_name = p.mixes.iter().position(|m| m.name == self.name(goal));
        match self {
            Self::Program => by_name
                .or_else(|| {
                    p.mixes
                        .iter()
                        .position(|m| m.purpose.as_deref() == Some("live"))
                })
                .or_else(|| {
                    p.mixes
                        .iter()
                        .position(|m| m.kind == "stream" && m.purpose.as_deref() != Some("vod"))
                }),
            Self::Clean => by_name.or_else(|| p.vod()),
            _ => by_name,
        }
    }
    pub fn allows(self, plan: &Plan, c: &Channel) -> bool {
        match self {
            Self::Clean if plan.goal == Goal::Replay => !plan.is_music(c),
            Self::Music => plan.is_music(c),
            Self::Voice => c.bus.kind == "mic",
            Self::Rest => c.bus.kind != "mic",
            _ => true,
        }
    }
    fn default_level(self, p: &Profile, c: &Channel) -> Option<Level> {
        if matches!(c.bus.kind.as_str(), "system" | "browser")
            || (self == Role::Clean && c.is_music())
        {
            return None;
        }
        if let Some(i) = Self::Program.preferred(Goal::Live, p) {
            return c.sends[i];
        }
        // A new program never opts an unrelated call or whole desktop into a stream.
        match c.bus.kind.as_str() {
            "mic" => Some(level(1.)),
            "game" => Some(level(0.8)),
            "music" => Some(level(0.35)),
            "effects" => Some(level(0.6)),
            _ => None,
        }
    }
}

impl Choice {
    fn new(role: Role, goal: Goal, p: &Profile) -> Self {
        Self {
            role,
            target: role.preferred(goal, p).map(|i| Existing::at(p, i)),
            pair: None,
            edits: BTreeMap::new(),
        }
    }
    pub fn index(&self, p: &Profile) -> Result<Option<usize>> {
        self.target.as_ref().map(|key| key.resolve(p)).transpose()
    }
    pub fn name(&self, p: &Profile, goal: Goal) -> String {
        if let Some(t) = &self.target {
            return t.name.clone();
        }
        let base = self.role.name(goal);
        let mut name = base.to_string();
        let mut n = 2;
        while p.mixes.iter().any(|m| m.name == name) {
            name = format!("{base} {n}");
            n += 1;
        }
        name
    }
    pub fn set_mix(&mut self, p: &Profile, i: Option<usize>) {
        self.target = i.map(|index| Existing::at(p, index));
        self.pair = None;
        self.edits.clear();
    }
    pub fn send(&self, p: &Profile, plan: &Plan, c: &Channel) -> Option<Level> {
        if !self.role.allows(plan, c) {
            return None;
        }
        let old = match self.index(p).ok()? {
            Some(i) => c.sends[i],
            None => self.role.default_level(p, c),
        };
        match self.edits.get(&c.uid) {
            Some(false) => None,
            Some(true) => old.or(Some(level(0.8))),
            None => old,
        }
    }
    pub fn needs_source(&self, studio: &Studio, plan: &Plan) -> bool {
        let p = studio.p();
        !p.channels.iter().enumerate().any(|(i, c)| {
            let on = |l: Level| !l.mute && l.gain > 0.;
            on(c.bus.level) && self.send(p, plan, c).is_some_and(on) && channel_connected(studio, i)
        })
    }
}

pub(super) fn channel_connected(studio: &Studio, i: usize) -> bool {
    studio.p().channels.get(i).is_some_and(|c| {
        c.bus.devices.iter().any(|d| {
            if d.id == "board" {
                !studio.bank.clips().is_empty()
            } else {
                available(&studio.inventory, &d.id, false)
            }
        })
    }) || studio.detected.get(i).is_some_and(|list| !list.is_empty())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SavedRoute {
    mix: Existing,
    output: String,
    input: String,
}

/// Stored with local device preferences, outside the portable mixer document.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Saved {
    pub(super) host: Host,
    pub(super) goal: Goal,
    pub(super) method: Method,
    routes: Vec<SavedRoute>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    extra_music: BTreeSet<String>,
}

impl Saved {
    pub(super) fn restore(&self, p: &Profile, inv: &Inventory) -> Option<Plan> {
        let mut plan = Plan::new(self.host, self.goal, self.method, p, inv)?;
        if plan.choices.len() != self.routes.len() {
            return None;
        }
        if self.goal == Goal::Replay && self.method != Method::Direct {
            for uid in &self.extra_music {
                let row = p.channels.iter().find(|c| &c.uid == uid)?;
                if !row.is_music() {
                    plan.extra_music.insert(uid.clone());
                }
            }
        }
        for (ch, pin) in plan.choices.iter_mut().zip(&self.routes) {
            let i = pin.mix.resolve(p).ok()?;
            ch.set_mix(p, Some(i));
            if let (Some(output), Some(input)) = (
                inv.outputs.iter().find(|d| d.id == pin.output),
                inv.inputs.iter().find(|d| d.id == pin.input),
            ) {
                let pair = Pair {
                    output: output.clone(),
                    input: input.clone(),
                };
                if pair.check(p, Some(i), inv).is_ok() {
                    ch.pair = Some(pair);
                }
            }
        }
        // Only reconnect a known numbered cable. A vanished custom pair must
        // never silently turn into the first free cable on a different device.
        for pair in devices::pairs(inv) {
            for i in 0..plan.choices.len() {
                let choice = &plan.choices[i];
                let target = choice.index(p).ok().flatten();
                if choice.pair.is_none()
                    && pair.replaced_output(p, target, inv).is_some()
                    && plan.can_use(i, &pair, p, inv).is_ok()
                {
                    plan.choices[i].pair = Some(pair.clone());
                }
            }
        }
        Some(plan)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Plan {
    pub host: Host,
    pub goal: Goal,
    pub method: Method,
    pub choices: Vec<Choice>,
    // Extra music channels belong to this setup. Never relabel a mixer row or
    // assume that a similarly named channel in another workspace is the same.
    pub extra_music: BTreeSet<String>,
}

pub(super) struct Proposal {
    pub profile: Profile,
    pub saved: Saved,
    pub changes: Vec<String>,
    pub change: Edit,
}

impl Plan {
    pub fn is_music(&self, row: &Channel) -> bool {
        row.is_music() || self.extra_music.contains(&row.uid)
    }

    pub fn toggle_music(&mut self, row: &Channel) {
        if self.goal != Goal::Replay || self.method == Method::Direct || row.is_music() {
            return;
        }
        let added = !self.extra_music.remove(&row.uid);
        if added {
            self.extra_music.insert(row.uid.clone());
        }
        // Meld takes a music-only input alongside the clean feed. Include
        // explicitly chosen custom sources there, even without a live send.
        if let Some(music) = self.choices.iter_mut().find(|c| c.role == Role::Music) {
            if added {
                music.edits.insert(row.uid.clone(), true);
            } else {
                music.edits.remove(&row.uid);
            }
        }
    }

    /// The same setup with a different connection. Chosen music channels carry
    /// over even through a method that cannot use them, so switching back can
    /// never let them into a music-free recording again.
    pub fn with_method(&self, method: Method, p: &Profile, inv: &Inventory) -> Option<Self> {
        let mut next = Self::new(self.host, self.goal, method, p, inv)?;
        next.extra_music = self.extra_music.clone();
        next.include_music();
        Some(next)
    }
    fn include_music(&mut self) {
        if let Some(music) = self.choices.iter_mut().find(|c| c.role == Role::Music) {
            for uid in &self.extra_music {
                music.edits.insert(uid.clone(), true);
            }
        }
    }
    pub fn set_mix(&mut self, slot: usize, p: &Profile, index: Option<usize>) {
        if let Some(choice) = self.choices.get_mut(slot) {
            choice.set_mix(p, index);
            self.include_music();
        }
    }

    pub fn new(
        host: Host,
        goal: Goal,
        method: Method,
        p: &Profile,
        inv: &Inventory,
    ) -> Option<Self> {
        if !method.valid(host, goal) {
            return None;
        }
        let mut choices = method
            .roles(host, goal)
            .iter()
            .map(|&r| Choice::new(r, goal, p))
            .collect::<Vec<_>>();
        // A recording-only setup can leave a stream-kind Recording Mix behind.
        // Never suggest that same bus for both feeds in the next setup.
        if choices.len() == 2
            && choices[0].target.is_some()
            && choices[0].target == choices[1].target
        {
            let recording_match = choices[1]
                .target
                .as_ref()
                .is_some_and(|m| m.name == choices[1].role.name(goal));
            choices[usize::from(!recording_match)].set_mix(p, None);
        }
        let mut plan = Self {
            host,
            goal,
            method,
            choices,
            extra_music: BTreeSet::new(),
        };
        plan.suggest(p, inv);
        Some(plan)
    }

    pub fn recommended(host: Host, goal: Goal, p: &Profile, inv: &Inventory) -> Self {
        let plan = |m| Self::new(host, goal, m, p, inv);
        if let Some(two) = plan(Method::Two) {
            let enough =
                p.mixes.len() + two.choices.iter().filter(|c| c.target.is_none()).count() <= 5;
            if !Method::One.valid(host, goal)
                || enough && two.choices.iter().all(|c| c.pair.is_some())
            {
                return two;
            }
        }
        plan(Method::One)
            .or_else(|| plan(Method::Direct))
            .unwrap_or_default()
    }

    pub fn suggest(&mut self, p: &Profile, inv: &Inventory) {
        let pairs = devices::pairs(inv);
        // Reserve existing assignments before allocating spare cables.
        for existing in [true, false] {
            for i in 0..self.choices.len() {
                if self.choices[i].pair.is_some() {
                    continue;
                }
                let Ok(index) = self.choices[i].index(p) else {
                    continue;
                };
                let best = pairs.iter().find(|pair| {
                    let assigned = index
                        .is_some_and(|j| p.mixes[j].devices.iter().any(|d| d.id == pair.output.id))
                        || pair.replaced_output(p, index, inv).is_some();
                    assigned == existing && self.can_use(i, pair, p, inv).is_ok()
                });
                self.choices[i].pair = best.cloned();
            }
        }
    }

    pub fn can_use(&self, i: usize, pair: &Pair, p: &Profile, inv: &Inventory) -> Result<()> {
        let target = self.choices[i].index(p)?;
        pair.check(p, target, inv)?;
        if self.choices.iter().enumerate().any(|(k, c)| {
            i != k
                && c.pair
                    .as_ref()
                    .is_some_and(|q| q.output.id == pair.output.id || q.input.id == pair.input.id)
        }) {
            return Err(
                "Each mix needs a different cable. Choose another or switch to one cable.".into(),
            );
        }
        Ok(())
    }

    pub fn validate(&self, p: &Profile, inv: &Inventory) -> Result<()> {
        if self
            .extra_music
            .iter()
            .any(|id| !p.channels.iter().any(|c| &c.uid == id))
        {
            return Err("A music channel was removed. Pick your goal again to review the remaining channels.".into());
        }
        if !self.method.valid(self.host, self.goal)
            || self.choices.iter().map(|c| c.role).ne(self
                .method
                .roles(self.host, self.goal)
                .iter()
                .copied())
        {
            return Err("Choose how to connect this app again.".into());
        }
        if p.mixes.len() + self.choices.iter().filter(|c| c.target.is_none()).count() > 5 {
            return Err(
                "This needs more than five mixes. Choose an existing mix or use fewer cables."
                    .into(),
            );
        }
        let mut used = Vec::new();
        for (i, c) in self.choices.iter().enumerate() {
            let index = c.index(p)?;
            if let Some(j) = index {
                if used.contains(&j) {
                    return Err(
                        "Choose two different mixes so each track gets its own audio.".into(),
                    );
                }
                used.push(j);
                if p.mixes[j].level.mute || p.mixes[j].level.gain <= 0. {
                    return Err(format!(
                        "{} is muted or at zero. Adjust it in Mixer first.",
                        p.mixes[j].name
                    ));
                }
                let protected = j == p.listen
                    || matches!(p.mixes[j].kind.as_str(), "personal" | "voice" | "group");
                if protected
                    && p.channels
                        .iter()
                        .any(|row| row.sends[j] != c.send(p, self, row))
                {
                    return Err(format!("{} is for listening or calls. Choose a separate mix or edit its channels in Mixer first.",p.mixes[j].name));
                }
            }
            if !p
                .channels
                .iter()
                .any(|ch| c.send(p, self, ch).is_some_and(|s| !s.mute && s.gain > 0.))
            {
                return Err(format!(
                    "Choose a channel for {} or switch to a different setup.",
                    c.name(p, self.goal)
                ));
            }
            let pair = c.pair.as_ref().ok_or_else(|| {
                format!(
                    "Choose a cable for {} or try No cable.",
                    c.name(p, self.goal)
                )
            })?;
            self.can_use(i, pair, p, inv)?;
        }
        Ok(())
    }

    /// Build a single transaction against the current workspace. Keep unrelated
    /// sends, plugins, device levels, monitoring, shortcuts and auto rules.
    pub fn build(&self, p: &Profile, inv: &Inventory) -> Result<Proposal> {
        self.validate(p, inv)?;
        let mut next = p.clone();
        let mut changes = Vec::new();
        let mut routes = Vec::new();
        let mut levels_changed = false;
        for choice in &self.choices {
            let name = choice.name(p, self.goal);
            let j = match choice.index(p)? {
                Some(j) => j,
                None => {
                    next.add(true);
                    let j = next.mixes.len() - 1;
                    let mut bus = Bus::new(&name, choice.role.kind());
                    bus.purpose = match (choice.role, self.goal) {
                        (Role::Clean, Goal::Replay) => Some("vod".into()),
                        (
                            Role::Program,
                            Goal::Live | Goal::Both | Goal::Replay | Goal::Different,
                        ) => Some("live".into()),
                        _ => None,
                    };
                    next.mixes[j] = bus;
                    changes.push(format!("Create {name}"));
                    j
                }
            };
            for (source, row) in p.channels.iter().zip(&mut next.channels) {
                let send = choice.send(p, self, source);
                if row.sends[j] != send {
                    let how = if send.is_some() {
                        "Include"
                    } else {
                        "Disconnect"
                    };
                    changes.push(format!("{how} {}  ·  {name}", source.bus.name));
                    row.sends[j] = send;
                    levels_changed = true;
                }
            }
            let pair = choice.pair.as_ref().ok_or("Choose a cable.")?;
            if let Some(old) = pair.replaced_output(p, choice.index(p)?, inv) {
                next.mixes[j].devices.retain(|d| d.id != old.id);
                if let Some(trim) = next.device_levels.remove(&old.id) {
                    if trim.mute || trim.gain <= 0. {
                        return Err(
                            "The saved cable is muted. Review the output in Mixer first.".into(),
                        );
                    }
                    next.device_levels
                        .entry(pair.output.id.clone())
                        .or_insert(trim);
                }
                changes.push(format!("Reconnect {} to {name}", pair.output.name));
            } else if !next.mixes[j].devices.iter().any(|d| d.id == pair.output.id) {
                changes.push(format!("Connect {name} to {}", pair.output.name));
            }
            if !next.mixes[j].devices.iter().any(|d| d.id == pair.output.id) {
                next.mixes[j].devices.push(pair.output.clone());
            }
            routes.push(SavedRoute {
                mix: Existing::at(&next, j),
                output: pair.output.id.clone(),
                input: pair.input.id.clone(),
            });
        }
        next.validate()?;
        let outputs_changed = p.mixes.len() != next.mixes.len()
            || p.mixes
                .iter()
                .zip(&next.mixes)
                .any(|(a, b)| a.devices != b.devices);
        // Use the engine's live controls for a single kind of change. A
        // combined update must be applied as a single graph replacement.
        let change = if p.mixes.len() != next.mixes.len() || levels_changed && outputs_changed {
            Edit::Layout
        } else if levels_changed {
            Edit::Levels
        } else {
            Edit::Outputs
        };
        Ok(Proposal {
            profile: next,
            changes,
            change,
            saved: Saved {
                host: self.host,
                goal: self.goal,
                method: self.method,
                routes,
                extra_music: self.extra_music.clone(),
            },
        })
    }
}
