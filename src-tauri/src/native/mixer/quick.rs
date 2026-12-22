//! Mixer context actions and drag ordering share the same route identities.
use super::switching::{popup, shade};
use super::*;

fn moved_index(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}

fn relocate<T>(items: &mut Vec<T>, from: usize, to: usize) {
    let item = items.remove(from);
    items.insert(to, item);
}

fn reorder(p: &mut Profile, output: bool, from: usize, to: usize) {
    if output {
        relocate(&mut p.mixes, from, to);
        for channel in &mut p.channels {
            relocate(&mut channel.sends, from, to);
            // Older profiles can omit trailing, unconfigured ducking entries.
            if !channel.ducking.is_empty() {
                channel.ducking.resize(channel.sends.len(), None);
                relocate(&mut channel.ducking, from, to);
            }
        }
        p.listen = moved_index(p.listen, from, to);
    } else {
        relocate(&mut p.channels, from, to);
    }
}

#[derive(Clone)]
struct BusDrag {
    mix: bool,
    index: usize,
    name: String,
    kind: String,
}

impl Render for BusDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        row()
            .gap(px(8.))
            .p(px(9.))
            .bg(rgb(HEAD))
            .text_color(rgb(TEXT))
            .rounded(px(9.))
            .border_1()
            .border_color(rgb(PURPLE))
            .shadow_lg()
            .child(icon("grip-vertical", 15., DIM))
            .child(tile(&self.kind, 28., self.mix))
            .child(bold(self.name.clone()).max_w(px(210.)))
    }
}

pub(super) fn reorderable(
    button: Stateful<Div>,
    mix: bool,
    index: usize,
    bus: &Bus,
    cx: &Cx,
) -> Stateful<Div> {
    let origin = BusDrag {
        mix,
        index,
        name: bus.name.clone(),
        kind: bus.kind.clone(),
    };
    button
        .tooltip(hint(format!(
            "{} · Drag to reorder or right-click for options",
            bus.name
        )))
        .on_drag(origin, |info, _, _, cx| cx.new(|_| info.clone()))
        .drag_over::<BusDrag>(move |style, drag, _, _| {
            if mix != drag.mix || drag.index == index {
                return style;
            }
            // Highlight the exact insertion edge. The destination is the final index.
            let style = style.border_color(rgb(PURPLE));
            match (mix, drag.index < index) {
                (true, true) => style.border_r_2(),
                (true, false) => style.border_l_2(),
                (false, true) => style.border_b_2(),
                (false, false) => style.border_t_2(),
            }
        })
        .on_drop(cx.listener(move |v, drag: &BusDrag, _, cx| {
            if drag.mix == mix {
                v.move_bus(mix, drag.index, index, cx);
            }
        }))
}

pub(super) fn context<T: InteractiveElement>(cell: T, route: Route, cx: &Cx) -> T {
    cell.on_mouse_down(
        MouseButton::Right,
        cx.listener(move |v, e: &gpui::MouseDownEvent, _, cx| {
            cx.stop_propagation();
            v.route_popup(route, e.position, cx);
        }),
    )
    .on_key_down(cx.listener(move |v, e: &gpui::KeyDownEvent, w, cx| {
        if e.keystroke.key == "f10" && e.keystroke.modifiers.shift {
            cx.stop_propagation();
            v.route_popup(route, w.mouse_position(), cx);
        }
    }))
}

#[derive(Clone, Copy)]
enum Quick {
    Open(Panel),
    Listen(usize),
    Trace(Trace),
    Route(usize, usize),
    Move(bool, usize, usize),
    Reset,
    Toggle,
    Sliders,
}

impl Mixer {
    fn move_bus(&mut self, mix: bool, from: usize, to: usize, cx: &mut Cx) {
        let p = self.s.p();
        let count = if mix { p.mixes.len() } else { p.channels.len() };
        if from == to || from >= count || to >= count || !self.busy.is_empty() {
            return;
        }
        let mut next = p.clone();
        reorder(&mut next, mix, from, to);
        self.work(
            "Reordering…",
            cx,
            move |s| s.apply(next, Edit::Layout),
            move |v, _, _| {
                if mix {
                    v.compact_mix = v.compact_mix.map(|i| moved_index(i, from, to));
                } else {
                    v.selected = moved_index(v.selected, from, to);
                }
                v.flow_trace = None;
                v.changed()
            },
        );
    }

    fn route_popup(&mut self, route: Route, pt: gpui::Point<gpui::Pixels>, cx: &mut Cx) {
        if !self.busy.is_empty() || self.panel.is_some() {
            return;
        }
        self.drag = None;
        self.menu = Some(Menu::Route(
            route,
            f32::from(pt.x) as i32,
            f32::from(pt.y) as i32,
        ));
        cx.notify()
    }

    fn perform_quick(&mut self, route: Route, action: Quick, cx: &mut Cx) {
        self.menu = None;
        match action {
            Quick::Open(panel) => self.open(panel),
            Quick::Listen(i) => self.listen_to(i, cx),
            Quick::Trace(node) => {
                self.navigate(Page::Flow);
                self.flow_trace = Some(node);
                self.flow_issues = false;
            }
            Quick::Route(i, j) => self.toggle_route(i, j),
            Quick::Move(mix, from, to) => self.move_bus(mix, from, to, cx),
            Quick::Toggle | Quick::Reset => {
                if let Some(l) = self.s.w.profile.route(route) {
                    if matches!(action, Quick::Toggle) {
                        l.mute = !l.mute
                    } else {
                        l.gain = 1.;
                    }
                    self.change_levels()
                }
            }
            Quick::Sliders => {
                self.s.w.profile.hide_sliders = !self.s.p().hide_sliders;
                self.changed()
            }
        }
    }

    pub(super) fn route_menu(&self, r: Route, x: i32, y: i32, w: &Window, cx: &Cx) -> Div {
        let p = self.s.p();
        let mut actions = Vec::new();
        let level = match r {
            Route::Send(i, j) => {
                let Some(send) = p.channels.get(i).and_then(|c| c.sends.get(j)) else {
                    return shade(cx);
                };
                actions.push(if send.is_some() {
                    ("Remove from mix", "link-2-off", Quick::Route(i, j))
                } else {
                    ("Add to mix", "plus", Quick::Route(i, j))
                });
                *send
            }
            Route::Channel(i) => p.channels.get(i).map(|c| c.bus.level),
            Route::Master(j) => p.mixes.get(j).map(|m| m.level),
        };
        if let Some(l) = level {
            actions.push(if l.mute {
                ("Unmute", "volume-2", Quick::Toggle)
            } else {
                ("Mute", "volume-x", Quick::Toggle)
            });
            actions.push(("Reset volume to 0 dB", "undo-2", Quick::Reset));
        } else if !matches!(r, Route::Send(..)) {
            return shade(cx);
        }
        match r {
            Route::Channel(i) | Route::Master(i) => {
                let out = matches!(r, Route::Master(_));
                let count = if out { p.mixes.len() } else { p.channels.len() };
                if out {
                    actions.push(("Edit mix and outputs", "pencil", Quick::Open(Panel::Mix(i))));
                    actions.push(("Listen to this mix", "headphones", Quick::Listen(i)));
                    actions.push((
                        "Show in Audio Flow",
                        "workflow",
                        Quick::Trace(Trace::Mix(i)),
                    ));
                } else {
                    actions.push((
                        "Edit channel",
                        "pencil",
                        Quick::Open(Panel::Channel(i, false)),
                    ));
                    actions.push(("Add source", "plus", Quick::Open(Panel::Source(i))));
                    actions.push((
                        "Audio effects",
                        "audio-waveform",
                        Quick::Open(Panel::Channel(i, true)),
                    ));
                    actions.push((
                        "Show in Audio Flow",
                        "workflow",
                        Quick::Trace(Trace::Channel(i)),
                    ));
                }
                if i > 0 {
                    actions.push((
                        if out { "Move left" } else { "Move up" },
                        if out { "chevron-left" } else { "arrow-up" },
                        Quick::Move(out, i, i - 1),
                    ));
                }
                if i + 1 < count {
                    actions.push((
                        if out { "Move right" } else { "Move down" },
                        if out { "chevron-right" } else { "arrow-down" },
                        Quick::Move(out, i, i + 1),
                    ));
                }
                if count > 1 {
                    actions.push((
                        if out {
                            "Remove mix…"
                        } else {
                            "Remove channel…"
                        },
                        "trash-2",
                        Quick::Open(Panel::Remove(out, i)),
                    ));
                }
            }
            Route::Send(i, j) => {
                if level.is_some() {
                    actions.push(("Ducking", "audio-lines", Quick::Open(Panel::Ducking(i, j))));
                }
                actions.push((
                    "Channel effects",
                    "audio-waveform",
                    Quick::Open(Panel::Channel(i, true)),
                ));
                actions.push(("Edit mix and outputs", "pencil", Quick::Open(Panel::Mix(j))));
                actions.push((
                    "Show in Audio Flow",
                    "workflow",
                    Quick::Trace(Trace::Channel(i)),
                ));
            }
        }
        actions.push((
            if p.hide_sliders {
                "Always show sliders"
            } else {
                "Show sliders on hover"
            },
            "sliders-horizontal",
            Quick::Sliders,
        ));
        let width = 245.;
        let height = actions.len() as f32 * 32. + 17. + if level.is_some() { 38. } else { 0. };
        let bounds = w.viewport_size();
        let x = (x as f32 - 14.).clamp(7., (f32::from(bounds.width) - width - 7.).max(7.));
        let y = (y as f32 + 6.).clamp(40., (f32::from(bounds.height) - height - 7.).max(40.));
        let mut menu = popup().w(px(width)).top(px(y)).left(px(x));
        for (label, glyph, command) in actions {
            let tint = if glyph == "trash-2" { RED } else { TEXT };
            menu = menu.child(tap(
                cx,
                label,
                row()
                    .h(px(32.))
                    .rounded(px(6.))
                    .px(px(10.))
                    .gap(px(10.))
                    .hover(|d| d.bg(rgb(HOVER)))
                    .child(icon(glyph, 15., tint))
                    .child(txt(label).text_color(rgb(tint))),
                move |v, _, cx| v.perform_quick(r, command, cx),
            ));
        }
        if let Some(l) = level {
            menu = menu.child(
                row()
                    .h(px(38.))
                    .px(px(10.))
                    .gap(px(14.))
                    .child(self.slider(
                        cx,
                        Slider::Level(r),
                        l.gain / 1.5,
                        Some(Meter::SILENT),
                        l.mute,
                    ))
                    .child(small(db(l.gain)).w(px(64.))),
            );
        }
        shade(cx).child(menu)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moving_mix_preserves_every_send_and_monitor() {
        let mut p = Profile {
            monitor: Some(device("phones", "Headphones")),
            listen: 2,
            ..Profile::default()
        };
        p.channels[0].sends[2].as_mut().unwrap().mute = true;
        let trigger = p.channels[0].uid.clone();
        p.channels[1].ducking[2] = Some(DuckRoute {
            enabled: true,
            triggers: vec![trigger],
        });
        let before = p.clone();
        reorder(&mut p, true, 2, 0);
        assert_eq!(p.listen, 0);
        assert_eq!(p.mixes[0].name, before.mixes[2].name);
        assert_eq!(p.outputs(0).next().unwrap().id, "phones");
        assert!(p.channels[1].ducking[0] == before.channels[1].ducking[2]);
        for (current, previous) in p.channels.iter().zip(&before.channels) {
            assert!(current.sends[0] == previous.sends[2]);
            assert!(current.sends[1..3] == previous.sends[0..2]);
        }
        reorder(&mut p, true, 0, 2);
        assert!(p == before);
    }
    #[test]
    fn moving_source_retains_its_identity_and_monitor() {
        let mut p = Profile::default();
        let original = p.clone();
        reorder(&mut p, false, 0, 4);
        assert!(p.channels[4] == original.channels[0]);
        assert_eq!(p.listen, original.listen);
        reorder(&mut p, false, 4, 0);
        assert!(p == original)
    }
    #[test]
    fn neighboring_selection_follows_reordered_item() {
        assert_eq!(moved_index(2, 0, 3), 1);
        assert_eq!(moved_index(2, 3, 0), 3);
        assert_eq!(moved_index(2, 1, 0), 2);
    }
}
