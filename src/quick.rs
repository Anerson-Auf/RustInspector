use super::*;
use crate::{activity::PROTOCOLS, files::OPS, locale::t};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use std::rc::Rc;

#[derive(Clone, Copy)]
enum Quick {
    Name,
    Only,
    Target,
    Kind,
    Launch,
    Related(Tab),
    Packets,
    Details,
    CopyName,
    CopyPid,
    CopyPath,
    CopyTarget,
    CopyCommand,
    Reset,
    Expand,
    CopyPacket,
}

impl Inspector {
    pub(super) fn copy_text(&mut self, text: &str, cx: &mut Cx) {
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        self.message = t("Copied").into();
        cx.notify()
    }

    pub(super) fn open_run(&mut self, p: &Process, w: &mut Window, cx: &mut Cx) {
        self.switch(Past, w, cx);
        self.view.run = Some(p.key);
        self.view.offset = 0;
        self.view.latest_sample = None;
        let mut run = p.clone();
        run.packet = None;
        run.entry = Default::default();
        self.frame.selected = Some(run.clone());
        self.view.selected = Some(run);
        self.request(false, cx)
    }

    pub(super) fn scope_to(&mut self, p: &Process) {
        self.view.run = Some(p.key);
        self.view.filter.scope = format!("{} · PID {} · {}", p.name, p.key.0, stamp(p.key.1, true));
    }

    pub(super) fn row_menu(
        &self,
        p: &Process,
        group: bool,
        cx: &Cx,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + use<> {
        use Quick::*;
        let weak = cx.weak_entity();
        let p = Rc::new(p.clone());
        let tab = self.view.tab;
        let level = self.view.filter.level;
        let opened = group && self.groups.open.contains(&p.path.to_lowercase());
        let busy = self.packets.running();
        let filtered = self.view.run.is_some()
            || !self.view.query.is_empty()
            || self.view.filter.kind != 0
            || self.view.filter.failed;
        move |mut menu, _, _| {
            let action = |label: &'static str, cmd: Quick| {
                let p = p.clone();
                let weak = weak.clone();
                PopupMenuItem::new(t(label)).on_click(move |_, w, cx| {
                    let _ = weak.update(cx, |s, cx| {
                        if s.view.tab != tab {
                            return;
                        }
                        w.focus(&s.focus, cx);
                        match cmd {
                            CopyName => s.copy_text(&p.name, cx),
                            CopyPid => s.copy_text(&p.key.0.to_string(), cx),
                            CopyTarget => s.copy_text(&p.target, cx),
                            CopyPath => s.copy_text(&p.path, cx),
                            CopyCommand => s.copy_text(&p.command, cx),
                            CopyPacket => {
                                if let Some(packet) = &p.packet {
                                    s.copy_text(&packet.text(), cx)
                                }
                            }
                            Expand => {
                                let path = p.path.to_lowercase();
                                if opened {
                                    s.groups.open.remove(&path);
                                } else {
                                    s.groups.open.insert(path);
                                }
                                s.order();
                                cx.notify()
                            }
                            Launch => s.open_run(&p, w, cx),
                            Name => {
                                s.view.clear_run();
                                s.input
                                    .update(cx, |i, cx| i.set_value(p.name.clone(), w, cx));
                                s.view.search(&p.name);
                                s.filter_change(cx);
                            }
                            Only => {
                                s.scope_to(&p);
                                s.filter_change(cx)
                            }
                            Target | Details => {
                                s.input
                                    .update(cx, |i, cx| i.set_value(p.target.clone(), w, cx));
                                s.view.filter_target(&p.target);
                                if matches!(cmd, Details) {
                                    s.view.filter.level = 2;
                                    s.scope_to(&p);
                                }
                                s.filter_change(cx)
                            }
                            Kind => {
                                let types: &[&str] = if tab == Files { &OPS } else { &PROTOCOLS };
                                s.view.filter.kind = types
                                    .iter()
                                    .position(|v| *v == p.entry.kind)
                                    .unwrap_or_default();
                                s.filter_change(cx)
                            }
                            Related(next) => {
                                s.switch(next, w, cx);
                                s.scope_to(&p);
                                s.view.filter.period = 3;
                                s.view.filter.level = s.view.filter.level.min(2);
                                s.filter_change(cx)
                            }
                            Packets => {
                                s.switch(Net, w, cx);
                                if s.packets.running() {
                                    s.view.filter.level = 3;
                                    s.filter_change(cx);
                                    return;
                                }
                                if s.packets.owner.as_ref().is_some_and(|o| o.key != p.key) {
                                    s.packets = Default::default()
                                }
                                s.scope_to(&p);
                                s.view.filter.level = 3;
                                s.packet_candidate = Some((*p).clone());
                                s.filter_change(cx)
                            }
                            Reset => {
                                s.view.reset_activity();
                                s.input.update(cx, |i, cx| i.set_value("", w, cx));
                                s.filter_change(cx)
                            }
                        }
                    });
                })
            };
            let event = matches!(tab, Net | Files);
            let process = !group && tab != Startup;
            menu = menu.min_w(px(212.)).max_w(px(300.)).label(if process {
                format!("{} · {}", p.name, p.key.0)
            } else {
                p.name.clone()
            });
            if group {
                menu = menu.item(action(
                    if opened {
                        "Collapse group"
                    } else {
                        "Expand group"
                    },
                    Expand,
                ))
            }
            if process {
                menu = menu.item(action("Only this process", Only));
            }
            if event {
                menu = menu.item(action(
                    if tab == Files {
                        "Filter by path"
                    } else {
                        "Filter by address"
                    },
                    Target,
                ));
                if !p.entry.kind.is_empty() {
                    menu = menu.item(action(
                        if tab == Files {
                            "Only this operation"
                        } else {
                            "Only this protocol"
                        },
                        Kind,
                    ))
                }
                if level < 2 {
                    menu = menu.item(action("Show details", Details))
                }
            } else {
                menu = menu.item(action("Filter by name", Name));
            }
            if filtered {
                menu = menu.item(action("Reset filters", Reset))
            }
            if process {
                menu = menu.separator().item(action("Launch details", Launch));
                if tab != Net {
                    menu = menu.item(action("Process network", Related(Net)))
                }
                if tab != Files {
                    menu = menu.item(action("Process files", Related(Files)))
                }
                if p.active && !busy && !(tab == Net && level == 3) {
                    menu = menu.item(action("Inspect packets…", Packets))
                }
            }
            menu = menu.separator();
            if event {
                menu = menu.item(action(
                    if tab == Files {
                        "Copy file path"
                    } else {
                        "Copy address"
                    },
                    CopyTarget,
                ))
            }
            if p.packet.is_some() {
                menu = menu.item(action("Copy packet preview", CopyPacket))
            }
            if process {
                menu = menu.item(action("Copy PID", CopyPid))
            }
            if process && !p.command.is_empty() {
                menu = menu.item(action("Copy command", CopyCommand))
            }
            if !group && !p.path.is_empty() {
                menu = menu.item(action(
                    if tab == Startup {
                        "Copy command"
                    } else {
                        "Copy executable path"
                    },
                    CopyPath,
                ))
            }
            if group || tab == Startup {
                menu = menu.item(action("Copy name", CopyName))
            }
            menu
        }
    }
}
