use crate::{
    Process,
    monitor::{Frame, Tab, Tab::*, View},
    stamp, update, windows,
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{
        Theme, ThemeMode, TitleBar,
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
#[path = "elevation.rs"]
mod elevation;
#[path = "groups.rs"]
mod groups;
#[path = "icons.rs"]
mod icons;
#[path = "packet_panel.rs"]
mod packet_panel;
#[path = "process_table.rs"]
mod process_table;
#[path = "quick.rs"]
mod quick;
#[path = "tray.rs"]
mod tray;
use process_table::{app_image, glyph};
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
    packet_candidate: Option<Process>,
    packets: crate::packets::Session,
    packet_part: usize,
    prompt: Option<elevation::Prompt>,
    groups: groups::Groups,
    icons: icons::Icons,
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
fn graph(values: impl Iterator<Item = f32>, color: u32, w: f32, h: f32) -> impl IntoElement {
    let values: Vec<_> = values.collect();
    let max = values.iter().copied().fold(0.01, f32::max);
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            if values.len() < 2 {
                return;
            }
            let mut line = PathBuilder::stroke(px(1.55));
            let mut area = PathBuilder::fill();
            area.move_to(bounds.bottom_left());
            let delta = bounds.size.width / (values.len() - 1) as f32;
            for (i, n) in values.iter().enumerate() {
                let point = bounds.bottom_left()
                    + point(
                        delta * i as f32,
                        -px(1.) - (bounds.size.height - px(3.)) * (n / max),
                    );
                if i == 0 {
                    line.move_to(point)
                } else {
                    line.line_to(point)
                }
                area.line_to(point);
            }
            area.line_to(bounds.bottom_right());
            area.close();
            if let Ok(path) = area.build() {
                window.paint_path(
                    path,
                    linear_gradient(
                        180.,
                        linear_color_stop(rgba((color << 8) | 0x45), 0.),
                        linear_color_stop(rgba((color << 8) | 0x04), 1.),
                    ),
                );
            }
            if let Ok(path) = line.build() {
                window.paint_path(path, rgb(color))
            }
        },
    )
    .w(px(w))
    .h(px(h))
    .flex_shrink_0()
}

fn brand_mark() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |bounds, _, w, _| {
            let mut path = PathBuilder::stroke(px(2.));
            path.move_to(bounds.origin + point(px(0.), px(12.)));
            for (x, y) in [(6., 12.), (9., 3.), (14., 21.), (17., 12.), (24., 12.)] {
                path.line_to(bounds.origin + point(px(x), px(y)));
            }
            if let Ok(path) = path.build() {
                w.paint_path(path, rgb(MINT))
            }
        },
    )
    .size(px(24.))
    .mr_2()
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
        prompt: Option<elevation::Prompt>,
    ) -> Self {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::Graphics::Dwm::{
            DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DwmSetWindowAttribute,
        };
        if let Ok(RawWindowHandle::Win32(h)) =
            HasWindowHandle::window_handle(window).map(|h| h.as_raw())
        {
            let hwnd = h.hwnd.get();
            let inspector = cx.weak_entity();
            window.on_window_should_close(cx, move |w, cx| {
                if !tray::hide(hwnd as _) {
                    return true;
                }
                let _ = inspector.update(cx, |s, cx| {
                    if s.prompt.is_some() {
                        s.prompt_key("escape", w, cx)
                    }
                });
                false
            });
            cx.observe_window_visibility(window, move |s, visibility, _, cx| {
                let background = !visibility.is_visible() && tray::attached(hwnd as _);
                if background != s.view.background {
                    s.view.background = background;
                    s.view.revision += 1;
                    if s.tx.send(s.view.clone()).is_err() {
                        s.frame.error =
                            crate::locale::t("Collection stopped · restart RustInspector").into();
                    }
                    if !background {
                        cx.notify()
                    }
                }
            })
            .detach();
            let color = DWMWA_COLOR_NONE;
            unsafe {
                DwmSetWindowAttribute(
                    h.hwnd.get() as _,
                    DWMWA_BORDER_COLOR as u32,
                    (&raw const color).cast(),
                    size_of::<u32>() as u32,
                );
            }
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::locale::t("Search  ·  Ctrl F"))
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.subscribe(&input, |s, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                if !matches!(s.view.tab, Files | Net) {
                    s.view.clear_run();
                }
                let text = s.input.read(cx).value();
                s.view.search(&text);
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
            prompt,
            groups: groups::Groups::default(),
            icons: icons::Icons::new(cx),
            settings: false,
            levels: [0; 2],
            packet_candidate: None,
            packets: Default::default(),
            packet_part: 0,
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
        } else if s.prompt.is_none() {
            s.auto_check(cx)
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
            self.groups.clear();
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
        self.view.clear_run();
        self.view.page = 0;
        self.sort = 2;
        self.reverse = true;
        self.input.update(cx, |i, cx| i.set_value("", window, cx));
        self.view.query.clear();
        window.focus(&self.focus, cx);
        self.request(true, cx)
    }
    fn order(&mut self) {
        let v = &self.view;
        let rows = &mut self.frame.rows;
        if v.tab == Net && v.filter.level == 3 {
            *rows = self.packets.rows(v);
            return;
        }
        if matches!(v.tab, Past | Net | Files) {
            return;
        }
        if let Some(key) = v.run {
            rows.retain(|p| p.key == key);
        }
        if v.tab == Live
            && let Ok(pid) = v.query.parse::<u32>()
            && rows.iter().any(|p| p.key.0 == pid)
        {
            rows.retain(|p| p.key.0 == pid);
        } else if !v.query.is_empty() {
            rows.retain(|p| {
                [
                    p.name.as_str(),
                    p.path.as_str(),
                    &p.source,
                    &p.flag,
                    &p.command,
                ]
                .into_iter()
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
        if v.tab == Live {
            if !self.groups.flat
                && let Some(p) = &v.selected
                && !p.path.is_empty()
                && rows.iter().any(|r| r.key == p.key)
            {
                self.groups.open.insert(p.path.to_lowercase());
            }
            self.groups
                .rebuild(rows, self.sort, self.reverse, !v.query.is_empty());
        } else {
            rows.sort_by(|a, b| {
                let ord = if v.tab == Load {
                    load(b).0.total_cmp(&load(a).0)
                } else {
                    b.cpu.total_cmp(&a.cpu)
                };
                ord.then(a.key.0.cmp(&b.key.0))
            });
        }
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
                if p.peers == 0 {
                    "—".into()
                } else {
                    p.peers.to_string()
                },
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

    fn details(&self, p: &Process, cx: &mut Cx) -> Stateful<Div> {
        if let Some(source) = &self.view.selected
            && let Some(packet) = &source.packet
        {
            return self.packet_detail(source, packet, cx);
        }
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
                row()
                    .gap_2()
                    .when(!startup, |d| {
                        d.child(app_image(self.icons.cached(&p.path), p, 24.))
                    })
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(div().min_w_0().truncate().child(p.name.clone())),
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
        if self.frame.detail.key == p.key
            && let Some(parent) = &self.frame.detail.parent
        {
            let name = parent.name.clone();
            let parent = parent.clone();
            pane = pane.child(
                row()
                    .gap_1()
                    .child(
                        button("Open parent", false)
                            .on_click(cx.listener(move |s, _, w, cx| s.open_run(&parent, w, cx))),
                    )
                    .child(small(name).truncate()),
            );
        }
        let line = p.command.clone();
        pane = pane.child(
            col()
                .p_2()
                .gap_1()
                .bg(rgb(BG))
                .rounded(px(7.))
                .flex_shrink_0()
                .child(
                    row()
                        .justify_between()
                        .child(small(crate::locale::t("Command line")))
                        .when(!line.is_empty(), |r| {
                            r.child(
                                button("Copy command", false)
                                    .h(px(23.))
                                    .text_size(px(12.))
                                    .on_click(
                                        cx.listener(move |s, _, _, cx| s.copy_text(&line, cx)),
                                    ),
                            )
                        }),
                )
                .child(if p.command.is_empty() {
                    small(crate::locale::t("Not captured"))
                } else {
                    div()
                        .text_size(px(12.))
                        .font_family("Consolas")
                        .child(p.command.to_string())
                }),
        );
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
                        s.view.filter.level = s.view.filter.level.min(2);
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
                    (
                        crate::locale::t("Private bytes"),
                        bytes(last.private),
                        0xc0adff,
                    ),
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
        if self.prompt.is_some() {
            self.prompt_key(key, window, cx);
            cx.stop_propagation();
            return;
        }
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
            } else if self.groups.focus.take().is_some() {
                cx.notify();
            } else if !self.input.read(cx).value().is_empty()
                || self.view.filter.exact_target
                || self.view.run.is_some()
            {
                self.view.clear_run();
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
        } else if self.focus.is_focused(window) {
            self.navigate(key, cx)
        }
    }
}

impl Render for Inspector {
    fn render(&mut self, window: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let width = f32::from(window.viewport_size().width);
        let narrow = width < 850. || (self.frame.selected.is_some() && width < 1170.);
        let tab = self.view.tab;
        let global_capture = self.packets.running() && !(tab == Net && self.view.filter.level == 3);
        let hint = match tab {
            Files if !self.frame.files_enabled => {
                crate::locale::t("History only · run as administrator to record file events")
            }
            Files | Net => match self.view.filter.level {
                3 => crate::locale::t(
                    "Outgoing only · 2 min · 128 previews in RAM · may contain private data",
                ),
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
                div()
                    .relative()
                    .flex_shrink_0()
                    .h(px(48.))
                    .child(
                        TitleBar::new()
                            .h(px(48.))
                            .bg(rgb(BG))
                            .text_color(rgb(TEXT))
                            .child(
                                row()
                                    .gap_3()
                                    .pl_3()
                                    .child(
                                        row()
                                            .child(brand_mark())
                                            .text_size(px(18.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Rust")
                                            .child(div().text_color(rgb(MINT)).child("Inspector")),
                                    )
                                    .when(!global_capture, |d| {
                                        d.child(small(crate::locale::localized!(
                                            "{} processes",
                                            "{} процессов",
                                            self.frame.count
                                        )))
                                    })
                                    .when(global_capture, |d| {
                                        d.child(button("Stop capture", true).h(px(26.)).on_click(
                                            cx.listener(|s, _, _, cx| {
                                                s.packets.stop();
                                                s.request(false, cx)
                                            }),
                                        ))
                                    }),
                            ),
                    )
                    .child(
                        row()
                            .absolute()
                            .top(px(8.))
                            .right(px(146.))
                            .gap_2()
                            .occlude()
                            .child(
                                div()
                                    .w(px(if width < 850. { 155. } else { 218. }))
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
                                .gap_2()
                                .bg(rgb(PANEL))
                                .child(glyph(
                                    if self.paused {
                                        "icons/play.svg"
                                    } else {
                                        "icons/pause.svg"
                                    },
                                    14.,
                                    MINT,
                                ))
                                .on_click(cx.listener(
                                    |s, _, _, cx| {
                                        s.paused = !s.paused;
                                        if s.paused && s.packets.running() {
                                            s.packets.stop()
                                        }
                                        cx.notify()
                                    },
                                )),
                            ),
                    ),
            )
            .child(
                row()
                    .h(px(68.))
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
                                .when(i > 0, |d| d.border_l_1().border_color(rgb(LINE)).pl_4())
                                .flex_1()
                                .justify_between()
                                .child(
                                    col()
                                        .gap(px(2.))
                                        .child(
                                            row()
                                                .gap(px(6.))
                                                .child(glyph(
                                                    [
                                                        "icons/cpu.svg",
                                                        "icons/memory-stick.svg",
                                                        "icons/hard-drive.svg",
                                                        "icons/network.svg",
                                                    ][i],
                                                    14.,
                                                    color,
                                                ))
                                                .child(small(label)),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(17.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(value),
                                        ),
                                )
                                .when(width > 820., |d| {
                                    d.child(graph(
                                        self.series[i].iter().copied(),
                                        color,
                                        (width * 0.106).clamp(74., 148.),
                                        31.,
                                    ))
                                })
                        }),
                    ),
            )
            .child(
                row()
                    .flex_shrink_0()
                    .h(px(40.))
                    .px_2()
                    .gap_1()
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .children(TABS.into_iter().enumerate().map(|(i, (t, label))| {
                        row()
                            .h_full()
                            .px(px(if width < 800. { 8. } else { 12. }))
                            .cursor_pointer()
                            .text_color(rgb(if tab == t { MINT } else { MUTED }))
                            .border_b_2()
                            .border_color(rgb(if tab == t { MINT } else { BG }))
                            .when(tab == t, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .child(crate::locale::t(label))
                            .id(("tab", i))
                            .hover(|d| d.text_color(rgb(TEXT)).bg(rgb(PANEL)))
                            .on_click(cx.listener(move |s, _, w, cx| s.switch(t, w, cx)))
                            .when(
                                tab == t && (tab != Live || !self.view.query.is_empty()),
                                |d| d.child(small(self.frame.rows.len().to_string()).ml_2()),
                            )
                    })),
            )
            .when(matches!(tab, Net | Files), |d| d.child(self.toolbar(cx)))
            .child(
                row()
                    .px_4()
                    .py(px(5.))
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
                    .when(tab == Live, |d| {
                        d.child(
                            row()
                                .gap(px(2.))
                                .bg(rgb(PANEL))
                                .p(px(2.))
                                .rounded(px(7.))
                                .children([("By app", false), ("By PID", true)].map(
                                    |(label, flat)| {
                                        button(label, self.groups.flat == flat)
                                            .h(px(24.))
                                            .text_size(px(12.))
                                            .on_click(cx.listener(move |s, _, w, cx| {
                                                w.focus(&s.focus, cx);
                                                s.change_mode(flat, cx)
                                            }))
                                    },
                                )),
                        )
                    })
                    .when(
                        !matches!(tab, Net | Files) && self.view.run.is_some(),
                        |d| {
                            d.child(button("All processes", false).h(px(24.)).on_click(
                                cx.listener(|s, _, _, cx| {
                                    s.view.clear_run();
                                    s.request(true, cx)
                                }),
                            ))
                        },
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
            .when_some(self.prompt.as_ref(), |d, p| {
                d.child(self.access_prompt(p, cx))
            })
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
    let smoke = cfg!(feature = "preview")
        && std::env::args().any(|a| matches!(a.as_str(), "--smoke" | "--tray-smoke"));
    let root = if smoke {
        std::path::PathBuf::from(":memory:")
    } else {
        root
    };
    let (tx, rx) = mpsc::channel();
    let (send, frames) = async_channel::bounded(2);
    let (start, wait) = mpsc::channel();
    let prompt = if !smoke && elevation::should_offer() {
        Some(elevation::Prompt::new(start))
    } else {
        let _ = start.send(());
        None
    };
    let worker = std::thread::spawn(move || {
        if wait.recv().is_ok() {
            crate::monitor::run(root, rx, send)
        }
    });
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
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                window.set_window_title("RustInspector");
                let entity = cx.new(|cx| Inspector::new(window, cx, tx, frames, prompt));
                #[cfg(feature = "preview")]
                if std::env::args().any(|a| a == "--tray-smoke") {
                    tray::smoke(window, cx, entity.clone());
                    return entity;
                }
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
                                    "ticks={} rows={} groups={} visible={} error={} status={}",
                                    s.series[0].len(),
                                    s.frame.rows.len(),
                                    s.groups.groups.len(),
                                    s.groups.visible.len(),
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
