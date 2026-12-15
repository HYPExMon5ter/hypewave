//! Compact mode edits source levels or one mix's sends without changing the monitor.
use super::*;
use hypewave::dsp::Level;

fn compact_route(p: &Profile, i: usize, mix: Option<usize>) -> Option<(Route, Level)> {
    let c = p.channels.get(i)?;
    if let Some(j) = mix {
        c.sends
            .get(j)
            .copied()
            .flatten()
            .map(|l| (Route::Send(i, j), l))
    } else {
        Some((Route::Channel(i), c.bus.level))
    }
}

impl Mixer {
    pub(super) fn compact_view(&self, cx: &Cx) -> Div {
        let p = self.s.p();
        let horizontal = self.compact_horizontal;
        let mix = self.compact_mix.filter(|&j| j < p.mixes.len());
        let mut options = row()
            .id("compact-mix-options")
            .flex_1()
            .overflow_x_scroll()
            .gap(px(6.));
        for j in std::iter::once(None).chain((0..p.mixes.len()).map(Some)) {
            let name = j.map_or_else(|| "All channels".to_owned(), |i| p.mixes[i].name.clone());
            let on = mix == j;
            options = options.child(tap(
                cx,
                format!("Compact {name} {j:?}"),
                row()
                    .flex_shrink_0()
                    .max_w(px(170.))
                    .gap(px(7.))
                    .h(px(34.))
                    .px(px(12.))
                    .rounded(px(8.))
                    .bg(rgb(if on { 0x4e3c69 } else { VOID }))
                    .hover(|d| d.bg(rgb(HOVER)))
                    .when(on, |d| d.border_1().border_color(rgb(PURPLE)))
                    .child(icon(
                        j.map_or("sliders-horizontal", |i| badge(&p.mixes[i].kind).0),
                        15.,
                        if on { PURPLE } else { DIM },
                    ))
                    .child(txt(name)),
                move |v, _, _| v.compact_mix = j,
            ));
        }
        let controls = row()
            .gap(px(10.))
            .flex_shrink_0()
            .child(options)
            .child(action(
                cx,
                if horizontal {
                    "Vertical list"
                } else {
                    "Horizontal strips"
                },
                if horizontal {
                    "list-collapse"
                } else {
                    "sliders-horizontal"
                },
                false,
                |v, _, _| v.compact_horizontal = !v.compact_horizontal,
            ));
        let mut strips = if horizontal {
            row().items_stretch().id("compact-strips").overflow_scroll()
        } else {
            col().id("compact-list").overflow_y_scroll()
        }
        .flex_1()
        .min_h_0()
        .gap(px(8.));
        let mut count = 0;
        for i in 0..p.channels.len() {
            if let Some((route, l)) = compact_route(p, i, mix) {
                strips = strips.child(self.compact_strip(route, l, cx));
                count += 1;
            }
        }
        if count == 0 {
            strips = strips.child(
                col()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .gap(px(12.))
                    .child(note("Add channels to this mix in the full mixer."))
                    .child(action(
                        cx,
                        "Open full mixer",
                        "maximize-2",
                        true,
                        |v, _, _| {
                            v.s.w.profile.compact = false;
                            v.changed()
                        },
                    )),
            );
        }
        let mut body = if horizontal {
            row().items_stretch()
        } else {
            col()
        };
        body = body.min_h_0().flex_1().gap(px(10.)).child(strips);
        if let Some(j) = mix {
            body = body.child(self.compact_strip(Route::Master(j), p.mixes[j].level, cx));
        }
        col()
            .px(px(20.))
            .pb(px(12.))
            .flex_1()
            .gap(px(12.))
            .child(controls)
            .child(body)
    }

    fn compact_strip(&self, route: Route, level: Level, cx: &Cx) -> Div {
        let p = self.s.p();
        let (out, index, peak) = match route {
            Route::Channel(i) | Route::Send(i, _) => {
                (false, i, self.s.status.peaks.channels.get(i))
            }
            Route::Master(j) => (true, j, self.s.status.peaks.mixes.get(j)),
        };
        let bus = p.bus(out, index);
        let peak = peak.copied().unwrap_or_default().map(|v| {
            if level.mute || bus.level.mute {
                0.
            } else if matches!(route, Route::Send(..)) {
                v * level.gain
            } else {
                v
            }
        });
        let vertical = self.compact_horizontal;
        let muted = level.mute || bus.level.mute;
        let mut card = if vertical {
            col().items_center().w(px(130.)).min_h(px(240.))
        } else {
            row().h(px(55.))
        };
        card = card
            .flex_shrink_0()
            .rounded(px(10.))
            .p(px(9.))
            .gap(px(10.))
            .bg(rgb(if muted {
                CUT
            } else if out {
                HEAD
            } else {
                CARD
            }))
            .when(out, |d| d.border_1().border_color(rgb(PURPLE)));
        let label = if vertical {
            col().items_center().w_full().h(px(57.))
        } else {
            row().w(px(200.)).gap(px(8.))
        };
        let edit = tap(
            cx,
            format!("Edit strip {route:?}"),
            label
                .rounded(px(7.))
                .hover(|d| d.bg(rgb(HOVER)))
                .gap(px(7.))
                .child(tile(&bus.kind, 29., out))
                .child(bold(bus.name.clone()).max_w_full()),
            move |v, _, _| {
                v.open(if out {
                    Panel::Mix(index)
                } else {
                    Panel::Channel(index, false)
                })
            },
        );
        card = card.child(edit);
        let value = small(db(level.gain)).text_color(rgb(if muted { RED } else { DIM }));
        if vertical {
            card = card
                .child(self.slider_axis(
                    cx,
                    Slider::Level(route),
                    level.gain / 1.5,
                    Some(peak),
                    muted,
                    true,
                ))
                .child(value)
                .child(self.mute_button(cx, route, level));
        } else {
            card = card
                .child(self.fader(cx, route, level, peak).flex_1())
                .child(value.w(px(73.)));
        }
        quick::context(card, route, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_filter_targets_connected_sends_only() {
        let p = Profile::default();
        assert!(matches!(
            compact_route(&p, 0, None),
            Some((Route::Channel(0), _))
        ));
        assert!(compact_route(&p, 0, Some(0)).is_none());
        assert!(matches!(
            compact_route(&p, 0, Some(1)),
            Some((Route::Send(0, 1), _))
        ));
        assert!(compact_route(&p, 0, Some(100)).is_none());
    }
}
