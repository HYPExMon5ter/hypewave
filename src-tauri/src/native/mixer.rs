use super::*;
mod compact;
mod flow;
mod quick;
mod switching;
pub(super) use flow::Trace;
pub(super) use switching::{Lookout, Retries};

impl Render for Mixer {
    fn render(&mut self, w: &mut Window, _: &mut Cx) -> impl IntoElement {
        self.layers(w)
    }
}
impl Mixer {
    pub(super) fn content(&mut self, w: &mut Window, cx: &mut Cx) -> Div {
        GRAPHITE.set(self.s.w.graphite);
        self.lay_out_meters();
        if std::mem::take(&mut self.minimize_once) {
            w.minimize_window()
        }
        self.follow_dialog(w, cx);
        let width = f32::from(w.viewport_size().width);
        let narrow = width < 1040.;
        let collapsed = self.s.p().collapsed || narrow;
        let side = if collapsed {
            62.
        } else if width >= 1500. {
            222.
        } else {
            194.
        };
        let content = width - side;
        let title = match self.page {
            Page::Mixer => "Mixer",
            Page::Flow => "Audio Flow",
            Page::Board => "Soundboard",
            Page::Guides => "Guides",
            Page::Broadcast => "Stream & record",
        };
        let mut root = col()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .text_size(px(13.))
            .line_height(px(18.))
            .font_family(if cfg!(windows) {
                "Segoe UI"
            } else if cfg!(target_os = "macos") {
                ".AppleSystemUIFont"
            } else {
                "sans-serif"
            })
            .on_key_down(cx.listener(Self::keyboard))
            .capture_any_mouse_down(cx.listener(|v, _, _, _| v.used = true))
            .on_mouse_up(MouseButton::Left, cx.listener(|v, _, _, _| v.drag = None))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|v, _, _, _| v.drag = None));
        // A modal sheet occludes the root hitbox. Track only active drags
        // during capture, including motion across a popup or beyond the rail.
        if self.drag.is_some() {
            let follow = cx.listener(|v, e: &gpui::MouseMoveEvent, _, cx| {
                if v.drag.is_none() {
                    return;
                }
                if e.pressed_button == Some(MouseButton::Left) {
                    v.slide_to(e.position)
                } else {
                    v.drag = None
                }
                cx.notify()
            });
            root = root.child(
                gpui::canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, w, cx| {
                            if phase == gpui::DispatchPhase::Capture {
                                follow(event, w, cx)
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            );
        }
        root = root.child(self.titlebar(cx));
        let mut main = col().flex_1().overflow_hidden();
        let mut head = row()
            .h(px(74.))
            .flex_shrink_0()
            .px(px(20.))
            .gap(px(9.))
            .child(bold(title).text_size(px(25.)).line_height(px(32.)))
            .child(space());
        if self.page == Page::Mixer {
            let p = self.s.p();
            let offline = p
                .monitor
                .as_ref()
                .is_some_and(|d| !available(&self.s.inventory, &d.id, true));
            for (menu, prefix, name, width) in [
                (
                    Menu::Listen,
                    "Listening to",
                    if p.monitor.is_none() {
                        "None".into()
                    } else {
                        p.mixes[p.listen].name.clone()
                    },
                    195.,
                ),
                (
                    Menu::Monitor,
                    if !p.smart_switch_enabled {
                        "on"
                    } else {
                        "Auto"
                    },
                    p.monitor.as_ref().map_or_else(
                        || {
                            if !p.smart_switch_enabled {
                                "Choose output".into()
                            } else {
                                "No device online".into()
                            }
                        },
                        |d| d.name.clone(),
                    ),
                    220.,
                ),
            ] {
                let active = self.menu == Some(menu);
                head = head.child(tap(
                    cx,
                    prefix,
                    row()
                        .gap(px(6.))
                        .w(px(if narrow { 165. } else { width }))
                        .h(px(34.))
                        .rounded(px(8.))
                        .px(px(11.))
                        .bg(rgb(HEAD))
                        .border_1()
                        .border_color(rgb(if active { PURPLE } else { LINE }))
                        .hover(|d| d.bg(rgb(HOVER)))
                        .when(
                            (menu == Menu::Listen && p.monitor.is_none())
                                || (menu == Menu::Monitor && offline),
                            |d| d.child(icon("circle-alert", 14., AMBER)),
                        )
                        .child(small(prefix).flex_shrink_0())
                        .child(bold(name).flex_1())
                        .child(icon("chevron-down", 14., DIM)),
                    move |v, _, _| v.menu = (!active).then_some(menu),
                ))
            }
            head = head.child(tool(
                cx,
                if p.compact {
                    "Expand mixer"
                } else {
                    "Compact view"
                },
                if p.compact {
                    "maximize-2"
                } else {
                    "list-collapse"
                },
                |v, _, _| {
                    v.s.w.profile.compact = !v.s.p().compact;
                    v.changed()
                },
            ))
        } else if self.page == Page::Flow {
            head = head.child(self.flow_tools(cx));
        }
        head = head
            .child(tool(
                cx,
                "Refresh devices and apps",
                "refresh-cw",
                |v, _, cx| v.refresh(cx),
            ))
            .child(tool(
                cx,
                "Import or export",
                "arrow-right-left",
                |v, _, _| v.open(Panel::Files),
            ));
        main = main.child(head);
        if self.panel.is_none() {
            if let Some(banner) = self.update_banner(cx) {
                main = main.child(banner);
            }
            if !self.error.is_empty() || !self.s.warning.is_empty() || !self.info.is_empty() {
                let msg = if !self.error.is_empty() {
                    &self.error
                } else if !self.s.warning.is_empty() {
                    &self.s.warning
                } else {
                    &self.info
                };
                main = main.child(
                    row()
                        .mx(px(20.))
                        .mb(px(10.))
                        .rounded(px(9.))
                        .py(px(5.))
                        .px(px(12.))
                        .gap(px(10.))
                        .bg(rgb(if msg == &self.info { HEAD } else { CUT }))
                        .child(note(msg.clone()).text_color(rgb(TEXT)).flex_1())
                        .child(tool(cx, "Dismiss", "x", |v, _, _| {
                            v.error.clear();
                            v.s.warning.clear();
                            v.info.clear()
                        })),
                )
            }
            if let Some(warning) = self.warning() {
                main = main.child(
                    row()
                        .mx(px(20.))
                        .mb(px(9.))
                        .gap(px(8.))
                        .px(px(11.))
                        .h(px(34.))
                        .flex_shrink_0()
                        .rounded(px(9.))
                        .bg(rgb(0x473241))
                        .child(icon("circle-alert", 15., AMBER))
                        .child(txt(warning).text_color(rgb(AMBER))),
                )
            }
            if usage::origin().is_some()
                && self.s.w.usage.is_none()
                && self.busy.is_empty()
                && !self.s.simulated
            {
                main = main.child(self.usage_banner(cx))
            }
            if self.offer_cable() {
                main = main.child(self.cable_banner(cx))
            }
        }
        main = main.child(match self.page {
            Page::Mixer if self.s.p().compact => self.compact_view(cx).into_any_element(),
            Page::Mixer => self.matrix(content, cx).into_any_element(),
            Page::Flow => self.flow(cx).into_any_element(),
            Page::Board => self.board_page(cx).into_any_element(),
            Page::Guides => self.guides(cx).into_any_element(),
            Page::Broadcast => self.broadcast_page(content, cx).into_any_element(),
        });
        main = main.child(self.footer(cx));
        root = root.child(
            row()
                .items_stretch()
                .min_h_0()
                .flex_1()
                .child(self.sidebar(collapsed, side, f32::from(w.viewport_size().height), cx))
                .child(main),
        );
        if let Some(menu) = self.menu {
            root = root.child(match menu {
                Menu::Route(route, x, y) => self.route_menu(route, x, y, w, cx),
                _ => self.dropdown(menu, narrow, cx),
            })
        }
        if let Some(panel) = self.panel {
            root = root.child(self.dialog(panel, w, cx))
        }
        if !self.busy.is_empty() {
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .flex()
                    .items_end()
                    .justify_center()
                    .pb(px(40.))
                    .child(card().shadow_lg().child(small(self.busy.clone()))),
            )
        }
        root
    }
}
impl Mixer {
    fn titlebar(&self, cx: &Cx) -> Div {
        let mut title = row()
            .h(px(36.))
            .flex_shrink_0()
            .bg(rgb(SIDE))
            .gap(px(8.))
            .pl(px(if cfg!(target_os = "macos") { 82. } else { 10. }))
            .child(
                tool(cx, "Toggle sidebar", "menu", |v, _, _| {
                    v.s.w.profile.collapsed = !v.s.p().collapsed;
                    v.changed()
                })
                .bg(rgb(SIDE)),
            )
            .child(
                row()
                    .size(px(20.))
                    .rounded(px(6.))
                    .justify_center()
                    .bg(rgb(0x9757fa))
                    .child(icon("audio-lines", 16., 0xffffff)),
            )
            .child(bold("HYPEWave").text_size(px(13.)))
            .child(
                space()
                    .h_full()
                    .window_control_area(gpui::WindowControlArea::Drag)
                    .on_mouse_down(MouseButton::Left, |e, w, _| {
                        if e.click_count == 2 {
                            w.zoom_window()
                        } else {
                            w.start_window_move()
                        }
                    }),
            );
        if cfg!(windows) {
            for (a, glyph) in [
                ("Minimize", "minus"),
                ("Maximize", "square"),
                ("Close window", "x"),
            ] {
                title = title.child(tap(
                    cx,
                    a,
                    row()
                        .w(px(39.))
                        .h_full()
                        .justify_center()
                        .hover(move |d| d.bg(rgb(if glyph == "x" { 0xc04559 } else { HEAD })))
                        .child(icon(glyph, if glyph == "square" { 12. } else { 16. }, TEXT)),
                    move |v, w, cx| match glyph {
                        "x" => {
                            if v.may_close(cx) {
                                w.remove_window()
                            }
                        }
                        "square" => w.zoom_window(),
                        _ => w.minimize_window(),
                    },
                ))
            }
        }
        title
    }
    fn sidebar(&self, closed: bool, width: f32, height: f32, cx: &Cx) -> Div {
        let item = |name: &str, glyph: &'static str, selected: bool| {
            row()
                .relative()
                .flex_shrink_0()
                .h(px(38.))
                .gap(px(13.))
                .px(px(12.))
                .rounded(px(9.))
                .hover(|d| d.bg(rgb(HEAD)))
                .when(selected, |d| {
                    d.bg(rgb(0x3a304d)).child(
                        div()
                            .absolute()
                            .left_0()
                            .w(px(4.))
                            .h(px(18.))
                            .rounded_full()
                            .bg(rgb(PURPLE)),
                    )
                })
                .child(icon(glyph, 17., if selected { PURPLE } else { TEXT }))
                .when(!closed, |d| d.child(txt(name.to_owned())))
        };
        let mut side = col()
            .w(px(width))
            .bg(rgb(SIDE))
            .flex_shrink_0()
            .p(px(9.))
            .gap(px(3.));
        let inputs = self
            .s
            .inventory
            .inputs
            .iter()
            .filter(|d| !broadcast::known_input(d))
            .filter(|d| {
                d.default
                    || self.s.p().sources().any(|v| v.id == d.id)
                    || ["mic", "wave:", "headset"]
                        .iter()
                        .any(|part| d.name.to_lowercase().contains(part))
            })
            .take(if closed || height >= 610. {
                3
            } else if height >= 570. {
                2
            } else {
                1
            });
        if !closed {
            side = side.child(small("Audio devices").mx(px(8.)).my(px(6.)))
        }
        let mut shown = 0;
        for d in inputs {
            shown += 1;
            let id = d.id.clone();
            let mic = d.clone();
            let display = self
                .s
                .p()
                .channels
                .iter()
                .find(|c| c.bus.kind == "mic" && c.bus.devices.iter().any(|a| a.id == d.id))
                .map_or(&d.name, |c| &c.bus.name);
            side = side.child(
                tap(
                    cx,
                    d.name.clone(),
                    item(display, "mic", false),
                    move |v, _, cx| v.inspect_hardware(mic.clone(), cx),
                )
                .id(SharedString::from(id)),
            )
        }
        if shown == 0 {
            side = side.child(tap(
                cx,
                "Add microphone",
                item("Add microphone", "mic", false),
                |v, _, _| {
                    let i =
                        v.s.p()
                            .channels
                            .iter()
                            .position(|c| c.bus.kind == "mic")
                            .unwrap_or(0);
                    v.open(Panel::Source(i))
                },
            ))
        }
        side = side.child(div().mx(px(5.)).my(px(6.)).h(px(1.)).bg(rgb(0x302b3c)));
        if !closed {
            side = side.child(small("Tools").mx(px(8.)).my(px(5.)))
        }
        for (page, name, glyph) in [
            (Page::Mixer, "Mixer", "sliders-horizontal"),
            (Page::Flow, "Audio Flow", "workflow"),
            (Page::Board, "Soundboard", "audio-lines"),
            (Page::Guides, "Guides", "book-open"),
            (Page::Broadcast, "Stream & record", "radio"),
        ] {
            side = side.child(tap(
                cx,
                name,
                item(name, glyph, self.page == page),
                move |v, _, _| v.navigate(page),
            ))
        }
        side = side.child(space());
        for (panel, name, glyph) in [
            (Panel::Auto, "Auto-detect", "scan-search"),
            (Panel::Cables, "Virtual devices", "cable"),
            (Panel::Settings, "Settings", "settings"),
        ] {
            let dot = panel == Panel::Auto && self.s.p().auto.enabled;
            side = side.child(tap(
                cx,
                name,
                item(name, glyph, false).when(dot, |d| {
                    d.child(
                        div()
                            .absolute()
                            .right(px(8.))
                            .size(px(6.))
                            .rounded_full()
                            .bg(rgb(MINT)),
                    )
                }),
                move |v, _, _| v.open(panel),
            ))
        }
        side
    }
    fn warning(&self) -> Option<String> {
        let s = &self.s;
        let status = &s.status;
        if let Some(e) = &status.fault {
            return Some(e.clone());
        }
        if !self.scan_error.is_empty() {
            return Some(self.scan_error.clone());
        }
        if s.omitted > 0 {
            return Some(format!("Input limit reached · {} apps skipped", s.omitted));
        }
        if let Some(e) = status.device_faults.first().or(status.app_faults.first()) {
            return Some(e.clone());
        }
        if let Some(e) = status.plugin_faults.iter().flatten().next() {
            return Some(e.clone());
        }
        if let Some(warning) = s.p().music_warning() {
            return Some(warning);
        }
        let mut offline = s.p().offline(&s.inventory);
        if self.connecting_cables() {
            offline.retain(|name| broadcast::native_cable(name).is_none())
        }
        (!offline.is_empty()).then(|| format!("Offline · {}", offline.join(", ")))
    }
    fn footer(&self, cx: &Cx) -> Div {
        let s = &self.s;
        let status = &s.status;
        let p = s.p();
        let outputs = (0..p.mixes.len())
            .flat_map(|i| p.outputs(i))
            .filter(|d| available(&s.inventory, &d.id, true))
            .count()
            + usize::from(self.peers.path(true).is_some());
        let inputs = p
            .sources()
            .filter(|d| available(&s.inventory, &d.id, false))
            .count()
            + s.detected.iter().map(Vec::len).sum::<usize>()
            + usize::from(self.peers.path(false).is_some());
        let mut footer = row()
            .flex_shrink_0()
            .h(px(34.))
            .gap(px(12.))
            .px(px(20.))
            .text_size(px(12.))
            .bg(rgb(0x1c1925))
            .border_t_1()
            .border_color(rgb(0x302b3a))
            .child(div().size(px(7.)).rounded_full().bg(rgb(if status.running {
                MINT
            } else {
                AMBER
            })))
            .child(txt(if !self.busy.is_empty() {
                self.busy.clone()
            } else if self.connecting_cables() {
                "Connecting virtual cables…".into()
            } else if status.running {
                "Mixing".into()
            } else {
                "Audio offline".into()
            }))
            .child(small("48 kHz   ·   Stereo"));
        if let Some((label, color)) = self.peers.indicator() {
            footer = footer.child(tap(
                cx,
                "Network audio status",
                row()
                    .gap(px(5.))
                    .child(icon("radio", 14., color))
                    .child(small(label).text_color(rgb(color))),
                |v, _, _| {
                    v.settings_page = panels::SettingsPage::Network;
                    v.open(Panel::Settings);
                },
            ));
        }
        for (n, label) in [
            (status.dropped, "dropped"),
            (status.underruns, "underruns"),
            (status.glitches, "device glitches"),
        ] {
            if n > 0 {
                footer = footer.child(txt(format!("{n} {label}")).text_color(rgb(RED)))
            }
        }
        footer
            .child(space())
            .child(icon("headphones", 14., DIM))
            .child(small(if outputs == 0 {
                "Meters only · No outputs".into()
            } else {
                format!("{outputs} output{}", if outputs == 1 { "" } else { "s" })
            }))
            .child(small(format!(
                "{inputs} source{}",
                if inputs == 1 { "" } else { "s" }
            )))
    }
}
impl Mixer {
    pub fn add_bus(&mut self, out: bool, cx: &mut Cx) {
        let mut p = self.s.p().clone();
        let i = if out { p.mixes.len() } else { p.channels.len() };
        if i >= if out { 5 } else { 32 } {
            self.error = "The mixer has reached its channel or mix limit.".into();
            return;
        }
        p.add(out);
        self.work(
            "Adding…",
            cx,
            move |s| s.apply(p, if out { Edit::Layout } else { Edit::Add }),
            move |v, _, _| {
                v.changed();
                v.open(if out {
                    Panel::Mix(i)
                } else {
                    Panel::Channel(i, false)
                })
            },
        );
    }
    fn matrix(&self, width: f32, cx: &Cx) -> Stateful<Div> {
        let s = &self.s;
        let p = s.p();
        let slim = width < 900.;
        let gap = if slim { 6. } else { 10. };
        let h = 58.;
        let source = if slim {
            206.
        } else if width < 955. {
            232.
        } else if width >= 1278. {
            318.
        } else {
            274.
        };
        let plus = if p.mixes.len() < 5 { 48. } else { 0. };
        let col_w = ((width - 40. - source - plus) / p.mixes.len() as f32 - gap)
            .floor()
            .max(if slim { 88. } else { 109. });
        let total = source + plus + (col_w + gap) * p.mixes.len() as f32;
        let lane = || row().w(px(total)).flex_shrink_0().h(px(h)).gap(px(gap));
        let mut header = lane().child(tap(
            cx,
            "Add source",
            row()
                .w(px(source))
                .h_full()
                .px(px(10.))
                .gap(px(8.))
                .rounded(px(10.))
                .hover(|d| d.bg(rgb(VOID)))
                .child(icon("plus", 16., DIM))
                .child(txt("Add source")),
            |v, _, _| v.open(Panel::NewSource),
        ));
        let sender = self.peers.path(true);
        let receiver = self.peers.path(false);
        for (j, m) in p.mixes.iter().enumerate() {
            let network = sender.filter(|r| r.index == j);
            let n = p.outputs(j).count() + usize::from(network.is_some());
            let listening = p.monitor.is_some() && p.listen == j;
            let muted = m.level.mute
                || (n > 0
                    && network.is_none_or(|r| r.muted)
                    && p.outputs(j).all(|o| p.device_level(&o.id).mute));
            let mut tile = row()
                .w(px(col_w))
                .h_full()
                .flex_shrink_0()
                .px(px(11.))
                .gap(px(10.))
                .relative()
                .group("mix")
                .rounded(px(10.))
                .overflow_hidden()
                .bg(rgb(if muted { CUT } else { HEAD }))
                .hover(|d| d.bg(rgb(HOVER)))
                .when(col_w >= 139., |d| {
                    d.child(super::widgets::tile(&m.kind, 32., true))
                })
                .child(
                    col().flex_1().child(bold(m.name.clone())).child(
                        small(if let Some(route) = network.filter(|_| !m.level.mute) {
                            if n > 1 {
                                format!("{} +{}", route.caption(true), n - 1)
                            } else {
                                route.caption(true).into()
                            }
                        } else if muted && !m.level.mute {
                            "Outputs muted".into()
                        } else if muted {
                            "Muted".into()
                        } else if n == 0 {
                            "Add output".into()
                        } else {
                            format!("{n} output{}", if n > 1 { "s" } else { "" })
                        })
                        .text_color(rgb(
                            if muted || network.is_some_and(|r| r.muted) {
                                RED
                            } else if network.is_some() {
                                MINT
                            } else {
                                DIM
                            },
                        )),
                    ),
                )
                .child(
                    div()
                        .absolute()
                        .right(px(3.))
                        .rounded(px(5.))
                        .p(px(3.))
                        .bg(rgb(HOVER))
                        .invisible()
                        .group_hover("mix", |d| d.visible())
                        .child(icon("grip-vertical", 14., DIM)),
                );
            if listening {
                tile = tile.child(
                    div()
                        .absolute()
                        .top_0()
                        .left(gpui::relative(0.43))
                        .w(gpui::relative(0.14))
                        .h(px(3.))
                        .rounded_full()
                        .bg(rgb(PURPLE)),
                )
            }
            tile = tile.child(
                self.meter(Shape::Line, Some(Meter::mix(j)), |_| ())
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(4.)),
            );
            let mix = tap(cx, format!("Edit mix {j}"), tile, move |v, _, _| {
                v.open(Panel::Mix(j))
            });
            header = header.child(quick::context(
                quick::reorderable(mix, true, j, m, cx),
                Route::Master(j),
                cx,
            ))
        }
        if plus > 0. {
            header = header.child(tap(
                cx,
                "Create mix",
                row()
                    .h_full()
                    .w(px(38.))
                    .rounded(px(10.))
                    .bg(rgb(VOID))
                    .justify_center()
                    .hover(|d| d.bg(rgb(HOVER)))
                    .child(icon("plus", 20., DIM)),
                |v, _, cx| v.add_bus(true, cx),
            ))
        }
        let mut matrix = col()
            .id("mixer-matrix")
            .flex_1()
            .mx(px(18.))
            .pb(px(14.))
            .gap(px(gap))
            .overflow_scroll()
            .child(header);
        for (i, c) in p.channels.iter().enumerate() {
            let device = c
                .bus
                .devices
                .first()
                .or_else(|| s.detected.get(i).and_then(|l| l.first()));
            let network = receiver.filter(|r| r.index == i);
            let n = c.bus.devices.len()
                + s.detected.get(i).map_or(0, Vec::len)
                + usize::from(network.is_some());
            let kind = c.bus.kind.as_str();
            let muted = c.bus.level.mute;
            let active = c.plugin.is_some()
                || c.inserts.iter().any(Fx::active)
                || c.effects != Default::default();
            let fault = s.status.plugin_faults.get(i).is_some_and(Option::is_some);
            let offline = network.is_none()
                && n > 0
                && !c
                    .bus
                    .devices
                    .iter()
                    .chain(s.detected.get(i).into_iter().flatten())
                    .any(|d| available(&s.inventory, &d.id, false));
            let label = col().flex_1().child(bold(c.bus.name.clone())).when(
                muted || offline || device.is_some() || network.is_some(),
                |d| {
                    let (subtitle, tint) = if muted {
                        ("Muted".into(), RED)
                    } else if let Some(route) = network {
                        let title = route.caption(false);
                        (
                            if n > 1 {
                                format!("{title} +{}", n - 1)
                            } else {
                                title.into()
                            },
                            if route.muted { RED } else { MINT },
                        )
                    } else if offline {
                        ("Unavailable".into(), AMBER)
                    } else if let Some(x) = device {
                        (
                            if n > 1 {
                                format!("{} +{}", x.name, n - 1)
                            } else {
                                x.name.clone()
                            },
                            DIM,
                        )
                    } else {
                        (String::new(), DIM)
                    };
                    d.child(small(subtitle).text_color(rgb(tint)))
                },
            );
            let source_cell = row()
                .w(px(source))
                .h_full()
                .rounded(px(10.))
                .bg(rgb(if muted { CUT } else { CARD }))
                .gap(px(5.))
                .pl(px(10.))
                .pr(px(7.))
                .flex_shrink_0()
                .child(quick::reorderable(
                    tap(
                        cx,
                        format!("Edit channel {i}"),
                        row()
                            .h_full()
                            .flex_1()
                            .gap(px(9.))
                            .rounded(px(8.))
                            .hover(|d| d.bg(rgb(HOVER)))
                            .group("source")
                            .child(
                                tile(kind, if slim { 28. } else { 36. }, false)
                                    .relative()
                                    .when(offline, |d| d.opacity(0.55))
                                    .child(
                                        row()
                                            .absolute()
                                            .inset_0()
                                            .bg(rgba(0x211e2cee))
                                            .rounded(px(8.))
                                            .justify_center()
                                            .invisible()
                                            .group_hover("source", |d| d.visible())
                                            .child(icon("grip-vertical", 16., TEXT)),
                                    ),
                            )
                            .child(label),
                        move |v, _, _| v.open(Panel::Channel(i, false)),
                    )
                    .aria_label(format!("Edit {}", c.bus.name)),
                    false,
                    i,
                    &c.bus,
                    cx,
                ))
                .child(
                    self.fader(cx, Route::Channel(i), c.bus.level, Meter::channel(i))
                        .w(px(if source < 250. { 74. } else { 94. })),
                )
                .child(
                    tap(
                        cx,
                        format!("Effects {i}"),
                        row()
                            .size(px(24.))
                            .justify_center()
                            .rounded(px(6.))
                            .hover(|d| d.bg(rgb(HOVER)))
                            .child(icon(
                                "audio-waveform",
                                17.,
                                if fault {
                                    RED
                                } else if active {
                                    MINT
                                } else {
                                    DIM
                                },
                            )),
                        move |v, _, _| v.open(Panel::Channel(i, true)),
                    )
                    .tooltip(hint(format!("{} · Audio effects", c.bus.name))),
                );
            let mut r = lane().child(quick::context(source_cell, Route::Channel(i), cx));
            for (j, send) in c.sends.iter().enumerate() {
                let base = || {
                    row()
                        .w(px(col_w))
                        .flex_shrink_0()
                        .h_full()
                        .rounded(px(10.))
                        .justify_center()
                };
                if let Some(l) = send {
                    let active = base()
                        .group("send")
                        .pl(px(if slim { 3. } else { 11. }))
                        .pr(px(4.))
                        .border_1()
                        .border_color(rgb(if l.mute { 0x784053 } else { CARD }))
                        .bg(rgb(if l.mute { CUT } else { CARD }))
                        .gap(px(if slim { 1. } else { 6. }))
                        .child(
                            self.fader(cx, Route::Send(i, j), *l, Meter::send(i, *l))
                                .flex_1(),
                        )
                        .child(
                            tap(
                                cx,
                                format!("Disconnect {i}-{j}"),
                                row()
                                    .size(px(19.))
                                    .justify_center()
                                    .rounded(px(4.))
                                    .relative()
                                    .hover(|d| d.bg(rgb(CUT)))
                                    .child(
                                        icon("ellipsis-vertical", 14., DIM)
                                            .group_hover("send", |d| d.invisible()),
                                    )
                                    .child(
                                        row()
                                            .absolute()
                                            .inset_0()
                                            .justify_center()
                                            .invisible()
                                            .group_hover("send", |d| d.visible())
                                            .child(icon("x", 13., DIM)),
                                    ),
                                move |v, _, _| v.toggle_route(i, j),
                            )
                            .tooltip(hint(
                                "Remove from mix · Right-click for ducking and other options",
                            )),
                        );
                    r = r.child(quick::context(active, Route::Send(i, j), cx));
                } else {
                    r = r.child(quick::context(
                        tap(
                            cx,
                            format!("Connect {i}-{j}"),
                            base()
                                .group("empty")
                                .bg(rgb(VOID))
                                .hover(|d| d.bg(rgb(HEAD)))
                                .child(
                                    icon("plus", 18., PURPLE)
                                        .invisible()
                                        .group_hover("empty", |d| d.visible()),
                                ),
                            move |v, _, _| v.toggle_route(i, j),
                        ),
                        Route::Send(i, j),
                        cx,
                    ))
                }
            }
            matrix = matrix.child(r);
        }
        if p.channels.len() < 32 {
            matrix = matrix.child(tap(
                cx,
                "Create channel",
                row()
                    .w(px(source))
                    .h(px(h))
                    .flex_shrink_0()
                    .rounded(px(10.))
                    .bg(rgb(VOID))
                    .justify_center()
                    .gap(px(9.))
                    .hover(|d| d.bg(rgb(HOVER)))
                    .child(icon("plus", 18., DIM))
                    .child(txt("Create channel").text_color(rgb(DIM))),
                |v, _, cx| v.add_bus(false, cx),
            ))
        }
        matrix
    }
    pub fn toggle_route(&mut self, i: usize, j: usize) {
        if !self.busy.is_empty() {
            return;
        }
        let slot = &mut self.s.w.profile.channels[i].sends[j];
        *slot = slot.is_none().then_some(level(1.));
        self.change_levels();
        self.s.sync();
    }
}
