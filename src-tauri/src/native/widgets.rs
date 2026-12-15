//! Shared native controls. Hitboxes are measured in logical pixels each frame.
use super::*;
use std::{cell::Cell, rc::Rc};
// GPUI renders the mixer and its child views on the same foreground thread.
// Only interface colors change. Keep channel badges and meter colors intact.
thread_local! {pub(super) static GRAPHITE: Cell<bool> = const { Cell::new(false) };}
#[inline]
pub(super) fn rgb(value: u32) -> gpui::Rgba {
    gpui::rgb(if GRAPHITE.get() {
        match value {
            BG => 0x202125,
            SIDE => 0x16171a,
            CARD => 0x303136,
            HEAD => 0x393b42,
            VOID => 0x28292d,
            HOVER => 0x484b52,
            PURPLE => 0x8dbaff,
            INK => 0x111b2b,
            DIM => 0xbfc2cb,
            MUTED => 0x999fa9,
            LINE => 0x454850,
            0xcaabff => 0xa7cbff,
            _ => value,
        }
    } else {
        value
    })
}
pub const BG: u32 = 0x211e2c;
pub const SIDE: u32 = 0x181620;
pub const CARD: u32 = 0x332e42;
pub const HEAD: u32 = 0x39334a;
pub const VOID: u32 = 0x2a2636;
pub const HOVER: u32 = 0x484057;
pub const PURPLE: u32 = 0xb88bff;
pub const INK: u32 = 0x1b1526;
pub const TEXT: u32 = 0xf5f2fc;
pub const DIM: u32 = 0xbcb4cf;
pub const MUTED: u32 = 0x978ea9;
pub const RED: u32 = 0xff879a;
pub const CUT: u32 = 0x502c40;
pub const MINT: u32 = 0x54e2ae;
pub const LINE: u32 = 0x464053;
pub const AMBER: u32 = 0xffda94;
pub type Cx<'a> = Context<'a, Mixer>;
pub fn row() -> Div {
    div().flex().items_center().min_w_0()
}
pub fn col() -> Div {
    div().flex().flex_col().min_w_0().min_h_0()
}
pub fn space() -> Div {
    div().flex_1()
}
pub fn txt(value: impl Into<SharedString>) -> Div {
    div().min_w_0().truncate().child(value.into())
}
pub fn bold(value: impl Into<SharedString>) -> Div {
    txt(value).font_weight(FontWeight::SEMIBOLD)
}
pub fn small(value: impl Into<SharedString>) -> Div {
    txt(value).text_size(px(12.)).text_color(rgb(DIM))
}
pub fn note(value: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(13.))
        .line_height(px(19.))
        .text_color(rgb(DIM))
        .child(value.into())
        .flex_shrink_0()
}
pub fn section(value: impl Into<SharedString>) -> Div {
    bold(value).mt(px(6.)).text_size(px(14.)).flex_shrink_0()
}
pub fn icon(path: &'static str, n: f32, color: u32) -> gpui::Svg {
    gpui::svg()
        .path(path)
        .size(px(n))
        .flex_shrink_0()
        .text_color(rgb(color))
}
pub fn tile(kind: &str, n: f32, output: bool) -> Div {
    let (name, mut color) = badge(kind);
    if output {
        color = 0xf3effd
    }
    row()
        .justify_center()
        .size(px(n))
        .rounded(px(n * 0.265))
        .flex_shrink_0()
        .bg(rgb(color))
        .child(icon(name, n * 0.61, INK))
}
struct Hint(SharedString);
impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .bg(rgb(SIDE))
            .border_1()
            .border_color(rgb(LINE))
            .rounded(px(7.))
            .px(px(10.))
            .py(px(6.))
            .shadow_md()
            .max_w(px(340.))
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(rgb(TEXT))
            .child(self.0.clone())
    }
}
pub(super) fn hint(
    label: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
    let label = label.into();
    move |_, cx| cx.new(|_| Hint(label.clone())).into()
}
pub fn tap(
    cx: &Cx,
    id: impl Into<SharedString>,
    body: Div,
    f: impl Fn(&mut Mixer, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    let label = id.into();
    #[cfg(feature = "visual-test")]
    visual::control(&label);
    body.id(label.clone())
        .debug_selector(|| label.to_string())
        .focusable()
        .tab_stop(true)
        .role(gpui::Role::Button)
        .aria_label(label)
        .cursor_pointer()
        .focus_visible(|s| s.border_1().border_color(rgb(PURPLE)))
        // GPUI turns Enter and Space into one click on release. Only keep the
        // press from also reaching page shortcuts.
        .on_key_down(|e, _, cx| {
            if matches!(e.keystroke.key.as_str(), "enter" | "space")
                && !e.keystroke.modifiers.modified()
            {
                cx.stop_propagation();
            }
        })
        .on_click(cx.listener(move |v, _, w, cx| {
            cx.stop_propagation();
            if v.busy.is_empty() {
                f(v, w, cx);
                cx.notify()
            }
        }))
}
pub fn action(
    cx: &Cx,
    label: impl Into<SharedString>,
    glyph: &'static str,
    primary: bool,
    f: impl Fn(&mut Mixer, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    let name = label.into();
    let fg = if primary { INK } else { TEXT };
    tap(
        cx,
        name.clone(),
        row()
            .gap(px(7.))
            .px(px(13.))
            .h(px(34.))
            .justify_center()
            .flex_shrink_0()
            .rounded(px(8.))
            .bg(rgb(if primary { PURPLE } else { HEAD }))
            .hover(move |s| s.bg(rgb(if primary { 0xcaabff } else { HOVER })))
            .text_color(rgb(fg))
            .when(!glyph.is_empty(), |d| d.child(icon(glyph, 15., fg)))
            .child(bold(name)),
        f,
    )
}
pub fn tool(
    cx: &Cx,
    label: impl Into<SharedString>,
    glyph: &'static str,
    f: impl Fn(&mut Mixer, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    tool_as(cx, label.clone(), label, glyph, f)
}
/// A tool whose label changes with its state. The fixed ID keeps keyboard
/// focus on the button when pressing it changes the label.
pub fn tool_as(
    cx: &Cx,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    glyph: &'static str,
    f: impl Fn(&mut Mixer, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    tap(
        cx,
        id,
        row()
            .justify_center()
            .size(px(33.))
            .rounded(px(8.))
            .flex_shrink_0()
            .bg(rgb(HEAD))
            .hover(|s| s.bg(rgb(HOVER)))
            .child(icon(glyph, 17., TEXT)),
        f,
    )
    .aria_label(label.clone())
    .tooltip(hint(label))
}
pub fn option(
    cx: &Cx,
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    chosen: bool,
    f: impl Fn(&mut Mixer, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    let hint = detail.into();
    let label = label.into();
    tap(
        cx,
        id,
        row()
            .w_full()
            .min_h(px(39.))
            .rounded(px(7.))
            .flex_shrink_0()
            .px(px(10.))
            .py(px(6.))
            .gap(px(10.))
            .when(chosen, |d| {
                d.relative().bg(rgb(0x46395e)).child(
                    div()
                        .absolute()
                        .left_0()
                        .h(px(17.))
                        .w(px(3.))
                        .rounded_full()
                        .bg(rgb(PURPLE)),
                )
            })
            .hover(|d| d.bg(rgb(HOVER)))
            .child(txt(label.clone()).flex_1())
            .when(!hint.is_empty(), |d| {
                d.child(small(hint).max_w(gpui::relative(0.47)))
            })
            .child(icon(
                if chosen { "check" } else { "chevron-right" },
                15.,
                if chosen { MINT } else { MUTED },
            )),
        f,
    )
    .aria_label(label)
    .aria_selected(chosen)
}
pub fn toggle(
    cx: &Cx,
    label: impl Into<SharedString>,
    on: bool,
    f: impl Fn(&mut Mixer, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    tap(
        cx,
        label.clone(),
        row()
            .h(px(38.))
            .rounded(px(7.))
            .px(px(8.))
            .flex_shrink_0()
            .gap(px(10.))
            .hover(|d| d.bg(rgb(HOVER)))
            .child(txt(label).flex_1())
            .child(
                row()
                    .w(px(34.))
                    .h(px(19.))
                    .px(px(3.))
                    .rounded_full()
                    .bg(rgb(if on { PURPLE } else { 0x615971 }))
                    .when(on, |d| d.justify_end())
                    .child(
                        div()
                            .size(px(13.))
                            .rounded_full()
                            .bg(rgb(if on { INK } else { TEXT })),
                    ),
            ),
        f,
    )
    .role(gpui::Role::Switch)
    .aria_toggled(on.into())
}
pub fn card() -> Div {
    col()
        .flex_shrink_0()
        .gap(px(7.))
        .rounded(px(11.))
        .p(px(13.))
        .bg(rgb(CARD))
}
pub fn meter(amp: f32) -> f32 {
    ((60. + 20. * amp.max(0.00001).log10()) / 60.).clamp(0., 1.)
}
impl Mixer {
    fn parameter_steps(&self, id: u32) -> u64 {
        self.params
            .iter()
            .find(|x| x["id"] == id)
            .and_then(|x| x["steps"].as_u64())
            .unwrap_or(0)
    }

    fn route_name(&self, route: Route) -> String {
        let p = self.s.p();
        match route {
            Route::Channel(i) => p.bus(false, i).name.clone(),
            Route::Master(j) => p.bus(true, j).name.clone(),
            Route::Send(i, j) => format!("{} in {}", p.bus(false, i).name, p.bus(true, j).name),
        }
    }
    /// What a screen reader calls a slider. IDs only need to be unique.
    fn slider_name(&self, target: Slider) -> String {
        use hardware::Control;
        use panels::soundboard::EditParam;
        match target {
            Slider::Level(route) => return format!("{} volume", self.route_name(route)),
            Slider::Device(j, k) => {
                let device = self.s.p().outputs(j).nth(k);
                return format!("{} volume", device.map_or("Output", |d| d.name.as_str()));
            }
            Slider::Parameter(id) => {
                let param = self.params.iter().find(|x| x["id"] == id);
                return param
                    .and_then(|x| x["name"].as_str())
                    .unwrap_or("Parameter")
                    .to_owned();
            }
            Slider::Gate(_) => "Noise gate threshold",
            Slider::Bass(_) => "Bass",
            Slider::Treble(_) => "Treble",
            Slider::Hardware(Control::Input) => "Microphone gain",
            Slider::Hardware(Control::Headphones) => "Headphone volume",
            Slider::Hardware(Control::Monitor) => "Microphone monitoring mix",
            Slider::Board(EditParam::Master) => "Soundboard volume",
            Slider::Board(EditParam::Volume) => "Sound volume",
            Slider::Board(EditParam::Start) => "Start position",
            Slider::Board(EditParam::End) => "End position",
            Slider::Board(EditParam::FadeIn) => "Fade in",
            Slider::Board(EditParam::FadeOut) => "Fade out",
        }
        .to_owned()
    }

    pub fn set_slider(&mut self, target: Slider, t: f32) {
        if !self.busy.is_empty() {
            return;
        }
        let p = &mut self.s.w.profile;
        let t = t.clamp(0., 1.);
        match target {
            Slider::Hardware(control) => {
                self.hardware.stage(control, t);
                return;
            }
            Slider::Device(j, k) => {
                self.change_output(j, k, Some((t * 100.).round() / 100.));
                return;
            }
            Slider::Board(param) => {
                self.set_board_param(param, t);
                return;
            }
            Slider::Level(route) => {
                let Some(l) = p.route(route) else { return };
                let gain = (t * 150.).round() / 100.;
                if l.gain == gain {
                    return;
                }
                l.gain = gain;
            }
            Slider::Gate(i) => p.channels[i].effects.gate = Some((t * 63. - 75.).round()),
            Slider::Bass(i) => p.channels[i].effects.bass = (t * 24. - 12.).round(),
            Slider::Treble(i) => p.channels[i].effects.treble = (t * 24. - 12.).round(),
            Slider::Parameter(id) => {
                let steps = self.parameter_steps(id) as f64;
                let value = if steps > 0. {
                    (t as f64 * steps).round() / steps
                } else {
                    t as f64
                };
                self.overrides.insert(id, value);
                return;
            }
        }
        self.change_levels()
    }
    pub fn slide_to(&mut self, point: gpui::Point<gpui::Pixels>) {
        if let Some(d) = &self.drag {
            let distance = if d.vertical {
                f32::from(point.y)
            } else {
                f32::from(point.x)
            } - d.left;
            let ratio = distance / d.width.max(1.);
            self.set_slider(d.target, if d.vertical { 1. - ratio } else { ratio })
        }
    }
    pub fn slider(
        &self,
        cx: &Cx,
        target: Slider,
        pos: f32,
        peaks: Option<[f32; 2]>,
        muted: bool,
    ) -> Stateful<Div> {
        self.slider_axis(cx, target, pos, peaks, muted, false)
    }
    pub(super) fn slider_axis(
        &self,
        cx: &Cx,
        target: Slider,
        pos: f32,
        peaks: Option<[f32; 2]>,
        muted: bool,
        vertical: bool,
    ) -> Stateful<Div> {
        let measured = Rc::new(Cell::new((0., 1.)));
        #[cfg(feature = "visual-test")]
        visual::control(&format!("Fader {target:?}"));
        let track = measured.clone();
        let meter_color = if muted { 0x875264 } else { MINT };
        let thumb = if muted { 0x927591 } else { PURPLE };
        let auto_hide = matches!(target, Slider::Level(Route::Send(..)))
            && self.s.p().hide_sliders
            && self.panel.is_none()
            && self.menu.is_none()
            && !self.s.p().compact
            && !self.drag.as_ref().is_some_and(|d| d.target == target);
        let rail = div()
            .relative()
            .when(vertical, |d| d.h_full().w(px(14.)))
            .when(!vertical, |d| d.w_full().h(px(14.)))
            .bg(rgb(if muted { 0x654258 } else { 0x4b445c }))
            .rounded_full()
            .overflow_hidden()
            .when_some(peaks, |d, peak| {
                d.children((0..2).map(|i| {
                    div()
                        .absolute()
                        .when(vertical, |d| {
                            d.bottom_0()
                                .left(px(2. + i as f32 * 6.))
                                .w(px(4.))
                                .h(gpui::relative(meter(peak[i])))
                        })
                        .when(!vertical, |d| {
                            d.left_0()
                                .top(px(2. + i as f32 * 6.))
                                .h(px(4.))
                                .w(gpui::relative(meter(peak[i])))
                        })
                        .bg(rgb(meter_color))
                        .rounded_full()
                }))
            })
            .when(peaks.is_none(), |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .h_full()
                        .w(gpui::relative(pos))
                        .rounded_full()
                        .bg(rgb(0x805cba)),
                )
            })
            .child(
                div()
                    .absolute()
                    .when(vertical, |d| {
                        d.bottom(gpui::relative(2. / 3.))
                            .left(px(2.))
                            .right(px(2.))
                            .h(px(1.))
                    })
                    .when(!vertical, |d| {
                        d.left(gpui::relative(if peaks.is_some() { 2. / 3. } else { 0.5 }))
                            .top(px(2.))
                            .bottom(px(2.))
                            .w(px(1.))
                    })
                    .bg(rgba(0xffffff55)),
            );
        let id = format!("Slide {target:?}");
        let value_label = if matches!(target, Slider::Level(_)) {
            db(pos * 1.5)
        } else {
            format!("{:.0}%", pos * 100.)
        };
        row()
            .relative()
            .when(vertical, |d| d.w(px(36.)).justify_center())
            .when(!vertical, |d| d.h(px(32.)))
            .flex_1()
            .cursor_pointer()
            .group("rail")
            .id(SharedString::from(id.clone()))
            .debug_selector(|| id.clone())
            .role(gpui::Role::Slider)
            .aria_label(self.slider_name(target))
            .aria_value(value_label.clone())
            .focusable()
            .tab_stop(true)
            .focus_visible(|d| d.rounded(px(8.)).bg(rgb(HEAD)))
            .child(rail.when(auto_hide, |d| {
                d.invisible().group_hover("rail", |d| d.visible())
            }))
            .when(auto_hide, |d| {
                d.child(
                    row()
                        .absolute()
                        .inset_0()
                        .justify_center()
                        .group_hover("rail", |d| d.invisible())
                        .child(
                            small(format!("{:.0}%", pos * 150.)).text_color(rgb(if muted {
                                RED
                            } else {
                                TEXT
                            })),
                        ),
                )
            })
            .child(
                div()
                    .absolute()
                    .when(auto_hide, |d| {
                        d.invisible().group_hover("rail", |d| d.visible())
                    })
                    .when(vertical, |d| {
                        d.left(px(5.))
                            .bottom(gpui::relative(pos.clamp(0., 1.)))
                            .mb(-px(5.))
                            .w(px(26.))
                            .h(px(10.))
                    })
                    .when(!vertical, |d| {
                        d.left(gpui::relative(pos.clamp(0., 1.)))
                            .ml(-px(6.5))
                            .top(px(9.5))
                            .size(px(13.))
                    })
                    .rounded_full()
                    .bg(rgb(thumb)),
            )
            .child(
                gpui::canvas(
                    move |b, _, _| {
                        track.set(if vertical {
                            (f32::from(b.origin.y), f32::from(b.size.height))
                        } else {
                            (f32::from(b.origin.x), f32::from(b.size.width))
                        })
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .when(!vertical && matches!(target, Slider::Level(_)), |d| {
                d.child(
                    div()
                        .absolute()
                        .bg(rgb(SIDE))
                        .rounded(px(4.))
                        .px(px(4.))
                        .text_size(px(10.))
                        .text_color(rgb(TEXT))
                        .right_0()
                        .top(-px(11.))
                        .invisible()
                        .group_hover("rail", |d| d.visible())
                        .child(value_label),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, e: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if !v.busy.is_empty() {
                        return;
                    }
                    let (left, width) = measured.get();
                    if e.click_count >= 2 {
                        v.drag = None;
                        if let Slider::Parameter(id) = target {
                            v.overrides.remove(&id);
                            cx.notify();
                            return;
                        }
                        v.set_slider(
                            target,
                            match target {
                                Slider::Level(_) => 2. / 3.,
                                Slider::Device(..) => 1.,
                                Slider::Hardware(control) => v.hardware.saved_level(control),
                                Slider::Board(param) => param.default_level(),
                                // -48 dB, the threshold a new gate starts at.
                                Slider::Gate(_) => 27. / 63.,
                                Slider::Bass(_) | Slider::Treble(_) | Slider::Parameter(_) => 0.5,
                            },
                        )
                    } else {
                        v.drag = Some(Drag {
                            target,
                            left,
                            width,
                            vertical,
                        });
                        v.slide_to(e.position)
                    }
                    cx.notify();
                }),
            )
            .on_key_down(cx.listener(move |v, e: &gpui::KeyDownEvent, _, cx| {
                let d = match e.keystroke.key.as_str() {
                    "left" | "down" => -1.,
                    "right" | "up" => 1.,
                    _ => return,
                };
                v.set_slider(
                    target,
                    pos + d / match target {
                        Slider::Level(_) => 150.,
                        Slider::Device(..) | Slider::Hardware(_) => 100.,
                        Slider::Parameter(id) => match v.parameter_steps(id) {
                            0 if e.keystroke.modifiers.shift => 1000.,
                            0 => 100.,
                            n => n as f32,
                        },
                        _ => 24.,
                    },
                );
                cx.stop_propagation();
                cx.notify()
            }))
    }
    fn change_output(&mut self, j: usize, k: usize, gain: Option<f32>) {
        let p = self.s.p();
        if j >= p.mixes.len() {
            return;
        }
        let Some(device) = p.outputs(j).nth(k) else {
            return;
        };
        let mut value = p.device_level(&device.id);
        if let Some(gain) = gain {
            if value.gain == gain {
                return;
            }
            value.gain = gain
        } else {
            value.mute = !value.mute
        }
        let id = device.id.clone();
        match self.s.set_device_level(&id, value) {
            Ok(()) => self.changed(),
            Err(e) => self.error = e,
        }
    }
    pub(super) fn device_fader(&self, j: usize, k: usize, cx: &Cx) -> Div {
        let p = self.s.p();
        let Some(device) = p.outputs(j).nth(k) else {
            return div();
        };
        let value = p.device_level(&device.id);
        let caption = if value.mute { "Unmute" } else { "Mute" };
        row()
            .flex_shrink_0()
            .gap(px(11.))
            .px(px(10.))
            .h(px(36.))
            .rounded(px(7.))
            .bg(rgb(if value.mute { CUT } else { VOID }))
            .child(
                tool_as(
                    cx,
                    format!("Mute output {}", device.name),
                    format!("{caption} output {}", device.name),
                    if value.mute { "volume-x" } else { "volume-2" },
                    move |v, _, _| v.change_output(j, k, None),
                )
                .size(px(26.)),
            )
            .child(self.slider(cx, Slider::Device(j, k), value.gain, None, value.mute))
            .child(
                small(format!("{:.0}%", value.gain * 100.))
                    .w(px(38.))
                    .text_color(rgb(if value.mute { RED } else { TEXT })),
            )
    }
    pub(super) fn mute_button(&self, cx: &Cx, r: Route, l: hypewave::dsp::Level) -> Stateful<Div> {
        let caption = if l.mute { "Unmute" } else { "Mute" };
        tap(
            cx,
            format!("Mute {r:?}"),
            row()
                .justify_center()
                .size(px(28.))
                .rounded(px(7.))
                .flex_shrink_0()
                .hover(|d| d.bg(rgb(HOVER)))
                .when(l.mute, |d| d.border_1().border_color(rgb(0x97536b)))
                .child(icon(
                    if l.mute { "volume-x" } else { "volume-2" },
                    16.,
                    if l.mute { RED } else { 0xe1dcec },
                )),
            move |v, _, _| {
                if !v.busy.is_empty() {
                    return;
                }
                if let Some(l) = v.s.w.profile.route(r) {
                    l.mute = !l.mute;
                    v.change_levels()
                }
            },
        )
        .aria_label(format!("{caption} {}", self.route_name(r)))
    }
    pub fn fader(&self, cx: &Cx, r: Route, l: hypewave::dsp::Level, peaks: [f32; 2]) -> Div {
        row()
            .gap(px(7.))
            .child(self.mute_button(cx, r, l))
            .child(self.slider(cx, Slider::Level(r), l.gain / 1.5, Some(peaks), l.mute))
    }
}
