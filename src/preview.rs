use super::*;
use crate::{Key, history::Point};

pub fn run(narrow: bool) {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            let options = WindowOptions {
                focus: false,
                show: true,
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    if narrow {
                        size(px(730.), px(510.))
                    } else {
                        size(px(1200.), px(740.))
                    },
                    cx,
                ))),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                let (tx, _) = mpsc::channel();
                let (_, rx) = async_channel::bounded(2);
                let inspector = cx.new(|cx| Inspector::new(window, cx, tx, rx));
                inspector.update(cx, |s, _| {
                    let names = [
                        "rustc.exe",
                        "Code.exe",
                        "msedge.exe",
                        "explorer.exe",
                        "SearchHost.exe",
                        "svchost.exe",
                        "dwm.exe",
                        "RustInspector.exe",
                        "conhost.exe",
                        "OneDrive.exe",
                        "audiodg.exe",
                        "RuntimeBroker.exe",
                        "msedgewebview2.exe",
                        "taskhostw.exe",
                        "TextInputHost.exe",
                        "fontdrvhost.exe",
                        "sihost.exe",
                        "System",
                        "ctfmon.exe",
                        "spoolsv.exe",
                    ];
                    s.frame.rows = names
                        .iter()
                        .enumerate()
                        .map(|(i, name)| {
                            let n = i as i64 + 1;
                            Process {
                                active: true,
                                key: Key(
                                    (2837 * n % 10312) as u32,
                                    crate::EPOCH + 1_790_000_000_000_0000,
                                ),
                                parent: 1536,
                                threads: 21,
                                handles: 352,
                                name: name.to_string(),
                                path: r"C:\Tools\Rust\bin\rustc.exe".into(),
                                cpu: 18. / (n * n) as f32,
                                rss: 794_121_000 / n,
                                private: 614_542_144 / n,
                                input: if n < 5 { 2_245_500 / n.pow(3) } else { 0 },
                                output: if n < 3 { 4_145_201 / n.pow(2) } else { 0 },
                                peers: if n == 3 { 12 } else { 0 },
                                ..Default::default()
                            }
                        })
                        .collect();
                    s.frame.count = s.frame.rows.len();
                    s.frame.status = crate::locale::t("Sample data").into();
                    s.frame.stats = [28.4, 48.1, 8_234_451., 1_597_164.];
                    for (j, series) in s.series.iter_mut().enumerate() {
                        for i in 0..32 {
                            series.push_back(if j == 1 {
                                43. + i as f32 / 4.
                            } else {
                                ((i + 7) * (j + 1) * 37 % 21) as f32 + 3.
                            });
                        }
                    }
                    let p = s.frame.rows[0].clone();
                    s.frame.detail.key = p.key;
                    s.frame.detail.samples = (0..35)
                        .map(|i| Point {
                            at: p.key.1 + (36 - i) * 300_000_000,
                            cpu: ((i * 37 + 18) % 21) as f32,
                            rss: p.rss - i * 8_000_000,
                            private: p.private - i * 3_300_000,
                            input: 3_000_000 / (i % 5 + 1),
                            output: 1_000_000,
                            ..Default::default()
                        })
                        .collect();
                    s.frame.selected = Some(p.clone());
                    s.view.selected = Some(p);
                    if narrow {
                        s.frame.rows[0].name = "LongFilenameWithNoBreaks".repeat(10);
                        s.frame.selected.as_mut().unwrap().path =
                            "LongFilenameWithNoBreaks".repeat(8);
                    }
                });
                if let Ok(mode)=std::env::var("RI_SCREEN"){
                    inspector.update(cx,|s,_|{
                        let file=mode.starts_with("files");
                        s.view.tab=if file{Files}else{Net};
                        s.view.filter.level=if mode.ends_with('2'){2}else if mode.ends_with('1'){1}else{0};
                        s.frame.files_enabled=true;
                        s.frame.selected=None;
                        s.view.selected=None;
                        for (i,p) in s.frame.rows.iter_mut().enumerate(){
                            p.entry.row=(i+1) as i64;
                            p.entry.count=(i+2) as i64;
                            p.entry.kind=if file{crate::files::OPS[1+i%6]}else{crate::activity::PROTOCOLS[1+i%4]}.into();
                            p.seen=p.key.1+958_179_932-i as i64*4_876_543;
                            p.target=if file{[r"D:\Source\app\Cargo.toml",r"D:\Source\app\target\debug\log.txt",r"C:\Program Files\Browser\assets\resources.dat",r"D:\Shared\Рабочие материалы\очень длинный путь\Данные\Отчёт за неделю.xlsx",r"D:\Shared\Archive\Draft.txt",r"D:\Temp\session.lock"][i%6]}
                            else{["example.org","https://example.net/v1/reports","192.0.2.1:443","[2001:db8::1]:53"][i%4]}.into();
                            if file{
                                p.entry.status=Some(if i%6==4{0xc0000022}else{0});
                                if matches!(i%6,2|3){p.rx=1024*(i as i64+1);p.entry.offset=Some(0)}
                            }else{p.rx=2048;p.tx=128;}
                        }
                        if !narrow && s.view.filter.level==2{
                            s.view.selected=Some(s.frame.rows[3].clone());
                            s.frame.selected=s.view.selected.clone()
                        }
                    })
                }
                if std::env::var_os("RI_SETTINGS").is_some(){
                    inspector.update(cx,|s,_|s.settings=true)
                }
                if let Ok(kind)=std::env::var("RI_UPDATE"){
                    inspector.update(cx,|s,_|s.update=crate::update::preview_state(&kind))
                }
                window.on_next_frame(move |w, cx| {
                    w.draw(cx).clear(cx);
                    let result = w.render_to_image().map(|im| {
                        im.save(if narrow {
                            ".check.small.png"
                        } else {
                            ".check.window.png"
                        })
                    });
                    let _ = std::fs::write(
                        ".check.preview",
                        format!("{result:?} {:?}", w.viewport_size()),
                    );
                    cx.quit()
                });
                inspector
            })
            .detach_and_log_err(cx)
        });
}
