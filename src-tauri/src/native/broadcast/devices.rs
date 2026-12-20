//! A streaming app listens to a cable's recording end. Never guess a pairing
//! just because both device lists contain "USB", "Virtual" or "Default".
use super::*;
use hypewave::audio::Inventory;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Pair {
    pub output: Device,
    pub input: Device,
}

#[derive(Debug, PartialEq, Eq)]
enum Cable {
    Native(u8),
    Vb(String),
    BlackHole(String),
}

fn cable(name: &str, output: bool) -> Option<Cable> {
    let label = name.trim().to_ascii_lowercase();
    // Windows names an endpoint "<terminal> (<device>)". The terminal can be
    // a generic "Speakers" or the cable's own name, so read the last mention.
    if let Some((_, rest)) = label.rsplit_once("hypewave cable ") {
        let number = rest.trim_end_matches(')').trim().parse::<u8>().ok()?;
        return (1..=5).contains(&number).then_some(Cable::Native(number));
    }
    if matches!(
        label.as_str(),
        "blackhole 2ch" | "blackhole 16ch" | "blackhole 64ch"
    ) {
        return Some(Cable::BlackHole(label));
    }
    // VB-Audio calls the playback device "Input" and the recorder "Output".
    let side = if output { " input" } else { " output" };
    let (base, rest) = label.split_once(side)?;
    if matches!(
        base,
        "cable" | "cable-a" | "cable-b" | "cable-c" | "cable-d"
    ) && (rest.is_empty() || rest.starts_with(" (vb-audio"))
    {
        return Some(Cable::Vb(base.to_owned()));
    }
    None
}

/// The number of a HYPEWave cable endpoint, on either side.
pub(crate) fn native_cable(name: &str) -> Option<u8> {
    match cable(name, true) {
        Some(Cable::Native(n)) => Some(n),
        _ => None,
    }
}

pub(super) fn known_output(d: &Device) -> bool {
    cable(&d.name, true).is_some()
}
pub(crate) fn known_input(d: &Device) -> bool {
    cable(&d.name, false).is_some()
}

fn node<'a>(d: &'a Device, suffix: &str) -> Option<&'a str> {
    let (_, node) = d.id.split_once(':')?;
    node.strip_prefix("hypewave_cable_")?.strip_suffix(suffix)
}

fn matching(out: &Device, input: &Device) -> bool {
    let Some(key) = cable(&out.name, true) else {
        return false;
    };
    if Some(key) != cable(&input.name, false) {
        return false;
    }
    // Two Linux instances can have the same display name. The internal pair
    // contains both the process id and the creation timestamp.
    node(out, "_sink") == node(input, "_source")
}

pub(super) fn pairs(inv: &Inventory) -> Vec<Pair> {
    let mut pairs = Vec::new();
    for output in &inv.outputs {
        if !known_output(output) {
            continue;
        }
        let mut matches = inv.inputs.iter().filter(|i| matching(output, i));
        if let Some(input) = matches.next() {
            if matches.next().is_none()
                && inv.outputs.iter().filter(|o| matching(o, input)).count() == 1
            {
                pairs.push(Pair {
                    output: output.clone(),
                    input: input.clone(),
                });
            }
        }
    }
    pairs.sort_by_key(|p| !matches!(cable(&p.output.name, true), Some(Cable::Native(_))));
    pairs
}

impl Pair {
    pub fn automatic(&self) -> bool {
        matching(&self.output, &self.input)
    }

    pub fn replaced_output<'a>(
        &self,
        p: &'a Profile,
        target: Option<usize>,
        inv: &Inventory,
    ) -> Option<&'a Device> {
        // Only our numbered cables can be reattached by identity after a session.
        let key = cable(&self.output.name, true)?;
        if !matches!(key, Cable::Native(_)) {
            return None;
        }
        let mut old = p.mixes.get(target?)?.devices.iter().filter(|d| {
            d.id != self.output.id
                && !available(inv, &d.id, true)
                && cable(&d.name, true).as_ref() == Some(&key)
        });
        let first = old.next()?;
        old.next().is_none().then_some(first)
    }

    pub fn check(&self, p: &Profile, target: Option<usize>, inv: &Inventory) -> Result<()> {
        let matches_device = |d: &Device, devices: &[Device]| {
            devices
                .iter()
                .any(|real| real.id == d.id && real.name == d.name)
        };
        if !matches_device(&self.output, &inv.outputs) || !matches_device(&self.input, &inv.inputs)
        {
            return Err("A cable is offline. Refresh devices and choose both ends again.".into());
        }
        if (known_output(&self.output) || known_input(&self.input)) && !self.automatic() {
            return Err("Choose both ends of the same cable.".into());
        }
        if p.monitor.as_ref().is_some_and(|d| d.id == self.output.id)
            || p.smart_switch_enabled && p.smart_switch.iter().any(|d| d.id == self.output.id)
        {
            return Err("This is a listening device. Choose a separate cable for the app.".into());
        }
        if p.sources()
            .any(|d| d.id == self.input.id || d.id == self.output.id || matching(&self.output, d))
        {
            return Err(
                "This cable feeds a mixer channel. Choose another to prevent an echo.".into(),
            );
        }
        if let Some((_, m)) = p.mixes.iter().enumerate().find(|(i, m)| {
            Some(*i) != target
                && (m
                    .devices
                    .iter()
                    .any(|d| d.id == self.output.id || matching(d, &self.input))
                    || self.replaced_output(p, Some(*i), inv).is_some())
        }) {
            return Err(format!(
                "{} already uses this cable. Pick a different one.",
                m.name
            ));
        }
        let level = p.device_level(&self.output.id);
        if level.mute || level.gain <= 0. {
            return Err(
                "The cable output is muted or at zero. Raise it in the mixer first.".into(),
            );
        }
        Ok(())
    }
}
