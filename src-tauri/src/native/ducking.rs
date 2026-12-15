//! A trigger is a stable input ID. The audio thread only sees a compiled bit mask.
use super::*;

impl Mixer {
    pub fn duck_settings(&self, cx: &Cx) -> Div {
        let prefs = self.s.p().duck_settings;
        let mut fields = card();
        for (n, (label, values, current)) in [
            ("Sensitivity", ["Normal", "Low", "High"], prefs.sensitivity),
            ("Amount", ["−12 dB", "−6 dB", "−24 dB"], prefs.amount),
            ("Speed", ["Normal", "Fast", "Slow"], prefs.speed),
        ]
        .into_iter()
        .enumerate()
        {
            let mut line = row().gap(px(6.)).child(txt(label).flex_1());
            for (i, name) in values.into_iter().enumerate() {
                line = line.child(tap(
                    cx,
                    format!("duck-setting-{n}-{i}"),
                    row()
                        .w(px(90.))
                        .h(px(32.))
                        .justify_center()
                        .rounded(px(7.))
                        .bg(rgb(if current == i { PURPLE } else { BG }))
                        .text_color(rgb(if current == i { INK } else { TEXT }))
                        .hover(|d| d.bg(rgb(HOVER)).text_color(rgb(TEXT)))
                        .child(name),
                    move |v, _, _| {
                        let s = &mut v.s.w.profile.duck_settings;
                        match n {
                            0 => s.sensitivity = i,
                            1 => s.amount = i,
                            _ => s.speed = i,
                        }
                        v.change_levels()
                    },
                ));
            }
            fields = fields.child(line);
        }
        fields.child(note("These settings apply to all ducking rules. Right-click a mixer send to choose which channels lower it."))
    }

    fn change_duck(&mut self, i: usize, j: usize, edit: impl FnOnce(&mut DuckRoute)) {
        let channel = &mut self.s.w.profile.channels[i];
        channel.ducking.resize(channel.sends.len(), None);
        let rule = channel.ducking[j].get_or_insert_with(|| DuckRoute {
            enabled: true,
            triggers: Vec::new(),
        });
        edit(rule);
        self.change_levels()
    }

    pub fn ducking(&self, i: usize, j: usize, cx: &Cx) -> Div {
        let p = self.s.p();
        let c = &p.channels[i];
        let rule = c.ducking.get(j).and_then(Option::as_ref);
        let active = rule.is_some_and(|r| r.enabled && !r.triggers.is_empty());
        let mut form=col().gap(px(10.))
            .child(section(format!("{}  →  {}", c.bus.name, p.mixes[j].name)))
            .child(note("Lower this send when any selected channel is audible. Muted inputs will not trigger ducking."));
        if c.sends[j].is_none() {
            form = form.child(
                note("Connect this route in the mixer to hear the result.").text_color(rgb(AMBER)),
            );
        }
        if let Some(rule) = rule.filter(|r| !r.triggers.is_empty()) {
            let count = rule.triggers.len();
            form = form.child(toggle(
                cx,
                format!("Ducking · {count} selected"),
                active,
                move |v, _, _| v.change_duck(i, j, |r| r.enabled = !active),
            ));
        }
        let all =
            p.channels.len() > 1 && rule.is_some_and(|r| r.triggers.len() + 1 == p.channels.len());
        let mut list = card().child(
            row()
                .child(section("Trigger channels"))
                .child(space())
                .child(action(
                    cx,
                    if all { "Clear all" } else { "Select all" },
                    "",
                    false,
                    move |v, _, _| {
                        let ids =
                            v.s.p()
                                .channels
                                .iter()
                                .enumerate()
                                .filter(|(k, _)| !all && *k != i)
                                .map(|(_, c)| c.uid.clone())
                                .collect();
                        v.change_duck(i, j, |r| {
                            r.triggers = ids;
                            r.enabled = true;
                        })
                    },
                )),
        );
        for (k, key) in p.channels.iter().enumerate().filter(|(k, _)| *k != i) {
            let selected = rule.is_some_and(|r| r.triggers.contains(&key.uid));
            let uid = key.uid.clone();
            list = list.child(option(
                cx,
                format!("trigger-{k}"),
                key.bus.name.clone(),
                if selected { "Selected" } else { "" },
                selected,
                move |v, _, _| {
                    v.change_duck(i, j, |r| {
                        if selected {
                            r.triggers.retain(|id| id != &uid)
                        } else {
                            r.triggers.push(uid.clone());
                            r.enabled = true;
                        }
                    })
                },
            ));
        }
        form.child(list)
            .child(section("Ducking settings"))
            .child(self.duck_settings(cx))
    }
}
