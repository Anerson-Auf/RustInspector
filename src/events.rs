use crate::{EPOCH, Key, Process};
use ferrisetw::{native::time::FileTime, parser::Parser, provider::Provider, trace::UserTrace};
use std::{
    net::{IpAddr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver},
    },
};

pub enum Event {
    Start(Box<Process>),
    End(Key),
    Request(u32, String, i64, i64),
}

pub struct Feed {
    pub queue: Receiver<(i64, Event)>,
    pub lost: Arc<AtomicU64>,
    pub trace: Option<UserTrace>,
}

fn request(verb: &str, target: &str) -> Option<String> {
    let raw = target.split(['?', '#']).next()?.trim();
    let path = if raw.starts_with('/') && !raw.starts_with("//") {
        raw.to_owned()
    } else {
        let url = url::Url::parse(raw).ok()?;
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        format!("{}{}", url.origin().ascii_serialization(), url.path())
    };
    let method = match verb.trim() {
        "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" | "OPTIONS" => verb.trim(),
        _ => "HTTP",
    };
    Some(format!(
        "{method} {}",
        path.chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect::<String>()
    ))
}

fn describe_request(mut label: String, headers: &str, status: Option<u32>) -> String {
    for line in headers.lines().take(100) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("content-type") {
            let mime = value
                .split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let kind = match mime.as_str() {
                "application/json" => "JSON",
                "application/x-www-form-urlencoded" => "form",
                "multipart/form-data" => "multipart",
                "text/plain" => "text",
                "text/xml" | "application/xml" => "XML",
                "application/octet-stream" => "binary",
                _ => continue,
            };
            label.push_str(&format!(" · {kind}"));
        } else if name.eq_ignore_ascii_case("content-length")
            && let Ok(size) = value.trim().parse::<u64>()
        {
            label.push_str(&format!(" · {size} B"));
        }
    }
    if let Some(code @ 100..=599) = status {
        label.push_str(&format!(" · HTTP {code}"))
    }
    label
}

pub fn subscribe() -> Feed {
    let (tx, queue) = mpsc::sync_channel(4096);
    let lost = Arc::new(AtomicU64::default());
    let mut trace = UserTrace::new()
        .named(format!("RustInspector-{}", std::process::id()))
        .stop_if_exist(false);
    for (kind, guid, mask) in [
        (0, 0x22fb2cd6_0e7b_422b_a0c7_2fad1fd0e716u128, 16),
        (1, 0x7dd42a49_5329_4832_8dfd_43d979153a88, 0),
        (2, 0x1c95126e_7eea_49a9_a3fe_a378b03ddb4d, 0),
        (3, 0x43d1a55c_76d6_4f7e_995c_64c711e5cafe, 0),
        (4, 0x7d44233d_3055_4b9c_ba64_0d47ca40a232, 0),
    ] {
        let tx = tx.clone();
        let dropped = lost.clone();
        let provider = Provider::by_guid(guid)
            .any(mask)
            .add_callback(move |record, locator| {
                let id = record.event_id();
                if !matches!(
                    (kind, id),
                    (0, 1 | 2)
                        | (1, 10 | 11 | 12 | 26 | 27 | 28 | 42 | 43 | 58 | 59)
                        | (2, 3006)
                        | (3, 102 | 104 | 1057)
                        | (4, 813)
                ) {
                    return;
                }
                let parse = || -> Option<Event> {
                    let schema = locator.event_schema(record).ok()?;
                    let p = Parser::create(record, &schema);
                    let string = |s: &str| p.try_parse::<String>(s).ok();
                    match kind {
                        0 => {
                            let time = p.try_parse::<FileTime>("CreateTime").ok()?;
                            let key = Key(
                                p.try_parse("ProcessID").ok()?,
                                (time.as_unix_timestamp_nanos() / 100) as i64 + EPOCH,
                            );
                            if id == 2 {
                                return Some(Event::End(key));
                            }
                            let path = string("ImageName").unwrap_or_default();
                            let name = if path.is_empty() {
                                format!("PID {}", key.0)
                            } else {
                                path.rsplit('\\').next()?.to_string()
                            };
                            Some(Event::Start(Box::new(Process {
                                key,
                                command: crate::launch::clean(
                                    &string("CommandLine").unwrap_or_default(),
                                ),
                                parent: p.try_parse("ParentProcessID").ok()?,
                                path,
                                name,
                                ..Default::default()
                            })))
                        }
                        1 => {
                            let recv = matches!(id, 11 | 27 | 43 | 59);
                            let prefix = if id >= 42 { "UDP" } else { "TCP" };
                            let ip = p
                                .try_parse::<IpAddr>(if recv { "saddr" } else { "daddr" })
                                .ok()?;
                            let port = u16::from_be(
                                p.try_parse(if recv { "sport" } else { "dport" }).ok()?,
                            );
                            let size = i64::from(p.try_parse::<u32>("size").ok()?);
                            let address = SocketAddr::new(ip, port);
                            Some(Event::Request(
                                p.try_parse("PID").ok()?,
                                format!("{prefix} {address}"),
                                if recv { size } else { 0 },
                                if recv { 0 } else { size },
                            ))
                        }
                        2 => {
                            let host = string("QueryName")?;
                            if host.len() > 255 || host.chars().any(char::is_control) {
                                return None;
                            }
                            let typ = match p.try_parse::<u32>("QueryType").unwrap_or(0) {
                                1 => "A",
                                28 => "AAAA",
                                5 => "CNAME",
                                12 => "PTR",
                                16 => "TXT",
                                _ => "?",
                            };
                            Some(Event::Request(
                                record.process_id(),
                                format!("DNS {typ} {host}"),
                                0,
                                0,
                            ))
                        }
                        _ => {
                            let detail = request(
                                &string("Verb").unwrap_or_default(),
                                &string(if id == 104 { "ObjectName" } else { "URL" })?,
                            )?;
                            let detail = describe_request(
                                detail,
                                &string(if id == 1057 {
                                    "RequestHeaders"
                                } else {
                                    "Headers"
                                })
                                .unwrap_or_default(),
                                p.try_parse("Status").ok(),
                            );
                            Some(Event::Request(record.process_id(), detail, 0, 0))
                        }
                    }
                };
                if let Some(event) = parse()
                    && tx.try_send((record.raw_timestamp(), event)).is_err()
                {
                    dropped.fetch_add(1, Ordering::Relaxed);
                }
            })
            .build();
        trace = trace.enable(provider);
    }
    Feed {
        queue,
        lost,
        trace: trace.start_and_process().ok(),
    }
}

#[test]
fn strips_credentials_and_query() {
    assert_eq!(
        request(
            "GET",
            "https://me:password@example.org/public?token=a#secret"
        )
        .unwrap(),
        "GET https://example.org/public"
    );
    assert_eq!(request("POST", "/send?q=1").unwrap(), "POST /send");
    assert!(request("GET", "//a:b@test").is_none());
    assert_eq!(
        describe_request(
            "POST /".into(),
            "Authorization: hidden\r\nContent-Type: application/json; charset=utf-8\r\nCookie: secret\r\nContent-Length: 42",
            Some(201)
        ),
        "POST / · JSON · 42 B · HTTP 201"
    );
}
