use super::*;
use gpui_kit::component::menu::ContextMenuExt;
use groups::Item;

pub(super) fn glyph(path: &'static str, side: f32, color: u32) -> Svg {
    svg()
        .path(path)
        .size(px(side))
        .flex_shrink_0()
        .text_color(rgb(color))
}
pub(super) fn app_image(
    image: Option<std::sync::Arc<RenderImage>>,
    p: &Process,
    size: f32,
) -> AnyElement {
    if let Some(image) = image {
        return img(image).size(px(size)).flex_shrink_0().into_any_element();
    }
    let letter = p
        .name
        .chars()
        .find(|c| c.is_alphanumeric())
        .unwrap_or('·')
        .to_ascii_uppercase();
    let color = [0x92b7ef, 0xadabf9, 0x88c8ca, 0x91c5a5, 0xe3b385][letter as usize % 5];
    div()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .size(px(size))
        .rounded(px(4.))
        .bg(rgba((color << 8) | 0x20))
        .text_color(rgb(color))
        .text_size(px(size * 0.68))
        .font_weight(FontWeight::SEMIBOLD)
        .child(letter.to_string())
        .into_any_element()
}

impl Inspector {
    fn item(&self, index: usize) -> Option<Item> {
        if self.view.tab == Live {
            self.groups.visible.get(index).copied()
        } else {
            self.frame
                .rows
                .get(index)
                .map(|_| Item::Process(index, None))
        }
    }
    fn length(&self) -> usize {
        if self.view.tab == Live {
            self.groups.visible.len()
        } else {
            self.frame.rows.len()
        }
    }
    fn position(&self) -> Option<usize> {
        (0..self.length()).position(|i| self.item(i).is_some_and(|item| self.chosen(item)))
    }
    fn chosen(&self, item: Item) -> bool {
        match item {
            Item::Group(g) => self.groups.focus.as_ref() == Some(&self.groups.groups[g].path),
            Item::Process(i, _) => {
                let p = &self.frame.rows[i];
                self.view
                    .selected
                    .as_ref()
                    .is_some_and(|x| x.key == p.key && x.entry.row == p.entry.row)
            }
        }
    }
    pub(super) fn change_mode(&mut self, flat: bool, cx: &mut Cx) {
        if self.groups.flat == flat {
            return;
        }
        self.groups.flat = flat;
        if !flat && let Some(s) = self.view.selected.as_ref() {
            self.groups.open.insert(s.path.to_lowercase());
        }
        self.order();
        self.scroll
            .scroll_to_item(self.position().unwrap_or_default(), ScrollStrategy::Nearest);
        cx.notify()
    }
    fn activate(&mut self, index: usize, toggle: bool, cx: &mut Cx) {
        match self.item(index) {
            Some(Item::Process(i, _)) => {
                self.groups.focus = None;
                let p = &self.frame.rows[i];
                self.view.offset = 0;
                self.view.latest_sample = None;
                self.view.selected = Some(p.clone());
                self.frame.selected = Some(p.clone());
                self.request(false, cx);
            }
            Some(Item::Group(g)) => {
                let path = self.groups.groups[g].path.clone();
                if self.view.selected.is_some() {
                    self.close(cx)
                }
                if toggle {
                    if !self.groups.open.remove(&path) {
                        self.groups.open.insert(path.clone());
                    }
                    self.order();
                }
                self.groups.focus = Some(path);
                cx.notify()
            }
            None => return,
        }
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
    }
    pub(super) fn navigate(&mut self, key: &str, cx: &mut Cx) {
        let pos = self.position();
        let index = pos.unwrap_or_default();
        match key {
            "down" => self.activate(pos.map_or(0, |i| i + 1), false, cx),
            "up" => self.activate(index.saturating_sub(1), false, cx),
            "enter" => self.activate(index, true, cx),
            "left" | "right" if self.view.tab == Live => match self.item(index) {
                Some(Item::Group(g)) => {
                    let open = self.groups.open.contains(&self.groups.groups[g].path);
                    if open && key == "right" {
                        self.activate(index + 1, false, cx)
                    } else if open || key == "right" {
                        self.activate(index, true, cx)
                    }
                }
                Some(Item::Process(_, Some(g))) if key == "left" => {
                    if let Some(parent) = self
                        .groups
                        .visible
                        .iter()
                        .position(|x| *x == Item::Group(g))
                    {
                        self.activate(parent, false, cx)
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn name_cell(
        &self,
        p: &Process,
        item: Item,
        icon: Option<std::sync::Arc<RenderImage>>,
        text: String,
    ) -> Div {
        let grouped = self.view.tab == Live && !self.groups.flat;
        let mut cell = row().gap(px(8.)).min_w_0().w_full();
        let mut count = 0;
        if grouped {
            cell = match item {
                Item::Group(g) => {
                    let group = &self.groups.groups[g];
                    count = group.members.len();
                    let expanded = self.groups.open.contains(&group.path);
                    cell.child(glyph(
                        if expanded {
                            "icons/chevron-down.svg"
                        } else {
                            "icons/chevron-right.svg"
                        },
                        14.,
                        if expanded { MINT } else { MUTED },
                    ))
                    .font_weight(FontWeight::SEMIBOLD)
                }
                Item::Process(_, Some(g)) => {
                    let last = self.groups.groups[g]
                        .members
                        .last()
                        .is_some_and(|&i| self.frame.rows[i].key == p.key);
                    cell.child(
                        row()
                            .w(px(32.))
                            .h(px(34.))
                            .flex_shrink_0()
                            .pl(px(7.))
                            .child(
                                col()
                                    .h_full()
                                    .child(div().h(px(17.)).w(px(1.)).bg(rgb(0x415159)))
                                    .when(!last, |d| {
                                        d.child(div().flex_1().w(px(1.)).bg(rgb(0x415159)))
                                    }),
                            )
                            .child(div().h(px(1.)).w(px(12.)).bg(rgb(0x415159))),
                    )
                }
                _ => cell.child(div().w(px(14.)).flex_shrink_0()),
            }
        }
        cell.child(app_image(icon, p, 18.))
            .child(div().min_w_0().truncate().child(text))
            .when(count > 0, |d| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .text_color(rgb(0xb4ccd6))
                        .bg(rgb(0x28333e))
                        .px(px(6.))
                        .rounded(px(5.))
                        .flex_shrink_0()
                        .child(count.to_string()),
                )
            })
    }
    pub(super) fn table(&self, narrow: bool, cx: &mut Cx) -> Div {
        let cols = self.columns(narrow);
        let tab = self.view.tab;
        let cell = |width: f32| {
            div()
                .min_w_0()
                .px(px(7.))
                .truncate()
                .when(width == 0., |d| d.flex_1())
                .when(width > 0., |d| {
                    d.w(px(width - 2.)).mx(px(1.)).flex_shrink_0()
                })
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
                    .when(tab == Live && i > 0, |d| d.text_right())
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
            self.length(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|index| {
                        let item = s.item(index)?;
                        let p = s.groups.get(&s.frame.rows, item);
                        let icon = if tab == Startup {
                            None
                        } else {
                            s.icons.get(&p.path)
                        };
                        let selected = s.chosen(item);
                        let key = p.key;
                        let group = matches!(item, Item::Group(_));
                        let context = s.row_menu(p, group, cx);
                        let event = p.entry.row;
                        let mut data = s.cells(p, narrow);
                        if group {
                            data[1] = "—".into();
                        }
                        Some(
                            row()
                                .id(("process", index))
                                .px_2()
                                .w_full()
                                .h(px(if tab == Live { 34. } else { 31. }))
                                .when(matches!(item, Item::Process(_, Some(_))), |d| {
                                    d.bg(rgb(0x141920))
                                })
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
                                            (_, 1) if !matches!(tab, Net | Files) => MUTED,
                                            _ if text == "—" => 0x697788,
                                            _ => TEXT,
                                        };
                                        cell(*width)
                                            .text_color(rgb(color))
                                            .when(tab == Live && i > 0, |d| d.text_right())
                                            .when(
                                                tab == Live && !selected && matches!(i, 2..=5 | 7),
                                                |d| {
                                                    let (value, tone) = match i {
                                                        2 => (p.cpu / 20., MINT),
                                                        3 => (p.rss as f32 / 1073741824., 0x8db5ff),
                                                        4 => (p.input as f32 / 4194304., GOLD),
                                                        5 => (p.output as f32 / 4194304., GOLD),
                                                        _ => (
                                                            p.private as f32 / 1073741824.,
                                                            0xb3a1ff,
                                                        ),
                                                    };
                                                    d.when(value > 0.005, |d| {
                                                        d.py(px(3.)).rounded(px(4.)).bg(rgba(
                                                            (tone << 8)
                                                                | (value.min(1.).sqrt() * 42.)
                                                                    as u32,
                                                        ))
                                                    })
                                                },
                                            )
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
                                            .child(if cols[i].0 == "Process" {
                                                s.name_cell(p, item, icon.clone(), text)
                                                    .into_any_element()
                                            } else {
                                                div()
                                                    .truncate()
                                                    .child(text)
                                                    .when(
                                                        matches!(tab, Files | Net) && *width == 0.,
                                                        |c| c.text_ellipsis_middle(),
                                                    )
                                                    .into_any_element()
                                            })
                                    },
                                ))
                                .on_click(cx.listener(move |s, _, window, cx| {
                                    window.focus(&s.focus, cx);
                                    if s.view.tab == tab
                                        && let Some(current) = s.item(index)
                                    {
                                        let now = s.groups.get(&s.frame.rows, current);
                                        if now.key == key
                                            && now.entry.row == event
                                            && group == matches!(current, Item::Group(_))
                                        {
                                            s.activate(index, true, cx)
                                        }
                                    }
                                }))
                                .context_menu(context)
                                .occlude(true),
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
                        }else if tab==Net && self.view.filter.level==3 && self.packets.owner.is_none(){
                            crate::locale::t("Right-click a live process → Inspect packets… → Start")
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
}
