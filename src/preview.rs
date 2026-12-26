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
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, move |window, cx| {
                let (tx, _) = mpsc::channel();
                let (_, rx) = async_channel::bounded(2);
                let prompt=std::env::var_os("RI_PROMPT").map(|_|elevation::Prompt::new(mpsc::channel().0));
                let inspector = cx.new(|cx| Inspector::new(window, cx, tx, rx,prompt));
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
                    s.frame.stats = [36.8, 48.1, 8_234_451., 1_597_164.];
                    for (j, series) in s.series.iter_mut().enumerate() {
                        for i in 0..32 {
                            series.push_back(if j == 1 {
                                39.+i as f32*0.28+(i as f32*0.65).sin()*1.7
                            } else {
                                let t=i as f32+j as f32*1.83; 7.+3.*(t*0.55).sin()+2.*(t*1.87).cos()+if (i+3*j)%13==0{10.}else{0.}
                            });
                        }
                    }
                    let mut p = s.frame.rows[0].clone();
                    let local=std::env::var("LOCALAPPDATA").unwrap_or_default();
                    for row in &mut s.frame.rows{
                        row.path=match row.name.as_str(){
                            "Code.exe"=>format!(r"{local}\Programs\Microsoft VS Code\Code.exe"),
                            "RustInspector.exe"=>std::env::current_exe().unwrap().display().to_string(),
                            "msedge.exe"=>r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe".into(),
                            "explorer.exe"=>r"C:\Windows\explorer.exe".into(),
                            "rustc.exe"=>p.path.clone(),
                            name=>format!(r"C:\Windows\System32\{name}"),
                        };
                        s.icons.prime(&row.path);
                    }
                    if std::env::var_os("RI_SCREEN").is_none(){
                        for (i,base) in [1,2,2,2,1,1,5,5].into_iter().enumerate(){
                            let mut child=s.frame.rows[base].clone();
                            child.key.0=11814+32*i as u32;
                            child.cpu/=2.+i as f32;
                            child.input=0;
                            child.output=0;
                            child.rss/=2;
                            child.private/=2;
                            s.frame.rows.push(child);
                        }
                        s.frame.count=s.frame.rows.len();
                        s.groups.flat=std::env::var_os("RI_FLAT").is_some();
                        s.groups.open.insert(s.frame.rows[2].path.to_lowercase());
                        p=s.frame.rows[3].clone();
                        p.command=r#"C:\Windows\explorer.exe /select,"D:\Projects\Report.txt""#.into();
                        s.frame.rows[3].command=p.command.clone();
                        s.order();
                    }
                    s.frame.detail.key = p.key;
                    s.frame.detail.samples = (0..35)
                        .map(|i| Point {
                            at: p.key.1 + (36 - i) * 300_000_000,
                            cpu: if i==0{p.cpu}else{let t=i as f32; (1.5+(t*0.9).sin()+0.45*(t*2.3).cos())*if i%9==2{2.}else{1.}},
                            rss: p.rss - i * 2_000_000,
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
                    if std::env::var_os("RI_LIST").is_some() || narrow{
                        s.frame.selected=None;
                        s.view.selected=None;
                    }
                });
                if std::env::var_os("RI_NAV").is_some(){
                    inspector.update(cx,|s,cx|{
                        s.close(cx);
                        s.navigate("down",cx);
                        assert_eq!(s.view.selected.as_ref().unwrap().key,s.frame.rows[0].key);
                        s.navigate("down",cx);
                        assert!(s.groups.focus.is_some() && s.view.selected.is_none());
                        let collapsed=s.groups.visible.len();
                        s.navigate("right",cx);
                        assert_eq!(s.groups.visible.len(),collapsed+4);
                        s.navigate("right",cx);
                        let target=s.frame.rows[1].key;
                        assert_eq!(s.view.selected.as_ref().unwrap().key,target);
                        s.change_mode(true,cx);
                        assert_eq!(s.groups.visible.len(),s.frame.rows.len());
                        s.change_mode(false,cx);
                        s.navigate("left",cx);
                        s.navigate("enter",cx);
                        assert_eq!(s.groups.visible.len(),collapsed);
                        s.view.search(&target.0.to_string());
                        s.order();
                        assert_eq!(s.frame.rows.len(),1);
                        assert_eq!(s.frame.rows[0].key,target);
                        s.frame.error.clear();
                    })
                }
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
                        if mode=="packets"{
                            s.view.filter.level=3;
                            s.packets.demo(s.frame.rows[3].clone());
                            s.order();s.packet_part=1;
                        }
                        if !narrow && s.view.filter.level>=2{
                            s.view.selected=Some(s.frame.rows[3].clone());
                            s.frame.selected=s.view.selected.clone()
                        }
                    })
                }
                if let Ok(mode)=std::env::var("RI_PROMPT"){
                    inspector.update(cx,|s,cx|{
                        match mode.as_str(){
                            "escape"=>{
                                s.prompt_key("escape",window,cx);
                                assert!(s.prompt.is_none());
                            }
                            "secondary" => s.prompt_key("tab",window,cx),
                            _=>{
                                s.frame=Frame::default();
                                s.view=View::default();
                                s.groups.clear();
                                s.series=Default::default();
                            }
                        }
                    });
                }
                if std::env::var_os("RI_SETTINGS").is_some(){
                    inspector.update(cx,|s,_|s.settings=true)
                }
                if let Ok(kind)=std::env::var("RI_UPDATE"){
                    inspector.update(cx,|s,_|s.update=crate::update::preview_state(&kind))
                }
                window.on_next_frame(move |w, cx| {
                    w.draw(cx).clear(cx);
                    if std::env::var_os("RI_MENU").is_some(){
                        let position=point(px(if narrow{667.}else{282.}),px(if narrow{421.}else{318.}));
                        w.simulate_mouse_move(position,cx);
                        w.dispatch_event(PlatformInput::MouseDown(MouseDownEvent{button:MouseButton::Right,position,click_count:1,..Default::default()}),cx);
                    }
                    w.on_next_frame(move|w,cx|{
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
                    w.refresh();
                });
                inspector
            })
            .detach_and_log_err(cx)
        });
}
