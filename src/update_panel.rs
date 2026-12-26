use super::*;
use crate::{
    locale::{localized, t},
    update::State,
};

impl Inspector {
    pub(super) fn check_updates(&mut self, manual: bool, cx: &mut Cx) {
        if !matches!(self.update, State::Idle) {
            return;
        }
        self.update = State::Checking;
        self.message.clear();
        cx.spawn(async move |weak, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { update::check(manual) })
                .await;
            let _ = weak.update(cx, |s, cx| {
                s.update = State::Idle;
                match result {
                    Ok(Some(release)) => s.update = State::Offer(release),
                    Ok(None) if manual => s.message = t("Up to date").into(),
                    Err(error) if manual => s.message = error,
                    _ => {}
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify();
    }

    fn download(&mut self, cx: &mut Cx) {
        let State::Offer(release) = &self.update else {
            return;
        };
        let release = release.clone();
        self.update = State::Download(0, release.size);
        let (send, events) = async_channel::bounded(3);
        cx.spawn(async move |weak, cx| {
            let task = cx
                .background_executor()
                .spawn(async move { update::prepare(release, send) });
            while let Ok(progress) = events.recv().await {
                if weak
                    .update(cx, |s, cx| {
                        s.update = progress;
                        cx.notify()
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = task.await;
            let _ = weak.update(cx, |s, cx| {
                match result {
                    Ok(ready) => s.update = ready,
                    Err(e) => {
                        s.message = e;
                        s.update = State::Idle;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify()
    }

    pub(super) fn update_bar(&self, cx: &mut Cx) -> Div {
        let bar = row()
            .h(px(42.))
            .px_3()
            .gap_2()
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .border_t_1()
            .border_color(rgb(LINE));
        match &self.update {
            State::Offer(r) => {
                bar.child(div().flex_1().truncate().child(localized!(
                    "RustInspector {} is available",
                    "Доступен RustInspector {}",
                    r.version
                )))
                .child(button("Later", false).on_click(cx.listener(|s, _, _, cx| {
                    if let State::Offer(r) = &s.update {
                        s.message = match update::postpone(&r.version) {
                            Ok(()) => t("Reminder in 24 hours").into(),
                            Err(e) => e.to_string(),
                        };
                        s.update = State::Idle;
                        cx.notify()
                    }
                })))
                .child(button("Download", true).on_click(cx.listener(|s, _, _, cx| s.download(cx))))
            }
            State::Download(n, total) => {
                let pct = (*n as f32 / (*total).max(1) as f32).clamp(0., 1.);
                bar.child(t("Downloading update"))
                    .child(
                        div()
                            .flex_1()
                            .h(px(4.))
                            .rounded_full()
                            .bg(rgb(LINE))
                            .child(div().w(relative(pct)).h_full().bg(rgb(MINT)).rounded_full()),
                    )
                    .child(small(format!(
                        "{} / {}  ·  {:.0}%",
                        bytes(*n as i64),
                        bytes(*total as i64),
                        pct * 100.
                    )))
            }
            State::Verifying => bar.child(t("Verifying signature…")),
            State::Ready(version, _) => bar
                .child(div().flex_1().truncate().child(localized!(
                    "Version {version} is ready",
                    "Версия {version} готова к установке"
                )))
                .child(
                    button("Restart and install", true).on_click(cx.listener(|s, _, _, cx| {
                        if let State::Ready(_, apply) = std::mem::take(&mut s.update) {
                            match apply() {
                                Ok(()) => cx.quit(),
                                Err(e) => {
                                    s.message = e;
                                    cx.notify()
                                }
                            }
                        }
                    })),
                ),
            _ => div(),
        }
    }
}
