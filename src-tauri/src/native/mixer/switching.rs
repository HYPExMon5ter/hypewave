//! Monitor selection routes a single output independently of fixed mix outputs.
use super::*;

pub(super) fn shade(cx: &Cx) -> Div {
    let dismiss = |v: &mut Mixer, _: &gpui::MouseDownEvent, _: &mut Window, cx: &mut Cx| {
        cx.stop_propagation();
        v.menu = None;
        cx.notify();
    };
    div()
        .absolute()
        .inset_0()
        .occlude()
        .on_mouse_down(MouseButton::Left, cx.listener(dismiss))
        .on_mouse_down(MouseButton::Right, cx.listener(dismiss))
}

pub(super) fn popup() -> Div {
    col()
        .absolute()
        .bg(rgb(0x302b3e))
        .rounded(px(11.))
        .border_1()
        .border_color(rgb(LINE))
        .shadow_lg()
        .p(px(7.))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
}

fn owner(p: &Profile, id: &str) -> Option<usize> {
    p.mixes
        .iter()
        .position(|m| m.devices.iter().any(|d| d.id == id))
}

/// Outputs that refused to open. Each failure doubles the pause before the
/// next automatic try, so a device another app holds is not retried forever.
#[derive(Default)]
pub struct Retries(Vec<(String, Instant, Duration)>);
impl Retries {
    const FIRST: Duration = Duration::from_secs(5);
    const LONGEST: Duration = Duration::from_secs(600);

    fn ready(&self, id: &str, now: Instant) -> bool {
        !self.0.iter().any(|(held, due, _)| held == id && now < *due)
    }
    /// Count a try as failed until `opened` says otherwise.
    fn started(&mut self, id: &str, now: Instant) {
        if let Some((_, due, pause)) = self.0.iter_mut().find(|(held, ..)| held == id) {
            *pause = (*pause * 2).min(Self::LONGEST);
            *due = now + *pause;
        } else {
            self.0.push((id.into(), now + Self::FIRST, Self::FIRST));
        }
    }
    fn opened(&mut self, id: &str) {
        self.0.retain(|(held, ..)| held != id)
    }
}

/// Pseudo-ID for retrying devices that are listed but failed.
const FAILED_DEVICES: &str = "\0failed devices";

impl Mixer {
    /// Watch the device list while Smart Switch is on, or while a device the
    /// mixer uses is missing or failed. Reopen audio when such a device comes
    /// back, and follow the output priorities.
    pub fn devices_tick(&mut self, cx: &mut Cx) {
        let idle = |v: &Self| v.busy.is_empty() && v.editing.is_none() && !v.check.recording();
        let switching = |v: &Self| v.s.p().smart_switch_enabled && !v.s.p().smart_switch.is_empty();
        // Forget earlier failures only once audio has stayed healthy past the
        // current pause. A device that fails again soon after reopening keeps
        // its growing pause instead of being retried every scan.
        if self.s.status.device_faults.is_empty()
            && self.output_retries.ready(FAILED_DEVICES, Instant::now())
        {
            self.output_retries.opened(FAILED_DEVICES);
        }
        let recovering = |v: &Self| {
            !v.s.simulated && (!v.s.status.device_faults.is_empty() || !v.s.unopened.is_empty())
        };
        if !idle(self)
            || !(switching(self) || recovering(self))
            || self.output_scan
            || Instant::now() < self.outputs_due
        {
            return;
        }
        self.output_scan = true;
        let scan = cx.background_spawn(async { hypewave::audio::hardware() });
        cx.spawn(async move |this, cx| {
            let result = scan.await;
            let _ = this.update(cx, |v, cx| {
                v.output_scan = false;
                v.outputs_due = Instant::now() + Duration::from_secs(3);
                if !result.warnings.is_empty() || !idle(v) || v.drag.is_some() {
                    return;
                }
                if recovering(v) {
                    let returned = v.s.returned(&result);
                    // A device can also fail and return between two scans.
                    // Reopening cannot help one that another app holds, so
                    // retry those with a growing pause.
                    let now = Instant::now();
                    let retry = !v.s.status.device_faults.is_empty()
                        && v.output_retries.ready(FAILED_DEVICES, now);
                    if returned || retry {
                        if !returned {
                            v.output_retries.started(FAILED_DEVICES, now);
                        }
                        v.refresh(cx);
                        return;
                    }
                }
                if !switching(v) {
                    return;
                }
                if v.s.inventory.outputs != result.outputs {
                    v.s.inventory.outputs = result.outputs;
                    // A device that just arrived deserves a fresh try.
                    v.output_retries = Retries::default();
                    cx.notify();
                }
                v.follow_priorities(cx);
            });
        })
        .detach()
    }
    fn follow_priorities(&mut self, cx: &mut Cx) {
        let now = Instant::now();
        let p = self.s.p();
        let preferred = p
            .preferred_output(&self.s.inventory, |id| self.output_retries.ready(id, now))
            .cloned();
        let current = p.monitor.as_ref().map(|d| d.id.as_str());
        let change = match &preferred {
            // The same device also needs opening again after a quick reconnect.
            Some(d) => current != Some(&d.id) || self.s.output_failed(&d.id),
            // Every connected priority may only be waiting for its next try.
            None => current.is_some_and(|id| !available(&self.s.inventory, id, true)),
        };
        if !change {
            return;
        }
        let mut next = p.clone();
        let id = preferred.as_ref().map(|d| d.id.clone());
        next.monitor = preferred;
        if let Some(id) = &id {
            self.output_retries.started(id, now);
        }
        self.work(
            "Switching output…",
            cx,
            move |s| s.apply(next, Edit::Outputs),
            move |v, _, _| {
                if let Some(id) = id {
                    v.output_retries.opened(&id);
                }
                v.changed()
            },
        );
    }

    pub(super) fn dropdown(&self, menu: Menu, narrow: bool, cx: &Cx) -> Div {
        let p = self.s.p();
        let listening = menu == Menu::Listen;
        let right = if listening {
            if narrow {
                318.
            } else {
                373.
            }
        } else {
            140.
        };
        let base = popup()
            .top(px(96.))
            .right(px(right))
            .w(px(if menu == Menu::SmartSwitch {
                375.
            } else {
                315.
            }));
        if menu == Menu::SmartSwitch {
            return shade(cx).child(base.child(self.priority_list(cx)));
        }
        let mut list = col()
            .id("listen-options")
            .max_h(px(if listening { 332. } else { 297. }))
            .overflow_y_scroll()
            .gap(px(3.));
        list = list.child(option(
            cx,
            "Stop monitoring",
            "None",
            "",
            p.monitor.is_none() && !p.smart_switch_enabled,
            |v, _, cx| v.select_monitor(v.s.p().listen, None, cx),
        ));
        if listening {
            for (i, mix) in p.mixes.iter().enumerate() {
                list = list.child(option(
                    cx,
                    format!("Listen to {}", mix.name),
                    mix.name.clone(),
                    "",
                    p.listen == i && p.monitor.is_some(),
                    move |v, _, cx| v.listen_to(i, cx),
                ));
            }
        } else {
            for d in &self.s.inventory.outputs {
                let choice = d.clone();
                let attached = owner(p, &choice.id);
                let hint = attached
                    .map(|o| format!("Move from {}", p.mixes[o].name))
                    .or_else(|| {
                        p.smart_switch
                            .iter()
                            .position(|x| x.id == choice.id)
                            .map(|i| format!("Priority {}", i + 1))
                    })
                    .unwrap_or_default();
                let selected = p.monitor.as_ref().is_some_and(|m| m.id == d.id);
                list = list.child(option(
                    cx,
                    format!("Select output {}", d.id),
                    d.name.clone(),
                    hint,
                    selected,
                    move |v, _, cx| v.select_monitor(v.s.p().listen, Some(choice.clone()), cx),
                ));
            }
        }
        shade(cx).child(base.child(list).when(!listening, |d| {
            d.when(p.monitor.is_some(), |d| {
                d.child(self.device_fader(p.listen, p.mixes[p.listen].devices.len(), cx))
            })
            .child(
                row()
                    .pt(px(5.))
                    .mt(px(5.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(option(
                        cx,
                        "Configure Smart Switch",
                        "Smart Switch",
                        if !p.smart_switch_enabled {
                            "Off".into()
                        } else {
                            format!("{} devices", p.smart_switch.len())
                        },
                        false,
                        |v, _, _| v.menu = Some(Menu::SmartSwitch),
                    )),
            )
        }))
    }

    pub(crate) fn select_monitor(&mut self, mix: usize, device: Option<Device>, cx: &mut Cx) {
        self.menu = None;
        self.work(
            "Switching output…",
            cx,
            move |s| s.output(mix, device),
            |v, _, _| v.changed(),
        );
    }

    pub(crate) fn listen_to(&mut self, mix: usize, cx: &mut Cx) {
        let mut next = self.s.p().clone();
        if mix >= next.mixes.len() {
            return;
        }
        next.listen = mix;
        if next.monitor.is_none() {
            // Remember the requested mix while the user chooses the missing output.
            self.s.w.profile.listen = mix;
            self.changed();
            self.menu = Some(Menu::Monitor);
        } else {
            self.menu = None;
            self.edit(next, Edit::Outputs, cx);
        }
    }

    fn set_priority(&mut self, devices: Vec<Device>, cx: &mut Cx) {
        let mut next = self.s.p().clone();
        next.smart_switch_enabled =
            !devices.is_empty() && (next.smart_switch_enabled || next.smart_switch.is_empty());
        next.smart_switch = devices;
        next.select_smart_output(&self.s.inventory);
        self.edit(next, Edit::Outputs, cx)
    }

    fn priority_list(&self, cx: &Cx) -> Div {
        let p = self.s.p();
        let mut list = col()
            .id("priority-list")
            .gap(px(4.))
            .max_h(px(276.))
            .overflow_y_scroll();
        for (i, d) in p.smart_switch.iter().enumerate() {
            let live = p.monitor.as_ref().is_some_and(|m| m.id == d.id);
            let online = available(&self.s.inventory, &d.id, true);
            let mut entry = row()
                .h(px(50.))
                .flex_shrink_0()
                .px(px(7.))
                .gap(px(4.))
                .rounded(px(8.))
                .bg(rgb(if live { 0x46395e } else { VOID }))
                .child(small(format!("{}.", i + 1)))
                .child(
                    col().flex_1().child(txt(d.name.clone())).child(
                        small(if !online {
                            "Offline"
                        } else if live {
                            "Listening"
                        } else {
                            "Available"
                        })
                        .text_color(rgb(if !online {
                            AMBER
                        } else if live {
                            MINT
                        } else {
                            DIM
                        })),
                    ),
                );
            for (glyph, direction, shift) in [("arrow-up", "up", -1), ("arrow-down", "down", 1)] {
                if let Some(j) = i
                    .checked_add_signed(shift)
                    .filter(|j| *j < p.smart_switch.len())
                {
                    entry = entry.child(tool(
                        cx,
                        format!("Move {} {direction}", d.name),
                        glyph,
                        move |v, _, cx| {
                            let mut order = v.s.p().smart_switch.clone();
                            order.swap(i, j);
                            v.set_priority(order, cx)
                        },
                    ));
                }
            }
            list = list.child(entry.child(tool(
                cx,
                format!("Remove {} from Smart Switch", d.name),
                "x",
                move |v, _, cx| {
                    let mut order = v.s.p().smart_switch.clone();
                    order.remove(i);
                    v.set_priority(order, cx)
                },
            )));
        }
        list = list.child(section("Add output"));
        let mut any = false;
        for d in &self.s.inventory.outputs {
            if owner(p, &d.id).is_some() || p.smart_switch.iter().any(|m| m.id == d.id) {
                continue;
            }
            any = true;
            let choice = d.clone();
            list = list.child(option(
                cx,
                format!("Add {} to Smart Switch", d.id),
                d.name.clone(),
                "",
                false,
                move |v, _, cx| {
                    let mut priority = v.s.p().smart_switch.clone();
                    priority.push(choice.clone());
                    v.set_priority(priority, cx);
                },
            ));
        }
        if !any {
            list = list.child(note(
                "No more outputs available. Remove a fixed output from its mix to use it here.",
            ));
        }
        let mut header = row()
            .gap(px(8.))
            .child(tool(cx, "Back to outputs", "chevron-left", |v, _, _| {
                v.menu = Some(Menu::Monitor)
            }))
            .child(bold("Smart Switch"))
            .child(space());
        if !p.smart_switch.is_empty() {
            let label = if p.smart_switch_enabled {
                "Turn off"
            } else {
                "Turn on"
            };
            header = header.child(action(
                cx,
                label,
                "power",
                !p.smart_switch_enabled,
                |v, _, cx| {
                    let mut next = v.s.p().clone();
                    next.smart_switch_enabled = !next.smart_switch_enabled;
                    next.select_smart_output(&v.s.inventory);
                    v.edit(next, Edit::Outputs, cx)
                },
            ));
        }
        col().gap(px(7.)).child(header)
            .child(note("Play the first available output. Selecting one manually turns off Smart Switch and keeps this order."))
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoint_levels_survive_monitor_failover_and_profile_round_trip() {
        let mut s = Studio::default();
        s.simulated = true;
        let a = device("analog", "Headphones");
        let b = device("usb", "Headphones");
        s.inventory.outputs = vec![b.clone()];
        s.w.profile.smart_switch = vec![a.clone(), b.clone()];
        s.w.profile.smart_switch_enabled = true;
        assert!(s.w.profile.select_smart_output(&s.inventory));
        assert_eq!(s.p().monitor.as_ref().unwrap().id, b.id);
        let mut quiet = level(0.37);
        quiet.mute = true;
        s.set_device_level(&b.id, quiet).unwrap();
        s.inventory.outputs.push(a.clone());
        assert!(s.w.profile.select_smart_output(&s.inventory));
        assert_eq!(s.p().monitor.as_ref().unwrap().id, a.id);
        assert_eq!(s.p().device_level(&a.id), level(1.));
        let json = serde_json::to_vec(s.p()).unwrap();
        let mut next: Profile = serde_json::from_slice(&json).unwrap();
        assert_eq!(next.device_level(&b.id), quiet);
        next.smart_switch_enabled = false;
        s.inventory.outputs.pop();
        assert!(!next.select_smart_output(&s.inventory));
        assert_eq!(next.smart_switch.len(), 2);
        next.smart_switch_enabled = true;
        assert!(next.select_smart_output(&s.inventory));
        assert_eq!(next.monitor.as_ref().unwrap().id, b.id);
        assert_eq!(next.device_level(&b.id), quiet);
        next.validate().unwrap();
    }

    #[test]
    fn an_output_that_will_not_open_yields_to_the_next_priority() {
        let p = Profile {
            smart_switch: vec![device("held", "Held"), device("free", "Free")],
            ..Default::default()
        };
        let inventory = hypewave::audio::Inventory {
            outputs: p.smart_switch.clone(),
            ..Default::default()
        };
        let mut retries = Retries::default();
        let now = Instant::now();
        let pick = |retries: &Retries, at: Instant| {
            p.preferred_output(&inventory, |id| retries.ready(id, at))
                .map(|d| d.id.clone())
                .unwrap()
        };
        assert_eq!(pick(&retries, now), "held");
        retries.started("held", now);
        assert_eq!(pick(&retries, now), "free");
        let later = now + Retries::FIRST;
        assert_eq!(pick(&retries, later), "held");
        retries.started("held", later);
        assert_eq!(pick(&retries, later + Retries::FIRST), "free");
        retries.opened("held");
        assert_eq!(pick(&retries, later), "held");
    }

    #[test]
    fn no_monitor_priority_can_steal_a_fixed_output() {
        let mut s = Studio::default();
        let d = device("stream", "Broadcast");
        s.inventory.outputs.push(d.clone());
        let p = &mut s.w.profile;
        p.smart_switch_enabled = true;
        p.smart_switch.push(d.clone());
        p.mixes[1].devices.push(d);
        assert!(!p.select_smart_output(&s.inventory));
        assert!(p.monitor.is_none());
        assert!(p.validate().is_ok());
        p.device_levels.insert("stream".into(), level(1.01));
        assert!(p.validate().is_err());
    }
    #[test]
    fn manual_monitor_moves_only_the_requested_output_and_preserves_priority() {
        let mut s = Studio::default();
        s.simulated = true;
        let phones = device("phones", "Headphones");
        let stream = device("stream", "Broadcast");
        s.inventory.outputs = vec![phones.clone(), stream.clone()];
        s.w.profile.smart_switch = vec![phones.clone()];
        s.w.profile.smart_switch_enabled = true;
        s.w.profile.mixes[1].devices = vec![phones.clone(), stream.clone()];
        s.output(0, Some(phones)).unwrap();
        assert!(!s.p().smart_switch_enabled);
        assert_eq!(s.p().smart_switch.len(), 1);
        assert_eq!(s.p().outputs(0).next().unwrap().id, "phones");
        assert_eq!(s.p().mixes[1].devices.len(), 1);
        assert_eq!(s.p().mixes[1].devices[0].id, stream.id);
        s.output(0, None).unwrap();
        assert_eq!(s.p().outputs(0).count(), 0);
    }
}
