use super::profile::*;
use hypewave::Device;
use std::collections::HashSet;

pub fn bare(name: &str) -> &str {
    let s = name.trim();
    if let Some((base, n)) = s.strip_suffix(')').and_then(|x| x.rsplit_once(" (")) {
        if !n.is_empty() && n.bytes().all(|x| x.is_ascii_digit()) {
            return base;
        }
    }
    s
}
pub fn normalize(s: &str) -> String {
    let v = bare(s).to_lowercase();
    v.strip_suffix(".exe").unwrap_or(&v).to_string()
}
const KNOWN:[&str;4]=[
 "minecraft,minecraft.windows,fortniteclient-win64-shipping,valorant-win64-shipping,league of legends,cs2,dota2,overwatch,rocketleague,robloxplayerbeta,gta5,gta5_enhanced,destiny2,eldenring,r5apex,cod,wow,bg3,rainbowsix,phasmophobia,terraria,stardew valley,rustclient,deadbydaylight-win64-shipping",
 "chrome,google chrome,msedge,microsoft edge,firefox,firefox-bin,chromium,brave,brave browser,safari,opera,opera gx,vivaldi,arc,zen,librewolf,waterfox,webkit.webcontent",
 "spotify,music,applemusic,apple music,itunes,tidal,deezer,foobar2000,vlc,winamp,rhythmbox,audacious,youtube music,amazon music",
 "discord,discordptb,discordcanary,teams,ms-teams,microsoft teams,zoom,zoom.us,slack,teamspeak,ts3client_win64,mumble,element"];
fn single(mut list: impl Iterator<Item = usize>) -> Option<usize> {
    let first = list.next()?;
    list.next().is_none().then_some(first)
}
pub fn target(p: &Profile, g: usize) -> Option<usize> {
    let (key, _, kind) = GROUPS[g];
    let rule = &p.auto.rules[key];
    if !rule.target.is_empty() {
        return p.channels.iter().position(|c| c.uid == rule.target);
    }
    let tags = [
        "game games gaming gameplay",
        "browser browsers web internet",
        "music song songs media",
        "voice chat call calls voip comms",
    ][g];
    let named = |name: &str| {
        name.split(|c: char| !c.is_alphanumeric())
            .any(|word| tags.split(' ').any(|s| s.eq_ignore_ascii_case(word)))
    };
    let mixes: Vec<_> = p
        .mixes
        .iter()
        .enumerate()
        .filter_map(|(j, m)| (named(&m.name) || p.outputs(j).any(|d| named(&d.name))).then_some(j))
        .collect();
    let eligible = || {
        p.channels.iter().enumerate().filter(|(_, c)| {
            c.bus.kind != "mic"
                && !c
                    .bus
                    .devices
                    .iter()
                    .any(|d| matches!(d.id.as_str(), "board" | "tone"))
        })
    };
    let routed = eligible()
        .filter(|(_, c)| {
            c.bus.devices.iter().all(|d| d.id.starts_with("app:"))
                && c.sends.iter().any(Option::is_some)
                && c.sends
                    .iter()
                    .enumerate()
                    .all(|(i, s)| s.is_none() || mixes.contains(&i))
        })
        .map(|(i, _)| i);
    if let Some(i) = single(routed) {
        return Some(i);
    }
    let mut by_name = eligible()
        .filter(|(_, c)| named(&c.bus.name))
        .map(|(i, _)| i)
        .peekable();
    if by_name.peek().is_some() {
        return single(by_name);
    }
    single(
        eligible()
            .filter(|(_, c)| c.bus.kind == kind)
            .map(|(i, _)| i),
    )
}
pub fn detect(p: &Profile, apps: &[Device]) -> (Vec<Vec<Device>>, usize) {
    let mut routes = vec![vec![]; p.channels.len()];
    if !p.auto.enabled {
        return (routes, 0);
    }
    let mut used: HashSet<_> = p.sources().map(|d| &d.id).collect();
    let mut room = 48usize.saturating_sub(used.len());
    let names = |value: &str| {
        value
            .split([',', '\n'])
            .map(normalize)
            .filter(|s| !s.is_empty())
            .collect::<HashSet<_>>()
    };
    let blocked = names(&p.auto.excluded);
    let rules = GROUPS.map(|(key, _, _)| &p.auto.rules[key]);
    let custom = rules.map(|rule| names(&rule.names));
    let destinations: [Option<usize>; 4] = std::array::from_fn(|g| target(p, g));
    let mut omitted = 0;
    for app in apps {
        let name = normalize(&app.name);
        if !app.id.starts_with("app:") || blocked.contains(&name) || !used.insert(&app.id) {
            continue;
        }
        let i = if let Some(i) = p
            .channels
            .iter()
            .position(|c| c.linked.iter().any(|link| normalize(link) == name))
        {
            if GROUPS
                .iter()
                .position(|x| x.2 == p.channels[i].bus.kind)
                .is_some_and(|g| !rules[g].enabled)
            {
                continue;
            }
            i
        } else {
            if p.auto.linked_only {
                continue;
            }
            let Some(g) = custom
                .iter()
                .position(|v| v.contains(&name))
                .or_else(|| KNOWN.iter().position(|n| n.split(',').any(|s| s == name)))
                .or_else(|| app.game.then_some(0))
            else {
                continue;
            };
            if !rules[g].enabled {
                continue;
            }
            let Some(i) = destinations[g] else { continue };
            i
        };
        if room > 0 {
            routes[i].push(app.clone());
            room -= 1
        } else {
            omitted += 1
        }
    }
    (routes, omitted)
}
