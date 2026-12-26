use super::*;
use crate::locale::localized;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{ffi::OsStr, io, os::windows::ffi::OsStrExt};
use windows_sys::Win32::{
    Foundation::ERROR_CANCELLED,
    System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
    UI::{
        Shell::{
            IsUserAnAdmin, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
            ShellExecuteExW,
        },
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};

const RESTART: &str = "--elevated-start";

fn needs_prompt(admin: bool, mode: Option<&OsStr>) -> bool {
    !admin
        && !mode.is_some_and(|v| {
            v == RESTART || v == "--updated" || v == "--rollback" || v == "--apply-update"
        })
}

pub(super) fn should_offer() -> bool {
    needs_prompt(
        unsafe { IsUserAnAdmin() != 0 },
        std::env::args_os().nth(1).as_deref(),
    )
}

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain([0]).collect()
}

fn restart(owner: isize) -> io::Result<()> {
    let exe = std::env::current_exe()?;
    let directory = exe.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let file = wide(exe.as_os_str());
    let working = wide(directory.as_os_str());
    let args = wide(OsStr::new(RESTART));
    let mut request = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        hwnd: owner as _,
        lpVerb: windows_sys::w!("runas"),
        lpFile: file.as_ptr(),
        lpDirectory: working.as_ptr(),
        lpParameters: args.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // The shell runs in its own STA so the UI can still repaint during UAC.
    unsafe {
        let hr = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        if hr < 0 {
            return Err(io::Error::from_raw_os_error(hr));
        }
        let result = if ShellExecuteExW(&mut request) == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        };
        CoUninitialize();
        result
    }
}

pub(super) struct Prompt {
    start: mpsc::Sender<()>,
    secondary: bool,
    pending: bool,
}

impl Prompt {
    pub(super) fn new(start: mpsc::Sender<()>) -> Self {
        Self {
            start,
            secondary: false,
            pending: false,
        }
    }

    fn hand_off(self, result: &Option<io::Result<()>>) -> bool {
        if matches!(result, Some(Ok(()))) {
            return true;
        }
        let _ = self.start.send(());
        false
    }
}

impl Inspector {
    pub(super) fn auto_check(&mut self, cx: &mut Cx) {
        if !cfg!(feature = "preview")
            && !cfg!(debug_assertions)
            && std::env::var_os("RUSTINSPECTOR_NO_UPDATE").is_none()
        {
            self.check_updates(false, cx)
        }
    }

    fn finish_prompt(&mut self, result: Option<io::Result<()>>, cx: &mut Cx) {
        let Some(prompt) = self.prompt.take() else {
            return;
        };
        if prompt.hand_off(&result) {
            cx.quit();
            return;
        }
        self.auto_check(cx);
        if let Some(Err(error)) = result {
            self.message = if error.raw_os_error() == Some(ERROR_CANCELLED as i32) {
                localized!(
                    "Running without administrator rights",
                    "Запущено без прав администратора"
                )
            } else {
                localized!(
                    "Could not restart as administrator. {error}",
                    "Не удалось запустить от администратора. {error}"
                )
            };
        }
        cx.notify()
    }

    fn choose_access(&mut self, admin: bool, window: &mut Window, cx: &mut Cx) {
        let Some(prompt) = &mut self.prompt else {
            return;
        };
        if prompt.pending {
            return;
        }
        if !admin {
            self.finish_prompt(None, cx);
            return;
        }
        prompt.pending = true;
        cx.notify();
        let owner = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
            _ => 0,
        };
        let (send, receive) = async_channel::bounded(1);
        let launch = std::thread::Builder::new()
            .name("uac".into())
            .spawn(move || {
                let _ = send.send_blocking(restart(owner));
            });
        if let Err(error) = launch {
            self.finish_prompt(Some(Err(error)), cx);
            return;
        }
        cx.spawn(async move |weak, cx| {
            let result = receive
                .recv()
                .await
                .unwrap_or_else(|_| Err(io::ErrorKind::Interrupted.into()));
            let _ = weak.update(cx, |s, cx| s.finish_prompt(Some(result), cx));
        })
        .detach();
    }

    pub(super) fn prompt_key(&mut self, key: &str, window: &mut Window, cx: &mut Cx) {
        let Some(state) = &mut self.prompt else {
            return;
        };
        if state.pending {
            return;
        }
        let primary = !state.secondary;
        match key {
            "escape" => self.choose_access(false, window, cx),
            "enter" | "space" => self.choose_access(primary, window, cx),
            "left" | "right" | "tab" => {
                state.secondary = match key {
                    "left" => true,
                    "right" => false,
                    _ => primary,
                };
                cx.notify();
            }
            _ => {}
        }
    }

    pub(super) fn access_prompt(&self, prompt: &Prompt, cx: &mut Cx) -> Div {
        let message = localized!(
            "Administrator rights let RustInspector record file operations and network events. You can continue with basic monitoring.",
            "Права администратора нужны для записи файловых операций и сетевых событий. Без них доступен базовый мониторинг."
        );
        let panel = col()
            .w(px(452.))
            .bg(rgb(0x191e25))
            .rounded(px(14.))
            .border_1()
            .border_color(rgb(0x34404b))
            .shadow_lg()
            .p_5()
            .gap_3()
            .occlude()
            .child(
                row()
                    .gap_2()
                    .text_color(rgb(MINT))
                    .child(brand_mark())
                    .child("RustInspector"),
            )
            .child(
                div()
                    .text_size(px(19.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(localized!(
                        "Run as administrator?",
                        "Запустить от имени администратора?"
                    )),
            )
            .child(
                div()
                    .text_color(rgb(0xbbc7d1))
                    .line_height(px(20.))
                    .child(message),
            )
            .child(
                row()
                    .mt_2()
                    .justify_end()
                    .gap_2()
                    .h(px(34.))
                    .when(prompt.pending, |d| {
                        d.child(small(localized!(
                            "Waiting for Windows confirmation…",
                            "Ожидание подтверждения Windows…"
                        )))
                    })
                    .when(!prompt.pending, |d| {
                        d.child(
                            button("Continue without elevation", false)
                                .when(prompt.secondary, |b| b.border_1().border_color(rgb(MINT)))
                                .on_click(cx.listener(|s, _, w, cx| s.choose_access(false, w, cx))),
                        )
                        .child(
                            row()
                                .id("elevate")
                                .child("OK")
                                .cursor_pointer()
                                .h(px(30.))
                                .rounded(px(6.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .w(px(82.))
                                .justify_center()
                                .when(prompt.secondary, |b| {
                                    b.bg(rgb(0x19312f))
                                        .text_color(rgb(MINT))
                                        .hover(|b| b.bg(rgb(0x24433e)))
                                        .active(|b| b.bg(rgb(0x2c514a)))
                                })
                                .when(!prompt.secondary, |b| {
                                    b.bg(rgb(MINT))
                                        .text_color(rgb(BG))
                                        .hover(|b| b.bg(rgb(0x82edd0)))
                                        .active(|b| b.bg(rgb(0x4ac6a7)))
                                })
                                .on_click(cx.listener(|s, _, w, cx| s.choose_access(true, w, cx))),
                        )
                    }),
            );
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x080b10dc))
                    .id("dismiss-access")
                    .on_click(cx.listener(|s, _, w, cx| s.choose_access(false, w, cx))),
            )
            .child(panel)
    }
}

#[cfg(test)]
mod tests {
    use super::{ERROR_CANCELLED, OsStr, Prompt, RESTART, io, mpsc, needs_prompt, wide};
    #[test]
    fn only_normal_unelevated_start_prompts() {
        assert!(needs_prompt(false, None));
        assert!(!needs_prompt(true, None));
        for mode in [RESTART, "--apply-update", "--updated", "--rollback"] {
            assert!(!needs_prompt(false, Some(OsStr::new(mode))))
        }
    }
    #[test]
    fn only_a_successful_restart_skips_the_local_monitor() {
        for result in [
            None,
            Some(Err(io::Error::from_raw_os_error(ERROR_CANCELLED as i32))),
            Some(Err(io::ErrorKind::PermissionDenied.into())),
            Some(Ok(())),
        ] {
            let (start, wait) = mpsc::channel();
            let prompt = Prompt::new(start);
            assert_eq!(wait.try_recv(), Err(mpsc::TryRecvError::Empty));
            let restarted = prompt.hand_off(&result);
            assert_eq!(restarted, matches!(result, Some(Ok(()))));
            assert_eq!(wait.try_recv().is_ok(), !restarted);
            assert_eq!(wait.try_recv(), Err(mpsc::TryRecvError::Disconnected));
        }
    }
    #[test]
    fn preserve_unicode_path() {
        let path = OsStr::new(r"C:\Путь с пробелами\RustInspector.exe");
        let encoded = wide(path);
        assert_eq!(encoded.last(), Some(&0));
        assert_eq!(
            String::from_utf16(&encoded[..encoded.len() - 1]).unwrap(),
            path.to_str().unwrap()
        );
    }
}
