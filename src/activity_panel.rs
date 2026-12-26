use super::*;
use crate::{
    activity::{LEVELS, PERIODS, PROTOCOLS},
    files::OPS,
};

fn result(code: Option<u32>) -> String {
    match code {
        None => "—".into(),
        Some(0) => crate::locale::t("Success").into(),
        Some(0xc0000022) => crate::locale::t("Access denied").into(),
        Some(0xc0000034 | 0xc000003a) => crate::locale::t("Not found").into(),
        Some(0xc0000043) => crate::locale::t("In use").into(),
        Some(code) => format!("0x{code:08X}"),
    }
}

fn time(t: i64) -> String {
    format!("{}.{:03}", stamp(t, false), t / 10_000 % 1000)
}

impl Inspector {
    pub(super) fn activity_columns(&self, narrow: bool) -> Vec<(&'static str, f32)> {
        let file = self.view.tab == Files;
        let level = self.view.filter.level;
        let mut cols = vec![
            (
                if level >= 2 { "Time" } else { "Last seen" },
                if level >= 2 { 105. } else { 124. },
            ),
            ("Process", if narrow { 116. } else { 145. }),
        ];
        if !narrow {
            cols.push(("PID", 65.));
        }
        if level > 0 {
            cols.push((
                if file { "Operation" } else { "Protocol" },
                if file { 128. } else { 92. },
            ));
        }
        cols.push((if file { "Path" } else { "Address" }, 0.));
        if level < 2 {
            cols.push(("Events", 72.));
        }
        if file {
            cols.push(("Size", 92.));
            if level >= 2 && !narrow {
                cols.push(("Result", 102.));
            }
        } else {
            if level == 3 {
                cols.push(("Out", 85.))
            } else {
                cols.extend([("In", 85.), ("Out", 85.)]);
            }
        }
        cols
    }
    pub(super) fn activity_cells(&self, p: &Process, narrow: bool) -> Vec<String> {
        let file = self.view.tab == Files;
        let level = self.view.filter.level;
        let mut cells = vec![
            if level >= 2 {
                time(p.seen)
            } else {
                stamp(p.seen, true)
            },
            p.name.clone(),
        ];
        if !narrow {
            cells.push(p.key.0.to_string())
        }
        if level > 0 {
            cells.push(crate::locale::t(&p.entry.kind).to_owned())
        }
        cells.push(p.target.clone());
        if level < 2 {
            cells.push(p.entry.count.to_string())
        }
        if level != 3 {
            cells.push(bytes(p.rx));
        }
        if file {
            if level >= 2 && !narrow {
                cells.push(result(p.entry.status))
            }
        } else {
            cells.push(bytes(p.tx))
        }
        cells
    }
    pub(super) fn filter_change(&mut self, cx: &mut Cx) {
        self.view.page = 0;
        self.view.filter.anchor = None;
        self.request(true, cx)
    }
    pub(super) fn toolbar(&self, cx: &mut Cx) -> Div {
        let f = &self.view.filter;
        let file = self.view.tab == Files;
        let packet = !file && f.level == 3;
        let types: &[&str] = if file { &OPS } else { &PROTOCOLS };
        let chip = |label, selected| {
            button(label, selected)
                .px(px(8.))
                .h(px(26.))
                .text_size(px(12.))
        };
        let mut bar = col()
            .flex_shrink_0()
            .px_3()
            .pb_2()
            .gap_1()
            .child(
                row()
                    .gap_1()
                    .child(small(crate::locale::t("View")).mr_1())
                    .children(LEVELS.iter().enumerate().map(|(i, &name)| {
                        chip(name, i == f.level).on_click(cx.listener(move |s, _, _, cx| {
                            if s.view.filter.level == 3 {
                                s.view.filter.kind = 0
                            }
                            s.view.filter.level = i;
                            s.filter_change(cx)
                        }))
                    }))
                    .when(!file, |d| d.child(self.packet_level(cx)))
                    .child(div().w(px(1.)).h(px(15.)).mx_2().bg(rgb(LINE)))
                    .children(PERIODS.iter().enumerate().filter(|_| !packet).map(
                        |(i, &(name, _))| {
                            chip(name, f.before_send.is_none() && i == f.period).on_click(
                                cx.listener(move |s, _, _, cx| {
                                    s.view.filter.before_send = None;
                                    s.view.filter.period = i;
                                    s.filter_change(cx)
                                }),
                            )
                        },
                    ))
                    .when(packet, |d| {
                        d.child(
                            small(crate::locale::t(self.packets.status()))
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(if self.packets.running() { MINT } else { GOLD })),
                        )
                    })
                    .child(div().flex_1())
                    .child(chip(crate::locale::t("Reset"), false).on_click(cx.listener(
                        |s, _, w, cx| {
                            s.view.reset_activity();
                            s.input.update(cx, |i, cx| i.set_value("", w, cx));
                            s.filter_change(cx)
                        },
                    ))),
            )
            .child(
                row()
                    .gap_1()
                    .children(
                        types
                            .iter()
                            .enumerate()
                            .filter(|(i, _)| !packet || *i != 1)
                            .map(|(i, &name)| {
                                chip(name, i == f.kind).on_click(cx.listener(move |s, _, _, cx| {
                                    s.view.filter.kind = i;
                                    s.filter_change(cx)
                                }))
                            }),
                    )
                    .when(packet, |d| {
                        d.child(div().w(px(1.)).h(px(15.)).mx_2().bg(rgb(LINE)))
                            .child(self.packet_controls(cx).min_w_0())
                    })
                    .when(file, |d| {
                        d.child(
                            chip(
                                if f.failed {
                                    crate::locale::t("✓ Errors")
                                } else {
                                    crate::locale::t("Errors")
                                },
                                f.failed,
                            )
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.view.filter.failed = !s.view.filter.failed;
                                s.filter_change(cx)
                            })),
                        )
                    }),
            );
        if self.view.run.is_some() && !packet {
            bar =
                bar.child(
                    row()
                        .gap_2()
                        .when_some(f.before_send, |r, at| {
                            r.child(
                                small(format!(
                                    "{} – {}",
                                    stamp(at - 600000000, false),
                                    stamp(at, false)
                                ))
                                .text_color(rgb(GOLD)),
                            )
                        })
                        .child(small(f.scope.clone()).truncate().text_color(rgb(MINT)))
                        .child(chip(crate::locale::t("All processes"), false).on_click(
                            cx.listener(|s, _, _, cx| {
                                s.view.run = None;
                                s.view.filter.scope.clear();
                                s.filter_change(cx)
                            }),
                        )),
                )
        }
        bar
    }
    pub(super) fn activity_detail(&self, p: &Process, cx: &mut Cx) -> Stateful<Div> {
        let file = self.view.tab == Files;
        let level = self.view.filter.level;
        let info = &p.entry;
        let title = if level == 0 {
            if file {
                crate::locale::t("File")
            } else {
                crate::locale::t("Address")
            }
        } else {
            crate::locale::t(&info.kind)
        };
        let mut d = col()
            .id(("activity-details", info.row as usize))
            .w(px(332.))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(LINE))
            .p_4()
            .gap_2()
            .overflow_y_scroll()
            .child(
                row()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(16.))
                            .text_color(rgb(MINT))
                            .child(title.to_string()),
                    )
                    .child(
                        button(crate::locale::t("Close"), false)
                            .on_click(cx.listener(|s, _, _, cx| s.close(cx))),
                    ),
            )
            .child(div().child(p.target.clone()))
            .child(small(format!("{}   ·   PID {}", p.name, p.key.0)))
            .child(small(crate::locale::localized!(
                "Started   {}",
                "Запуск   {}",
                stamp(p.key.1, true)
            )))
            .child(small(format!(
                "{}   {}",
                if level >= 2 {
                    crate::locale::t("Event")
                } else {
                    crate::locale::t("Last seen")
                },
                stamp(p.seen, true)
            )))
            .when(level < 2, |d| {
                d.child(crate::locale::localized!(
                    "Events   {}",
                    "Событий   {}",
                    info.count
                ))
            });
        if file {
            if p.rx > 0 {
                d = d.child(crate::locale::localized!(
                    "Requested   {}",
                    "Запрошено   {}",
                    bytes(p.rx)
                ))
            }
            if level >= 2 {
                if let Some(pos) = info.offset {
                    d = d.child(crate::locale::localized!(
                        "Offset   {pos} B",
                        "Смещение   {pos} Б"
                    ))
                }
                d = d.child(if let Some(status) = info.status {
                    format!("{}   ·   0x{status:08X}", result(Some(status)))
                } else {
                    crate::locale::t("Result unavailable").to_string()
                });
            }
        } else {
            if p.rx + p.tx > 0 {
                d = d.child(crate::locale::localized!(
                    "Received {}   ·   Sent {}",
                    "Принято {}   ·   Отправлено {}",
                    bytes(p.rx),
                    bytes(p.tx)
                ))
            }
            if level >= 2 && !info.extra.is_empty() {
                d = d.child(crate::locale::metadata(&info.extra))
            }
        }
        let target = p.target.clone();
        let other = p.target.clone();
        d = d.child(
            row()
                .flex_shrink_0()
                .gap_1()
                .child(
                    button(crate::locale::t("Copy"), false).on_click(cx.listener(
                        move |s, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(target.clone()));
                            s.message = crate::locale::t("Copied").into();
                            cx.notify()
                        },
                    )),
                )
                .child(
                    button(
                        if file {
                            crate::locale::t("Filter by path")
                        } else {
                            crate::locale::t("Filter by address")
                        },
                        false,
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.input
                            .update(cx, |i, cx| i.set_value(other.clone(), w, cx));
                        s.view.filter_target(&other);
                        s.filter_change(cx)
                    })),
                ),
        );
        if !file && level == 2 && p.tx > 0 {
            d = d.child(self.read_context(p, cx))
        }
        if self.view.run.is_none() {
            let run = p.key;
            let name = format!("{} · PID {} · {}", p.name, p.key.0, stamp(p.key.1, true));
            d = d.child(row().child(
                button(crate::locale::t("Only this process"), false).on_click(cx.listener(
                    move |s, _, _, cx| {
                        s.view.run = Some(run);
                        s.view.filter.scope = name.clone();
                        s.filter_change(cx)
                    },
                )),
            ))
        }
        if level < 2 {
            let run = p.key;
            let name = format!("{} · PID {} · {}", p.name, p.key.0, stamp(p.key.1, true));
            let path = p.target.clone();
            d =
                d.child(
                    row().child(button(crate::locale::t("Show details"), true).on_click(
                        cx.listener(move |s, _, w, cx| {
                            s.input.update(cx, |i, cx| i.set_value(path.clone(), w, cx));
                            s.view.filter_target(&path);
                            s.view.run = Some(run);
                            s.view.filter.scope = name.clone();
                            s.view.filter.level = 2;
                            s.filter_change(cx)
                        }),
                    )),
                )
        }
        d
    }
}
