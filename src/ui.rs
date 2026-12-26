use crate::{
    Process,
    monitor::{Frame, Tab, Tab::*, View},
    stamp, update, windows,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{
        Theme, ThemeMode,
        input::{Input, InputEvent, InputState},
    },
    *,
};
use std::sync::mpsc;

const BG: u32 = 0x101317;
const PANEL: u32 = 0x161a20;
const LINE: u32 = 0x272d35;
const MUTED: u32 = 0xa0abb9;
const TEXT: u32 = 0xe6eaf0;
const MINT: u32 = 0x60debf;
const GOLD: u32 = 0xffc781;
#[path = "activity_panel.rs"]
mod activity_panel;
#[path = "update_panel.rs"]
mod update_panel;
const TABS: [(Tab, &str); 7] = [
    (Live, "Processes"),
    (Past, "History"),
    (Net, "Network"),
    (Files, "Files"),
    (Load, "Activity"),
    (Startup, "Startup"),
    (Growth, "Memory growth"),
];
type Cx<'a> = Context<'a, Inspector>;
struct Inspector {
    settings: bool,
    levels: [usize; 2],
    frame: Frame,
    view: View,
    tx: mpsc::Sender<View>,
    focus: FocusHandle,
    input: Entity<InputState>,
    scroll: UniformListScrollHandle,
    sort: usize,
    reverse: bool,
    confirm: bool,
    message: String,
    update: update::State,
    paused: bool,
    series: [std::collections::VecDeque<f32>; 4],
}

fn bytes(n: i64) -> String {
    if n == 0 {
        return "—".into();
    }
    let mut value = n as f64;
    let mut unit = crate::locale::t("B");
    for u in [
        crate::locale::t("KiB"),
        crate::locale::t("MiB"),
        crate::locale::t("GiB"),
        crate::locale::t("TiB"),
    ] {
        if value < 1024. {
            break;
        }
        unit = u;
        value /= 1024.;
    }
    format!("{value:.1} {unit}")
}

fn row() -> Div {
    div().flex().flex_row().items_center()
}
fn col() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}
fn small(t: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(MUTED))
        .child(t.into())
}
fn button(label: &'static str, selected: bool) -> Stateful<Div> {
    row()
        .id(label)
        .px(px(10.))
        .h(px(30.))
        .rounded(px(6.))
        .cursor_pointer()
        .whitespace_nowrap()
        .text_color(rgb(if selected { MINT } else { TEXT }))
        .when(selected, |d| {
            d.bg(rgb(0x19312f)).font_weight(FontWeight::SEMIBOLD)
        })
        .hover(|d| d.bg(rgb(0x27323a)))
        .active(|d| d.bg(rgb(0x30414a)))
        .child(crate::locale::t(label))
}
fn graph(values: impl Iterator<Item = f32>, color: u32, w: f32, h: f32) -> Div {
    let vals: Vec<f32> = values.collect();
    let max = vals.iter().copied().fold(0.01, f32::max);
    let step = w / vals.len().max(1) as f32;
    row()
        .w(px(w))
        .h(px(h))
        .items_end()
        .justify_end()
        .overflow_hidden()
        .children(vals.into_iter().map(|n| {
            div()
                .w(px((step - 1.).max(1.)))
                .mr(px(1.))
                .h(px((n / max * h).max(1.)))
                .rounded_t(px(1.))
                .bg(rgb(color))
        }))
}

fn load(p: &Process) -> (f32, &'static str) {
    let mut scores = [
        (p.cpu / 5., "CPU"),
        (p.input as f32 / 1048576., crate::locale::t("Read")),
        (p.output as f32 / 1048576., crate::locale::t("Write")),
        ((p.rx + p.tx) as f32 / 524288., crate::locale::t("Network")),
    ];
    scores.sort_by(|a, b| b.0.total_cmp(&a.0));
    scores[0]
}

impl Inspector {
    fn new(
        window: &mut Window,
        cx: &mut Cx,
        tx: mpsc::Sender<View>,
        rx: async_channel::Receiver<Frame>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::locale::t("Search  ·  Ctrl F"))
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.subscribe(&input, |s, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                s.view.search(&s.input.read(cx).value());
                s.request(true, cx);
            }
        })
        .detach();
        cx.spawn(async move |weak, cx| {
            while let Ok(frame) = rx.recv().await {
                if weak
                    .update(cx, |s, cx| {
                        if frame.revision != s.view.revision || s.paused {
                            return;
                        }
                        if s.frame.at != frame.at {
                            for (data, value) in s.series.iter_mut().zip(frame.stats) {
                                if data.len() == 32 {
                                    data.pop_front();
                                }
                                data.push_back(value);
                            }
                        }
                        s.frame = frame;
                        s.order();
                        cx.notify()
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let mut s = Self {
            settings: false,
            levels: [0; 2],
            frame: Frame::default(),
            view: View {
                language: crate::locale::russian(),
                ..Default::default()
            },
            tx,
            input,
            focus,
            scroll: UniformListScrollHandle::new(),
            sort: 2,
            reverse: true,
            confirm: false,
            message: String::new(),
            update: update::State::Idle,
            paused: false,
            series: Default::default(),
        };

        if std::env::args_os()
            .nth(1)
            .is_some_and(|arg| arg == "--updated" || arg == "--rollback")
        {
            let weak = cx.weak_entity();
            window.on_next_frame(move |_, cx| {
                if let Some(message) = update::windows::window_ready() {
                    let _ = weak.update(cx, |s, cx| {
                        s.message = message;
                        cx.notify()
                    });
                }
            });
        } else if !cfg!(feature = "preview")
            && !cfg!(debug_assertions)
            && std::env::var_os("RUSTINSPECTOR_NO_UPDATE").is_none()
        {
            s.check_updates(false, cx)
        }
        s
    }
    fn request(&mut self, reset: bool, cx: &mut Cx) {
        self.paused = false;
        self.confirm = false;
        if reset {
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            self.view.selected = None;
            self.frame.selected = None;
            self.frame.rows.clear();
        }
        self.view.revision += 1;
        if self.tx.send(self.view.clone()).is_err() {
            self.frame.error = crate::locale::t("Collection stopped · restart RustInspector").into()
        }
        cx.notify()
    }
    fn switch(&mut self, tab: Tab, window: &mut Window, cx: &mut Cx) {
        self.settings = false;
        if matches!(self.view.tab, Files | Net) {
            self.levels[usize::from(self.view.tab == Files)] = self.view.filter.level;
        }
        self.view.filter = Default::default();
        self.view.filter.level = self.levels[usize::from(tab == Files)];
        self.view.tab = tab;
        self.view.run = None;
        self.view.page = 0;
        self.sort = 2;
        self.reverse = true;
        self.input.update(cx, |i, cx| i.set_value("", window, cx));
        self.view.query.clear();
        window.focus(&self.focus, cx);
        self.request(true, cx)
    }
    fn select(&mut self, index: usize, cx: &mut Cx) {
        if let Some(p) = self.frame.rows.get(index) {
            self.view.offset = 0;
            self.view.latest_sample = None;
            self.view.selected = Some(p.clone());
            self.frame.selected = Some(p.clone());
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            self.request(false, cx)
        }
    }
    fn order(&mut self) {
        let v = &self.view;
        let rows = &mut self.frame.rows;
        if matches!(v.tab, Past | Net | Files) {
            return;
        }
        if !v.query.is_empty() {
            rows.retain(|p| {
                [&p.name, &p.path, &p.source, &p.flag]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&v.query))
                    || p.key.0.to_string().contains(&v.query)
            })
        }
        if v.tab == Startup {
            return;
        }
        if v.tab == Load {
            rows.retain(|p| load(p).0 > 0.01);
        }
        rows.sort_by(|a, b| {
            let ord = if v.tab == Load {
                load(b).0.total_cmp(&load(a).0)
            } else {
                let ord = match self.sort {
                    0 => a.name.cmp(&b.name),
                    1 => a.key.0.cmp(&b.key.0),
                    2 => a.cpu.total_cmp(&b.cpu),
                    3 => a.rss.cmp(&b.rss),
                    4 => a.input.cmp(&b.input),
                    5 => a.output.cmp(&b.output),
                    6 => a.peers.cmp(&b.peers),
                    _ => a.private.cmp(&b.private),
                };
                if self.reverse { ord.reverse() } else { ord }
            };
            ord.then(a.key.0.cmp(&b.key.0))
        });
    }

    fn columns(&self, narrow: bool) -> Vec<(&'static str, f32)> {
        match self.view.tab {
            Live if narrow => vec![("Process", 0.), ("PID", 70.), ("CPU", 74.), ("Memory", 98.)],
            Live => vec![
                ("Process", 0.),
                ("PID", 72.),
                ("CPU", 76.),
                ("Memory", 104.),
                ("Read/s", 102.),
                ("Write/s", 102.),
                ("TCP", 60.),
                ("Private", 106.),
            ],
            Past => vec![
                ("Process", 0.),
                ("PID", 68.),
                ("Started", 132.),
                ("Last seen", 136.),
                ("Status", 120.),
            ],
            Net | Files => self.activity_columns(narrow),
            Startup => vec![
                ("Name", 180.),
                ("Source", 176.),
                ("Command", 0.),
                ("Review", 188.),
            ],
            Growth => vec![
                ("Process", 0.),
                ("PID", 72.),
                ("Private", 110.),
                ("Change", 180.),
            ],
            Load => vec![
                ("Process", 0.),
                ("PID", 68.),
                ("Cause", 100.),
                ("CPU", 70.),
                ("Read/s", 98.),
                ("Write/s", 98.),
                ("Network/s", 96.),
            ],
        }
    }
    fn cells(&self, p: &Process, narrow: bool) -> Vec<String> {
        let name = p.name.clone();
        let pid = p.key.0.to_string();
        let cpu = if p.cpu < 0.05 {
            "—".to_string()
        } else {
            format!("{:.1}%", p.cpu)
        };
        match self.view.tab {
            Live => vec![
                name,
                pid,
                cpu,
                bytes(p.rss),
                bytes(p.input),
                bytes(p.output),
                p.peers.to_string(),
                bytes(p.private),
            ],
            Past => vec![
                name,
                pid,
                stamp(p.key.1, true),
                stamp(p.seen, true),
                if p.ended.is_some() {
                    crate::locale::t("Exited")
                } else if p.active {
                    crate::locale::t("Running")
                } else {
                    crate::locale::t("Unknown")
                }
                .into(),
            ],
            Net | Files => self.activity_cells(p, narrow),
            Startup => vec![name, p.source.clone(), p.path.clone(), p.flag.clone()],
            Growth => vec![name, pid, bytes(p.private), p.flag.clone()],
            Load => vec![
                name,
                pid,
                load(p).1.into(),
                cpu,
                bytes(p.input),
                bytes(p.output),
                bytes(p.rx + p.tx),
            ],
        }
    }

    fn table(&self, narrow: bool, cx: &mut Cx) -> Div {
        let cols = self.columns(narrow);
        let tab = self.view.tab;
        let cell = |width: f32| {
            div()
                .min_w_0()
                .px(px(7.))
                .truncate()
                .when(width == 0., |d| d.flex_1())
                .when(width > 0., |d| d.w(px(width)).flex_shrink_0())
        };
        let header = row()
            .h(px(33.))
            .px_2()
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .text_size(px(12.))
            .text_color(rgb(MUTED))
            .children(cols.iter().enumerate().map(|(i, &(title, width))| {
                let title = crate::locale::t(title);
                let sorted = tab == Live && i == self.sort;
                cell(width)
                    .id(("sort", i))
                    .child(if sorted {
                        format!("{title} {}", if self.reverse { "↓" } else { "↑" })
                    } else {
                        title.to_owned()
                    })
                    .when(sorted, |d| d.text_color(rgb(MINT)))
                    .when(tab == Live, |d| {
                        d.cursor_pointer()
                            .hover(|d| d.text_color(rgb(TEXT)))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.reverse = if s.sort == i { !s.reverse } else { i != 0 };
                                s.sort = i;
                                s.order();
                                s.scroll.scroll_to_item(0, ScrollStrategy::Top);
                                cx.notify()
                            }))
                    })
            }));
        let list = uniform_list(
            "process-list",
            self.frame.rows.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|index| {
                        let p = s.frame.rows.get(index)?;
                        let selected = s.view.selected.as_ref().is_some_and(|x| {
                            x.key == p.key
                                && (!matches!(tab, Net | Files) || p.entry.row == x.entry.row)
                        });
                        let key = p.key;
                        let data = s.cells(p, narrow);
                        let event = p.entry.row;
                        Some(
                            row()
                                .id(("process", index))
                                .px_2()
                                .w_full()
                                .h(px(31.))
                                .cursor_pointer()
                                .border_b_1()
                                .border_color(rgb(0x1d2229))
                                .when(selected, |d| d.bg(rgb(0x19312f)))
                                .when(!selected, |d| d.hover(|h| h.bg(rgb(0x20262d))))
                                .children(cols.iter().zip(data).enumerate().map(
                                    |(i, ((_, width), text))| {
                                        let color = match (tab, i) {
                                            (Live, 2) if p.cpu >= 5. => GOLD,
                                            (Live, 2) if p.cpu >= 1. => MINT,
                                            (Startup | Growth, 3) => GOLD,
                                            (Load, 2) | (Net, 3) => MINT,
                                            (_, 0) if selected => MINT,
                                            (_, 1) => MUTED,
                                            _ if text == "—" => 0x697788,
                                            _ => TEXT,
                                        };
                                        cell(*width)
                                            .text_color(rgb(color))
                                            .when(matches!(tab, Files | Net) && *width == 0., |c| {
                                                c.text_ellipsis_middle()
                                            })
                                            .when(
                                                tab == Files
                                                    && cols[i].0 == "Result"
                                                    && p.entry
                                                        .status
                                                        .is_some_and(|s| s >= 0x80000000),
                                                |c| c.text_color(rgb(GOLD)),
                                            )
                                            .when(
                                                matches!(tab, Net | Files)
                                                    && matches!(
                                                        cols[i].0,
                                                        "Operation" | "Protocol"
                                                    ),
                                                |c| c.text_color(rgb(MINT)),
                                            )
                                            .child(text)
                                    },
                                ))
                                .on_click(cx.listener(move |s, _, window, cx| {
                                    window.focus(&s.focus, cx);
                                    if s.frame
                                        .rows
                                        .get(index)
                                        .is_some_and(|p| p.key == key && p.entry.row == event)
                                    {
                                        s.select(index, cx)
                                    }
                                })),
                        )
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h_0();
        col()
            .flex_1()
            .overflow_hidden()
            .child(header)
            .when(self.frame.rows.is_empty(), |d| {
                d.child(
                    small(
                        if self.frame.revision != self.view.revision || self.frame.count == 0 {
                            crate::locale::t("Loading…")
                        } else if tab==Files && !self.frame.files_enabled{
                            crate::locale::t("No events. Run RustInspector as administrator to capture file activity.")
                        } else if tab == Growth && self.view.query.is_empty() {
                            crate::locale::t("No sustained growth detected. The first assessment takes 10 minutes.")
                        } else {
                            crate::locale::t("No matching records")
                        },
                    )
                    .p_5(),
                )
            })
            .child(list)
    }

    fn details(&self, p: &Process, cx: &mut Cx) -> Stateful<Div> {
        if matches!(self.view.tab, Net | Files)
            && let Some(source) = &self.view.selected
        {
            return self.activity_detail(source, cx);
        }
        let startup = self.view.tab == Startup;
        let mut pane = col()
            .id(("details", p.id as usize))
            .w(px(332.))
            .flex_shrink_0()
            .h_full()
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(LINE))
            .p_4()
            .gap_2()
            .overflow_y_scroll()
            .child(
                row()
                    .justify_between()
                    .child(small(if startup {
                        crate::locale::t("STARTUP")
                    } else {
                        crate::locale::t("PROCESS")
                    }))
                    .child(
                        button(crate::locale::t("Close"), false)
                            .on_click(cx.listener(|s, _, _, cx| s.close(cx))),
                    ),
            )
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(p.name.clone()),
            )
            .child(small(if p.path.is_empty() {
                crate::locale::t("Path unavailable").into()
            } else {
                p.path.clone()
            }));
        if !p.path.is_empty() {
            let path = p.path.clone();
            pane = pane.child(
                row().child(
                    button(crate::locale::t("Copy"), false).on_click(cx.listener(
                        move |s, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(path.clone()));
                            s.message = crate::locale::t("Copied").into();
                            cx.notify()
                        },
                    )),
                ),
            );
        }
        if !p.flag.is_empty() {
            pane = pane.child(div().text_color(rgb(GOLD)).child(p.flag.clone()))
        }
        if startup {
            return pane
                .child(small(p.source.clone()))
                .child(small(crate::locale::t(
                    "Review the command manually. RustInspector never executes it.",
                )));
        }
        pane = pane.child(small(crate::locale::localized!(
            "PID {}   ·   Parent {}   ·   {}",
            "PID {}   ·   Родитель {}   ·   {}",
            p.key.0,
            p.parent,
            stamp(p.key.1, true)
        )));
        if p.active {
            pane = pane
                .child(small(crate::locale::localized!(
                    "{} threads   ·   {} handles",
                    "{} потоков   ·   {} дескрипторов",
                    p.threads,
                    p.handles
                )))
                .child(small(crate::locale::localized!(
                    "I/O   ↓ {}   ↑ {}   per second",
                    "I/O   ↓ {}   ↑ {}   в секунду",
                    bytes(p.input),
                    bytes(p.output)
                )))
                .child(small(crate::locale::localized!(
                    "TCP {}   ·   Network   ↓ {}   ↑ {} /s",
                    "TCP {}   ·   Сеть   ↓ {}   ↑ {} /с",
                    p.peers,
                    bytes(p.rx),
                    bytes(p.tx)
                )));
        } else {
            pane = pane.child(small(
                p.ended
                    .map(|end| {
                        crate::locale::localized!("Exited {}", "Завершён {}", stamp(end, true))
                    })
                    .unwrap_or_else(|| crate::locale::t("No longer observed").into()),
            ))
        }
        let run = p.key;
        let scope = format!("{} · PID {} · {}", p.name, p.key.0, stamp(p.key.1, true));
        pane = pane.child(
            row().flex_shrink_0().gap_1().children(
                [
                    (Net, crate::locale::t("Process network")),
                    (Files, crate::locale::t("Process files")),
                ]
                .into_iter()
                .map(|(tab, label)| {
                    let scope = scope.clone();
                    button(label, true).on_click(cx.listener(move |s, _, w, cx| {
                        s.switch(tab, w, cx);
                        s.view.run = Some(run);
                        s.view.filter.scope = scope.clone();
                        s.view.filter.period = 3;
                        s.request(true, cx)
                    }))
                }),
            ),
        );
        if p.active && p.key.0 > 4 && p.key.0 != std::process::id() {
            let key = p.key;
            pane = pane.child(
                col()
                    .flex_shrink_0()
                    .mt_2()
                    .when(self.confirm, |d| {
                        d.child(small(crate::locale::t("Unsaved changes will be lost.")))
                    })
                    .child(
                        row()
                            .child(
                                button(
                                    if self.confirm {
                                        crate::locale::t("Confirm end")
                                    } else {
                                        crate::locale::t("End process")
                                    },
                                    false,
                                )
                                .text_color(rgb(0xff9393))
                                .on_click(cx.listener(
                                    move |s, _, _, cx| {
                                        if s.confirm
                                            && s.view
                                                .selected
                                                .as_ref()
                                                .is_some_and(|p| p.key == key)
                                        {
                                            s.message = windows::terminate(key)
                                                .map(|_| {
                                                    crate::locale::t("Request sent").to_string()
                                                })
                                                .unwrap_or_else(|e| e.to_string());
                                            s.confirm = false;
                                        } else {
                                            s.confirm = true
                                        }
                                        cx.notify()
                                    },
                                )),
                            )
                            .when(self.confirm, |d| {
                                d.child(button(crate::locale::t("Cancel"), false).on_click(
                                    cx.listener(|s, _, _, cx| {
                                        s.confirm = false;
                                        cx.notify()
                                    }),
                                ))
                            }),
                    ),
            );
        }
        let d = &self.frame.detail;
        if d.key == p.key {
            let pts = &d.samples;
            if d.older || self.view.offset > 0 {
                pane = pane.child(
                    row()
                        .flex_shrink_0()
                        .gap_1()
                        .when(d.older, |el| {
                            el.child(button(crate::locale::t("Older"), false).on_click(
                                cx.listener(|s, _, _, cx| {
                                    if s.view.offset == 0 {
                                        s.view.latest_sample =
                                            s.frame.detail.samples.first().map(|p| p.id);
                                    }
                                    s.view.offset += 1;
                                    s.request(false, cx)
                                }),
                            ))
                        })
                        .when(self.view.offset > 0, |el| {
                            el.child(button(crate::locale::t("Newer"), false).on_click(
                                cx.listener(|s, _, _, cx| {
                                    s.view.offset = s.view.offset.saturating_sub(1);
                                    if s.view.offset == 0 {
                                        s.view.latest_sample = None;
                                    }
                                    s.request(false, cx)
                                }),
                            ))
                        }),
                );
            }
            if let (Some(first), Some(last)) = (pts.last(), pts.first()) {
                pane = pane.child(
                    small(crate::locale::localized!(
                        "SAMPLES   {} — {}",
                        "ЗАМЕРЫ   {} — {}",
                        stamp(first.at, true),
                        stamp(last.at, false)
                    ))
                    .mt_2(),
                );
                for (i, (label, value, color)) in [
                    ("CPU", format!("{:.1}%", last.cpu), MINT),
                    (crate::locale::t("Memory"), bytes(last.rss), 0x92b5ff),
                    ("Private bytes", bytes(last.private), 0xc0adff),
                    (
                        crate::locale::t("I/O per second"),
                        bytes(last.input + last.output),
                        GOLD,
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    pane = pane.child(
                        col()
                            .flex_shrink_0()
                            .gap_1()
                            .child(row().justify_between().child(small(label)).child(value))
                            .when(pts.len() > 1, |el| {
                                el.child(graph(
                                    pts.iter().rev().map(|r| match i {
                                        0 => r.cpu,
                                        1 => r.rss as f32,
                                        2 => r.private as f32,
                                        _ => (r.input + r.output) as f32,
                                    }),
                                    color,
                                    288.,
                                    28.,
                                ))
                            }),
                    );
                }
            }
            if !d.network.is_empty() {
                pane = pane
                    .child(small(crate::locale::t("RECENT REQUESTS AND CONNECTIONS")).mt_2())
                    .children(
                        d.network
                            .iter()
                            .take(12)
                            .map(|s| div().text_size(px(12.)).child(s.clone())),
                    );
            }
            if pts.len() > 1 {
                pane = pane
                    .child(
                        small(crate::locale::t(
                            "TIME       CPU       MEMORY       PRIVATE",
                        ))
                        .mt_2(),
                    )
                    .children(pts.iter().map(|pt| {
                        small(format!(
                            "{}    {:.1}%    {}    {}",
                            stamp(pt.at, false),
                            pt.cpu,
                            bytes(pt.rss),
                            bytes(pt.private)
                        ))
                    }));
            }
        }

        pane
    }

    fn close(&mut self, cx: &mut Cx) {
        self.view.selected = None;
        self.frame.selected = None;
        self.request(false, cx)
    }
    fn preferences(&self, cx: &mut Cx) -> Div {
        use crate::locale::{self, Language::*};
        row()
            .h(px(48.))
            .px_4()
            .gap_2()
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(small(locale::t("Language")))
            .children(
                [
                    (System, "Automatic"),
                    (English, "English"),
                    (Russian, "Русский"),
                ]
                .into_iter()
                .map(|(choice, label)| {
                    button(label, choice == locale::choice())
                        .when(choice == locale::choice(), |el| el.child(" ✓"))
                        .on_click(cx.listener(move |s, _, window, cx| {
                            if locale::save(choice).is_err() {
                                s.message = locale::t("Could not save language").into();
                            } else {
                                s.message.clear();
                                s.input.update(cx, |i, cx| {
                                    i.set_placeholder(locale::t("Search  ·  Ctrl F"), window, cx)
                                });
                                s.view.language = locale::russian();
                                s.request(s.view.tab == Startup, cx);
                            }
                            cx.notify()
                        }))
                }),
            )
            .child(div().flex_1())
            .child(
                button("Close", false)
                    .id("close-settings")
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.settings = false;
                        cx.notify()
                    })),
            )
    }

    fn keys(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Cx) {
        let key = e.keystroke.key.as_str();
        if (key == "," && e.keystroke.modifiers.control) || (key == "escape" && self.settings) {
            self.settings = !self.settings;
            cx.notify();
            return;
        }
        if key == "escape" {
            if self.confirm {
                self.confirm = false
            } else if self.view.selected.is_some() {
                self.close(cx)
            } else if !self.input.read(cx).value().is_empty() || self.view.filter.exact_target {
                self.input.update(cx, |i, cx| i.set_value("", window, cx));
                self.view.search("");
                self.request(true, cx);
            }
            window.focus(&self.focus, cx);
            cx.notify();
        } else if key == "f" && e.keystroke.modifiers.control {
            self.input.update(cx, |i, cx| i.focus(window, cx));
        } else if e.keystroke.modifiers.control
            && let Some((tab, _)) = key
                .parse::<usize>()
                .ok()
                .and_then(|i| TABS.get(i.wrapping_sub(1)))
        {
            self.switch(*tab, window, cx)
        } else if self.focus.is_focused(window) && matches!(key, "down" | "up" | "enter") {
            let pos = self.view.selected.as_ref().and_then(|p| {
                self.frame
                    .rows
                    .iter()
                    .position(|r| r.key == p.key && r.entry.row == p.entry.row)
            });
            self.select(
                match (key, pos) {
                    ("down", Some(i)) => i + 1,
                    ("up", Some(i)) => i.saturating_sub(1),
                    _ => pos.unwrap_or_default(),
                },
                cx,
            )
        }
    }
}

impl Render for Inspector {
    fn render(&mut self, window: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let width = f32::from(window.viewport_size().width);
        let narrow = width < 850. || (self.frame.selected.is_some() && width < 1170.);
        let tab = self.view.tab;
        let hint = match tab {
            Files if !self.frame.files_enabled => {
                crate::locale::t("History only · run as administrator to record file events")
            }
            Files | Net => match self.view.filter.level {
                0 => crate::locale::t("One total per process and path or address"),
                1 => crate::locale::t("Events grouped by type and minute"),
                _ if tab == Files => {
                    crate::locale::t("Individual events · requested size · result when available")
                }
                _ => crate::locale::t(
                    "DNS and HTTP events · traffic per interval · TLS payload hidden",
                ),
            },
            Startup => {
                crate::locale::t("Run, RunOnce, startup folders and services · items to review")
            }
            Load => {
                crate::locale::t("Dominant CPU, I/O or network activity in the latest interval")
            }
            Growth => crate::locale::t(
                "Private bytes · at least 32 MiB in 10 minutes with growth in 16 of 20 intervals",
            ),
            Past => {
                crate::locale::t("Recent launches · unknown status indicates a gap in monitoring")
            }
            Live => crate::locale::t("I/O includes files, devices and network traffic"),
        };
        let mut body = row().flex_1().overflow_hidden().items_stretch();
        let show_details = self.frame.selected.is_some();
        let solo =
            show_details && (width < 880. || (width < 1120. && !matches!(tab, Live | Growth)));
        if !solo {
            body = body.child(self.table(narrow, cx))
        }
        if let Some(p) = self.frame.selected.as_ref() {
            let detail = self.details(p, cx).when(solo, |d| d.w_full());
            body = body.child(detail);
        }
        col()
            .size_full()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .font_family("Segoe UI")
            .text_size(px(13.))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::keys))
            .child(
                row()
                    .h(px(50.))
                    .flex_shrink_0()
                    .px_4()
                    .gap_3()
                    .child(
                        row()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Rust")
                            .child(div().text_color(rgb(MINT)).child("Inspector")),
                    )
                    .child(small(crate::locale::localized!(
                        "{} processes",
                        "{} процессов",
                        self.frame.count
                    )))
                    .child(div().flex_1())
                    .child(
                        div()
                            .w(px(218.))
                            .child(Input::new(&self.input).cleanable(true)),
                    )
                    .child(
                        button(
                            if self.paused {
                                crate::locale::t("Resume")
                            } else {
                                crate::locale::t("Pause")
                            },
                            self.paused,
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.paused = !s.paused;
                            cx.notify()
                        })),
                    ),
            )
            .child(
                row()
                    .h(px(63.))
                    .flex_shrink_0()
                    .px_4()
                    .gap_4()
                    .border_y_1()
                    .border_color(rgb(LINE))
                    .bg(rgb(PANEL))
                    .children(
                        [
                            "CPU",
                            crate::locale::t("Memory"),
                            crate::locale::t("Disk / s"),
                            crate::locale::t("Network / s"),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(i, label)| {
                            let n = self.frame.stats[i];
                            let color = [MINT, 0xa0bcff, GOLD, 0xc0adff][i];
                            let value = if self.series[i].len() < 2 {
                                "…".to_string()
                            } else if i < 2 {
                                format!("{n:.1}%")
                            } else {
                                bytes(n as i64)
                            };
                            row()
                                .flex_1()
                                .justify_between()
                                .child(
                                    col().child(small(label)).child(
                                        div()
                                            .text_size(px(17.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(value),
                                    ),
                                )
                                .when(width > 820., |d| {
                                    d.child(graph(
                                        std::iter::repeat_n(0., 32 - self.series[i].len())
                                            .chain(self.series[i].iter().copied()),
                                        color,
                                        96.,
                                        27.,
                                    ))
                                })
                        }),
                    ),
            )
            .child(row().flex_shrink_0().h(px(46.)).px_2().gap_1().children(
                TABS.into_iter().enumerate().map(|(i, (t, label))| {
                    button(label, tab == t)
                        .on_click(cx.listener(move |s, _, w, cx| s.switch(t, w, cx)))
                        .when(tab == t, |d| {
                            d.child(format!("  {}", self.frame.rows.len()))
                        })
                        .id(("tab", i))
                }),
            ))
            .when(matches!(tab, Net | Files), |d| d.child(self.toolbar(cx)))
            .child(
                row()
                    .px_4()
                    .pb_2()
                    .flex_shrink_0()
                    .child(
                        small(if self.paused {
                            crate::locale::t("Table paused · recording continues")
                        } else {
                            hint
                        })
                        .truncate()
                        .flex_1(),
                    )
                    .when(tab == Files && self.frame.file_loss > 0, |d| {
                        d.child(
                            small(crate::locale::localized!(
                                "Missing path or dropped  {}",
                                "Без пути или пропущено  {}",
                                self.frame.file_loss
                            ))
                            .text_color(rgb(GOLD)),
                        )
                    })
                    .when(self.view.page > 0 || self.frame.more, |d| {
                        d.child(
                            small(crate::locale::localized!(
                                "Page {}",
                                "Стр. {}",
                                self.view.page + 1
                            ))
                            .mx_2(),
                        )
                    })
                    .when(self.view.page > 0, |d| {
                        d.child(
                            button(crate::locale::t("Back"), false).on_click(cx.listener(
                                |s, _, _, cx| {
                                    s.view.page = s.view.page.saturating_sub(1);
                                    if s.view.page == 0 {
                                        s.view.filter.anchor = None;
                                    }
                                    s.request(true, cx)
                                },
                            )),
                        )
                    })
                    .when(self.frame.more, |d| {
                        d.child(
                            button(crate::locale::t("Next"), false).on_click(cx.listener(
                                |s, _, _, cx| {
                                    s.view.filter.anchor = s.frame.anchor;
                                    s.view.page += 1;
                                    s.request(true, cx)
                                },
                            )),
                        )
                    }),
            )
            .child(body)
            .when(
                !matches!(self.update, update::State::Checking | update::State::Idle),
                |el| el.child(self.update_bar(cx)),
            )
            .when(self.settings, |el| el.child(self.preferences(cx)))
            .child(
                row()
                    .h(px(36.))
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .px_3()
                    .gap_2()
                    .child(
                        small(if self.frame.error.is_empty() {
                            self.frame.status.clone()
                        } else {
                            self.frame.error.clone()
                        })
                        .truncate()
                        .flex_1()
                        .when(!self.frame.error.is_empty(), |d| d.text_color(rgb(GOLD))),
                    )
                    .child(small(self.message.clone()).truncate())
                    .child(small(concat!("v", env!("CARGO_PKG_VERSION"))))
                    .child(button("Settings", self.settings).on_click(cx.listener(
                        |s, _, _, cx| {
                            s.settings = !s.settings;
                            cx.notify()
                        },
                    )))
                    .when(matches!(self.update, update::State::Idle), |d| {
                        d.child(
                            button("Update", false)
                                .on_click(cx.listener(|s, _, _, cx| s.check_updates(true, cx))),
                        )
                    })
                    .when(matches!(self.update, update::State::Checking), |d| {
                        d.child(small(crate::locale::t("Checking for updates…")))
                    }),
            )
    }
}

#[cfg(feature = "preview")]
#[path = "preview.rs"]
mod preview;
pub fn launch(root: std::path::PathBuf) {
    #[cfg(feature = "preview")]
    if std::env::args().any(|a| a == "--preview") {
        return preview::run(std::env::args().any(|a| a == "--narrow"));
    }
    let smoke = cfg!(feature = "preview") && std::env::args().any(|a| a == "--smoke");
    let root = if smoke {
        std::path::PathBuf::from(":memory:")
    } else {
        root
    };
    let (tx, rx) = mpsc::channel();
    let (send, frames) = async_channel::bounded(2);
    let worker = std::thread::spawn(move || crate::monitor::run(root, rx, send));
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let options = WindowOptions {
                show: !smoke,
                focus: !smoke,
                window_min_size: Some(size(px(730.), px(470.))),
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1180.), px(740.)),
                    cx,
                ))),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                window.set_window_title("RustInspector");
                let entity = cx.new(|cx| Inspector::new(window, cx, tx, frames));
                if smoke {
                    let handle = entity.clone();
                    cx.spawn(async move |cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_secs(6))
                            .await;
                        cx.update(|cx| {
                            let s = handle.read(cx);
                            let _ = std::fs::write(
                                ".check.smoke",
                                format!(
                                    "ticks={} rows={} error={} status={}",
                                    s.series[0].len(),
                                    s.frame.rows.len(),
                                    s.frame.error,
                                    s.frame.status
                                ),
                            );
                            cx.quit();
                        });
                    })
                    .detach()
                }
                entity
            })
            .detach_and_log_err(cx);
        });
    let _ = worker.join();
}
