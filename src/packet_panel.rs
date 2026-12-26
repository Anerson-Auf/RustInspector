use super::*;
use crate::{locale::t, packets::Packet};
impl Inspector {
    pub(super) fn packet_controls(&self, cx: &mut Cx) -> Div {
        let running = self.packets.running();
        let owner = self.packets.owner.as_ref();
        let target = if running {
            owner
        } else {
            self.packet_candidate.as_ref().or(owner)
        };
        let chip = |label, sel| button(label, sel).px(px(8.)).h(px(26.)).text_size(px(12.));

        let mut r = row().gap_1();
        if let Some(p) = target {
            let p = p.clone();
            r = r.child(
                small(format!("{} · {}", p.key.0, p.name))
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(MINT)),
            );
            if running {
                r = r.child(chip("Stop", true).on_click(cx.listener(|s, _, _, cx| {
                    s.packets.stop();
                    s.request(false, cx)
                })))
            } else {
                r = r.child(
                    chip("Start", true).on_click(cx.listener(move |s, _, w, cx| {
                        s.view.reset_activity();
                        s.input.update(cx, |i, cx| i.set_value("", w, cx));
                        s.scope_to(&p);
                        s.packets.start(&p);
                        s.filter_change(cx)
                    })),
                )
            }
        }
        if !running {
            r = r.child(
                chip("Choose process", false)
                    .on_click(cx.listener(|s, _, w, cx| s.switch(Live, w, cx))),
            );
            if owner.is_some() {
                r = r.child(chip("Clear", false).on_click(cx.listener(|s, _, w, cx| {
                    s.packets = Default::default();
                    s.view.reset_activity();
                    s.input.update(cx, |i, cx| i.set_value("", w, cx));
                    s.filter_change(cx)
                })))
            }
        }
        r
    }
    pub(super) fn packet_level(&self, cx: &mut Cx) -> Stateful<Div> {
        button("Packets", self.view.filter.level == 3)
            .text_size(px(12.))
            .h(px(26.))
            .px(px(8.))
            .on_click(cx.listener(|s, _, w, cx| {
                s.view.reset_activity();
                s.input.update(cx, |i, cx| i.set_value("", w, cx));
                s.view.filter.level = 3;
                s.filter_change(cx)
            }))
    }

    pub(super) fn read_context(&self, p: &Process, cx: &mut Cx) -> Div {
        let (files, size) = self.frame.reads;
        if files == 0 || self.frame.revision != self.view.revision {
            return div();
        }
        let p = p.clone();
        col()
            .flex_shrink_0()
            .gap_1()
            .bg(rgb(BG))
            .rounded(px(7.))
            .p_2()
            .child(small(crate::locale::localized!(
                "Prior 60 s · {} files · {} requested",
                "За 60 с до отправки · файлов {} · запрос на {}",
                files,
                bytes(size)
            )))
            .child(small(t("Reads do not prove these files were sent.")))
            .child(
                row().child(button("Process reads", false).on_click(cx.listener(
                    move |s, _, w, cx| {
                        s.switch(Files, w, cx);
                        s.scope_to(&p);
                        s.view.filter.level = 2;
                        s.view.filter.kind = 3;
                        s.view.filter.before_send = Some(p.seen);
                        s.filter_change(cx)
                    },
                ))),
            )
    }

    pub(super) fn packet_detail(&self, p: &Process, a: &Packet, cx: &mut Cx) -> Stateful<Div> {
        let part = self.packet_part;
        let mut pane = col()
            .id(("packet", p.entry.row as usize))
            .w(px(332.))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(LINE))
            .p_3()
            .gap_2()
            .overflow_y_scroll()
            .child(
                row()
                    .justify_between()
                    .child(div().text_color(rgb(MINT)).child(format!(
                        "{}  ·  {}",
                        a.protocol,
                        bytes(p.tx)
                    )))
                    .child(button("Close", false).on_click(cx.listener(|s, _, _, cx| s.close(cx)))),
            )
            .child(div().child(p.target.clone()))
            .child(small(format!("{} · PID {}", p.name, p.key.0)).truncate())
            .child(
                row().gap_1().flex_shrink_0().children(
                    ["Overview", "Headers", "Payload", "Hex"]
                        .into_iter()
                        .enumerate()
                        .map(|(i, name)| {
                            button(name, i == part)
                                .h(px(26.))
                                .px(px(7.))
                                .text_size(px(12.))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.packet_part = i;
                                    cx.notify()
                                }))
                        }),
                ),
            );
        if part == 0 {
            pane = pane
                .child(small(stamp(p.seen, true)))
                .child(small(format!("{}  {}", t("Local"), a.local)))
                .child(small(t(if a.hidden {
                    "Encrypted or binary · content hidden"
                } else {
                    "Text preview · masking is best effort"
                })))
                .child(self.read_context(p, cx));
        } else if a.hidden {
            pane = pane.child(small(t("Encrypted or binary · content hidden")))
        } else {
            let data = match part {
                1 => a.headers.clone(),
                2 => a.payload.clone(),
                _ => a.hex(),
            };
            if part == 3 {
                pane = pane.child(small(t("Hex of masked preview")))
            }
            if data.is_empty() {
                pane = pane.child(small(t("No data in this packet")))
            } else {
                pane = pane.child(
                    div()
                        .flex_shrink_0()
                        .p_2()
                        .rounded(px(6.))
                        .bg(rgb(BG))
                        .font_family("Consolas")
                        .text_size(px(12.))
                        .child(data),
                )
            }
            if a.truncated {
                pane = pane.child(small(t("First 2 KiB only")))
            }
        }
        pane.child(
            row().child(button("Copy packet preview", false).on_click(cx.listener({
                let text = a.text();
                move |s, _, _, cx| s.copy_text(&text, cx)
            }))),
        )
    }
}
