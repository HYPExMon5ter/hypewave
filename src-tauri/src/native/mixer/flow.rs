//! Trace only paths through the selected point. Sibling sends of a highlighted
//! channel must not light up when tracing backward from just one mix.
use super::*;

const CARD_HEIGHT: f32 = 54.;
const SPACING: f32 = 8.;
const PITCH: f32 = CARD_HEIGHT + SPACING;
const CONNECTOR: f32 = 48.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trace {
    Input(usize, usize),
    Receive(usize),
    Channel(usize),
    Mix(usize),
    Output(usize, usize),
    Send(usize),
}

impl Trace {
    fn channel(self) -> Option<usize> {
        match self {
            Self::Input(i, _) | Self::Receive(i) | Self::Channel(i) => Some(i),
            _ => None,
        }
    }
    fn mix(self) -> Option<usize> {
        match self {
            Self::Output(j, _) | Self::Send(j) | Self::Mix(j) => Some(j),
            _ => None,
        }
    }
    fn valid(self, s: &Studio, peers: &peers::PeerUi) -> bool {
        let p = s.p();
        match self {
            Self::Channel(i) => i < p.channels.len(),
            Self::Mix(j) => j < p.mixes.len(),
            Self::Receive(i) => {
                i < p.channels.len() && peers.path(false).is_some_and(|r| r.index == i)
            }
            Self::Send(j) => j < p.mixes.len() && peers.path(true).is_some_and(|r| r.index == j),
            Self::Input(i, k) => p
                .channels
                .get(i)
                .is_some_and(|c| k < c.bus.devices.len() + s.detected.get(i).map_or(0, Vec::len)),
            Self::Output(j, k) => j < p.mixes.len() && k < p.outputs(j).count(),
        }
    }
    fn related(self, other: Self, p: &Profile) -> bool {
        match (self, other) {
            (Self::Input(..) | Self::Receive(_), Self::Input(..) | Self::Receive(_))
            | (Self::Output(..) | Self::Send(_), Self::Output(..) | Self::Send(_)) => self == other,
            _ => match (
                self.channel().or(other.channel()),
                self.mix().or(other.mix()),
            ) {
                (Some(i), Some(j)) => p.channels[i].sends[j].is_some(),
                (Some(_), None) => self.channel() == other.channel(),
                (None, Some(_)) => self.mix() == other.mix(),
                (None, None) => false,
            },
        }
    }
}

// Batch the curves by stroke, keeping selected paths above the dimmed graph.
#[derive(Default)]
struct Connections([Vec<(usize, usize)>; 4]);
impl Connections {
    fn link(
        &mut self,
        from: usize,
        to: usize,
        selected: Option<Trace>,
        on_path: bool,
        muted: bool,
    ) {
        let layer = if selected.is_some() && !on_path {
            0
        } else if muted {
            3
        } else if selected.is_some() {
            2
        } else {
            1
        };
        self.0[layer].push((from, to));
    }
    fn draw(self) -> impl IntoElement {
        gpui::canvas(
            |_, _, _| (),
            move |bounds, _, w, _| {
                let x = bounds.center().x;
                for (edges, (color, width)) in
                    self.0
                        .iter()
                        .zip([(0x393447, 1.), (0x786699, 1.6), (MINT, 2.3), (RED, 1.8)])
                {
                    if edges.is_empty() {
                        continue;
                    }
                    let mut curves = gpui::PathBuilder::stroke(px(width));
                    let middle = |n: usize| bounds.top() + px(CARD_HEIGHT / 2. + n as f32 * PITCH);
                    for &(from, to) in edges {
                        let a = middle(from);
                        let b = middle(to);
                        curves.move_to(gpui::point(bounds.left(), a));
                        curves.cubic_bezier_to(
                            gpui::point(bounds.right(), b),
                            gpui::point(x, a),
                            gpui::point(x, b),
                        );
                    }
                    if let Ok(path) = curves.build() {
                        w.paint_path(path, rgb(color))
                    }
                }
            },
        )
        .w(px(CONNECTOR))
        .h_full()
        .flex_shrink_0()
    }
}

struct Node<'a> {
    point: Trace,
    kind: &'a str,
    name: &'a str,
    detail: String,
    tint: u32,
}

// Scanning the collapsed issue count only visits the data. Allocate labels
// when actually displaying the panel, not on every audio meter refresh.
fn visit_issues(
    s: &Studio,
    peers: &peers::PeerUi,
    mut emit: impl FnMut(Trace, std::fmt::Arguments<'_>),
) {
    let p = s.p();
    if let Some(r) = peers.path(false).filter(|r| r.muted) {
        emit(
            Trace::Receive(r.index),
            format_args!("Network receiver is muted"),
        );
    }
    if let Some(r) = peers.path(true).filter(|r| r.muted) {
        let message = if r.feedback {
            "Network send is silenced to prevent feedback"
        } else {
            "Network sender is muted"
        };
        emit(Trace::Send(r.index), format_args!("{message}"));
    }
    for (i, c) in p.channels.iter().enumerate() {
        let name = &c.bus.name;
        if c.bus.level.mute {
            emit(Trace::Channel(i), format_args!("{name} is muted"));
        }
        if c.sends.iter().all(Option::is_none) {
            emit(Trace::Channel(i), format_args!("{name} is in no mixes"));
        }
        for (k, d) in c.bus.devices.iter().enumerate() {
            if !available(&s.inventory, &d.id, false) {
                emit(
                    Trace::Input(i, k),
                    format_args!("{} is unavailable on {name}", d.name),
                );
            }
        }
        for (j, send) in c.sends.iter().enumerate() {
            if send.is_some_and(|l| l.mute) {
                emit(
                    Trace::Mix(j),
                    format_args!("{name} is muted in {}", p.mixes[j].name),
                );
            }
        }
    }
    for (j, m) in p.mixes.iter().enumerate() {
        if m.level.mute {
            emit(Trace::Mix(j), format_args!("{} is muted", m.name));
        }
        for (k, d) in p.outputs(j).enumerate() {
            if !available(&s.inventory, &d.id, true) {
                emit(
                    Trace::Output(j, k),
                    format_args!("{} is unavailable on {}", d.name, m.name),
                );
            }
            if p.device_level(&d.id).mute {
                emit(
                    Trace::Output(j, k),
                    format_args!("{} is muted on {}", d.name, m.name),
                );
            }
        }
    }
}

fn issues(s: &Studio, peers: &peers::PeerUi) -> Vec<(Trace, String)> {
    let mut items = Vec::new();
    visit_issues(s, peers, |point, label| {
        items.push((point, label.to_string()))
    });
    items
}

impl Mixer {
    pub(super) fn flow_tools(&self, cx: &Cx) -> Div {
        let mut count = 0;
        visit_issues(&self.s, &self.peers, |_, _| count += 1);
        row()
            .gap(px(9.))
            .when(self.flow_trace.is_some(), |d| {
                d.child(action(cx, "Clear selection", "x", false, |v, _, _| {
                    v.flow_trace = None
                }))
            })
            .child(action(
                cx,
                format!("Issues ({count})"),
                if count > 0 {
                    "triangle-alert"
                } else {
                    "circle-check"
                },
                self.flow_issues,
                |v, _, _| v.flow_issues = !v.flow_issues,
            ))
    }

    fn flow_issues_panel(&self, cx: &Cx) -> Stateful<Div> {
        let items = issues(&self.s, &self.peers);
        let empty = items.is_empty();
        let mut panel = col()
            .id("flow-issues")
            .max_h(px(135.))
            .overflow_y_scroll()
            .p(px(7.))
            .gap(px(3.))
            .rounded(px(10.))
            .bg(rgb(CARD))
            .flex_shrink_0();
        for (index, (point, label)) in items.into_iter().enumerate() {
            panel = panel.child(tap(
                cx,
                format!("Trace issue {index}"),
                row()
                    .px(px(10.))
                    .gap(px(8.))
                    .rounded(px(6.))
                    .h(px(32.))
                    .flex_shrink_0()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .child(icon("circle-alert", 15., AMBER))
                    .child(txt(label).flex_1())
                    .child(icon("chevron-right", 15., DIM)),
                move |v, _, _| {
                    v.flow_trace = Some(point);
                    v.flow_issues = false;
                },
            ));
        }
        panel.when(empty, |d| {
            d.child(note("No muted, unrouted or unavailable paths found."))
        })
    }

    fn flow_card(&self, node: Node<'_>, selection: Option<Trace>, cx: &Cx) -> Div {
        let p = self.s.p();
        let point = node.point;
        let active = selection == Some(point);
        let out = point.mix().is_some();
        let dim = selection.is_some_and(|selected| !selected.related(point, p));
        let caption = col()
            .flex_1()
            .child(bold(node.name.to_owned()))
            .child(small(node.detail).text_color(rgb(node.tint)));
        let trace = tap(
            cx,
            format!("Trace {point:?} {}", node.name),
            row()
                .h_full()
                .flex_1()
                .gap(px(8.))
                .pl(px(9.))
                .rounded(px(8.))
                .hover(|d| d.bg(rgb(HOVER)))
                .child(tile(node.kind, 28., out))
                .child(caption)
                .when(dim, |d| d.opacity(0.48)),
            move |v, _, _| {
                v.flow_trace = (!active).then_some(point);
                if let Some(i) = point.channel() {
                    v.selected = i
                }
            },
        );
        let mut card = row()
            .h(px(CARD_HEIGHT))
            .flex_shrink_0()
            .gap(px(3.))
            .rounded(px(9.))
            .pr(px(4.))
            .bg(rgb(if active {
                0x493962
            } else if dim {
                VOID
            } else {
                CARD
            }))
            .border_1()
            .border_color(rgb(if active {
                PURPLE
            } else if selection.is_some() && !dim {
                0x776292
            } else {
                LINE
            }))
            .child(trace);
        let toggle = match (point, selection) {
            (Trace::Channel(i), Some(s)) => s.mix().map(|j| (i, j)),
            (Trace::Mix(j), Some(s)) => s.channel().map(|i| (i, j)),
            _ => None,
        };
        if let Some((i, j)) = toggle {
            let attached = p.channels[i].sends[j].is_some();
            card = card.child(
                tool(
                    cx,
                    format!("{} route {i}-{j}", if attached { "Remove" } else { "Add" }),
                    if attached { "link-2-off" } else { "plus" },
                    move |v, _, _| v.toggle_route(i, j),
                )
                .size(px(26.)),
            );
            quick::context(card, Route::Send(i, j), cx)
        } else {
            match point {
                Trace::Channel(i) => quick::context(
                    card.child(
                        tool(
                            cx,
                            format!("Edit flow channel {i}"),
                            "pencil",
                            move |v, _, _| v.open(Panel::Channel(i, false)),
                        )
                        .size(px(26.)),
                    ),
                    Route::Channel(i),
                    cx,
                ),
                Trace::Mix(j) => quick::context(
                    card.child(
                        tool(
                            cx,
                            format!("Edit flow mix {j}"),
                            "pencil",
                            move |v, _, _| v.open(Panel::Mix(j)),
                        )
                        .size(px(26.)),
                    ),
                    Route::Master(j),
                    cx,
                ),
                Trace::Receive(_) | Trace::Send(_) => card.child(
                    tool(
                        cx,
                        format!("Open network audio {point:?}"),
                        "pencil",
                        |v, _, _| {
                            v.settings_page = panels::SettingsPage::Network;
                            v.open(Panel::Settings)
                        },
                    )
                    .size(px(26.)),
                ),
                _ => card,
            }
        }
    }

    pub(crate) fn flow_map(&self, cx: &Cx) -> Stateful<Div> {
        let s = &self.s;
        let p = s.p();
        let selected = self.flow_trace.filter(|t| t.valid(s, &self.peers));
        let receiver = self.peers.path(false);
        let sender = self.peers.path(true);
        let show = |point| selected.is_none_or(|t| t.related(point, p));
        let mut left = Connections::default();
        let mut center = Connections::default();
        let mut right = Connections::default();
        let mut inputs = Vec::new();
        let mut channels = Vec::new();
        let mut mixes = Vec::new();
        let mut outputs = Vec::new();
        for (i, c) in p.channels.iter().enumerate() {
            let count = inputs.len();
            for (k, d) in c
                .bus
                .devices
                .iter()
                .chain(s.detected.get(i).into_iter().flatten())
                .enumerate()
            {
                let point = Trace::Input(i, k);
                let online = available(&s.inventory, &d.id, false);
                left.link(inputs.len(), i, selected, show(point), !online);
                inputs.push(Node {
                    point,
                    kind: &c.bus.kind,
                    name: &d.name,
                    detail: if !online {
                        "Unavailable"
                    } else if d.id == "board" {
                        "Soundboard"
                    } else if k >= c.bus.devices.len() {
                        "Auto-detected"
                    } else if d.id.starts_with("app:") {
                        "Application"
                    } else {
                        "Input"
                    }
                    .into(),
                    tint: if online { DIM } else { AMBER },
                });
            }
            if let Some(r) = receiver.filter(|r| r.index == i) {
                let point = Trace::Receive(i);
                left.link(inputs.len(), i, selected, show(point), r.muted);
                inputs.push(Node {
                    point,
                    kind: "stream",
                    name: "Network audio",
                    detail: r.caption(false).into(),
                    tint: if r.muted { RED } else { MINT },
                });
            }
            let channel = Trace::Channel(i);
            let in_mix = selected.and_then(Trace::mix).and_then(|j| c.sends[j]);
            let (detail, tint) = if c.bus.level.mute {
                ("Muted".into(), RED)
            } else if let Some(send) = in_mix {
                if send.mute {
                    ("Muted in mix".into(), RED)
                } else {
                    (format!("{} in mix", db(send.gain)), MINT)
                }
            } else if inputs.len() == count {
                ("No source".into(), DIM)
            } else {
                (db(c.bus.level.gain), DIM)
            };
            channels.push(Node {
                point: channel,
                kind: &c.bus.kind,
                name: &c.bus.name,
                detail,
                tint,
            });
            for (j, level) in c.sends.iter().enumerate() {
                if let Some(l) = level {
                    center.link(
                        i,
                        j,
                        selected,
                        show(channel) && show(Trace::Mix(j)),
                        l.mute || c.bus.level.mute || p.mixes[j].level.mute,
                    );
                }
            }
        }
        for (j, m) in p.mixes.iter().enumerate() {
            let in_mix = selected
                .and_then(Trace::channel)
                .and_then(|i| p.channels[i].sends[j]);
            let count = p.channels.iter().filter(|c| c.sends[j].is_some()).count();
            let (detail, tint) = if m.level.mute {
                ("Muted".into(), RED)
            } else if let Some(send) = in_mix {
                if send.mute {
                    ("Muted in mix".into(), RED)
                } else {
                    (format!("{} in mix", db(send.gain)), MINT)
                }
            } else {
                (
                    format!(
                        "{count} channel{} · {}",
                        if count == 1 { "" } else { "s" },
                        db(m.level.gain)
                    ),
                    DIM,
                )
            };
            mixes.push(Node {
                point: Trace::Mix(j),
                kind: &m.kind,
                name: &m.name,
                detail,
                tint,
            });
            for (k, d) in p.outputs(j).enumerate() {
                let point = Trace::Output(j, k);
                let monitor = k >= m.devices.len();
                let online = available(&s.inventory, &d.id, true);
                let level = p.device_level(&d.id);
                right.link(
                    j,
                    outputs.len(),
                    selected,
                    show(point),
                    !online || m.level.mute || level.mute,
                );
                outputs.push(Node {
                    point,
                    kind: if monitor { "personal" } else { "system" },
                    name: &d.name,
                    detail: if !online {
                        "Unavailable".into()
                    } else if level.mute {
                        "Muted".into()
                    } else {
                        format!(
                            "{} · {:.0}%",
                            if monitor { "Listening" } else { "Output" },
                            level.gain * 100.
                        )
                    },
                    tint: if !online {
                        AMBER
                    } else if level.mute {
                        RED
                    } else if monitor {
                        MINT
                    } else {
                        DIM
                    },
                });
            }
            if let Some(r) = sender.filter(|r| r.index == j) {
                let point = Trace::Send(j);
                right.link(
                    j,
                    outputs.len(),
                    selected,
                    show(point),
                    r.muted || m.level.mute,
                );
                outputs.push(Node {
                    point,
                    kind: "stream",
                    name: "Network audio",
                    detail: r.caption(true).into(),
                    tint: if r.muted { RED } else { MINT },
                });
            }
        }
        let max = inputs
            .len()
            .max(channels.len())
            .max(mixes.len())
            .max(outputs.len());
        let cards = |nodes: Vec<Node<'_>>| {
            let empty = nodes.is_empty();
            col()
                .flex_1()
                .gap(px(SPACING))
                .children(
                    nodes
                        .into_iter()
                        .map(|node| self.flow_card(node, selected, cx)),
                )
                .when(empty, |d| d.child(note("None connected")))
        };
        let mut prompt = row().gap(px(9.)).h(px(36.)).flex_shrink_0();
        if let Some(i) = selected.and_then(Trace::channel) {
            prompt = prompt
                .child(bold(p.channels[i].bus.name.clone()).flex_1())
                .child(action(cx, "Add source", "plus", false, move |v, _, _| {
                    v.open(Panel::Source(i))
                }))
                .child(action(
                    cx,
                    "Effects",
                    "audio-waveform",
                    false,
                    move |v, _, _| v.open(Panel::Channel(i, true)),
                ))
                .child(action(
                    cx,
                    "Edit channel",
                    "pencil",
                    false,
                    move |v, _, _| v.open(Panel::Channel(i, false)),
                ));
        } else if let Some(j) = selected.and_then(Trace::mix) {
            prompt = prompt
                .child(bold(p.mixes[j].name.clone()).flex_1())
                .when_some(selected, |d, point| {
                    if let Trace::Output(_, k) = point {
                        d.child(self.device_fader(j, k, cx).w(px(245.)))
                    } else {
                        d
                    }
                })
                .child(action(
                    cx,
                    "Edit mix and outputs",
                    "pencil",
                    false,
                    move |v, _, _| v.open(Panel::Mix(j)),
                ));
        } else {
            prompt=prompt.child(small("Select any input, channel, mix or output to trace its path. Red lines show muted or unavailable audio."))
        }
        col()
            .id("audio-flow")
            .flex_1()
            .gap(px(10.))
            .px(px(20.))
            .pb(px(16.))
            .when(self.flow_issues, |d| d.child(self.flow_issues_panel(cx)))
            .child(prompt)
            .child(row().gap(px(CONNECTOR)).flex_shrink_0().children(
                ["Inputs", "Channels", "Mixes", "Outputs"].map(|label| section(label).flex_1()),
            ))
            .child(
                col().id("flow-map").overflow_y_scroll().flex_1().child(
                    row()
                        .items_start()
                        .h(px(max as f32 * PITCH))
                        .flex_shrink_0()
                        .child(cards(inputs))
                        .child(left.draw())
                        .child(cards(channels))
                        .child(center.draw())
                        .child(cards(mixes))
                        .child(right.draw())
                        .child(cards(outputs)),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trace_avoids_sibling_routes_and_inputs() {
        let p = Profile::default();
        let input = Trace::Input(0, 0);
        assert!(input.related(Trace::Channel(0), &p));
        assert!(!input.related(Trace::Input(0, 1), &p));
        assert!(!input.related(Trace::Mix(0), &p));
        assert!(input.related(Trace::Output(1, 0), &p));
        let output = Trace::Output(1, 0);
        assert!(output.related(Trace::Input(0, 0), &p));
        assert!(!output.related(Trace::Mix(2), &p));
        assert!(!output.related(Trace::Output(1, 1), &p));
        assert!(!output.related(Trace::Send(1), &p));
        assert!(!input.related(Trace::Receive(0), &p));
        assert!(Trace::Receive(0).related(Trace::Send(1), &p));
        assert!(!Trace::Receive(0).related(Trace::Send(0), &p));
    }
    #[test]
    fn issues_distinguish_muted_route_unrouted_source_and_missing_device() {
        let mut s = Studio::default();
        let p = &mut s.w.profile;
        p.channels[0]
            .bus
            .devices
            .push(device("disconnected", "Missing mic"));
        p.channels[0].sends[1].as_mut().unwrap().mute = true;
        p.channels[1].sends.fill(None);
        let found = issues(&s, &peers::PeerUi::default());
        assert!(found.iter().any(|(n, _)| *n == Trace::Input(0, 0)));
        assert!(found.iter().any(|(n, _)| *n == Trace::Mix(1)));
        assert!(found.iter().any(|(n, _)| *n == Trace::Channel(1)));
    }
}
