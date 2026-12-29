mod native;

use crate::{Process, activity, launch, monitor::View};
use std::{
    collections::VecDeque,
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

const CAPACITY: usize = 128;
const LIMIT: usize = 2048;
#[derive(Debug)]
pub struct Packet {
    pub local: SocketAddr,
    pub remote: SocketAddr,
    pub protocol: &'static str,
    pub size: usize,
    pub headers: String,
    pub payload: String,
    pub hidden: bool,
    pub truncated: bool,
    pub time: i64,
}

impl Packet {
    pub fn decode(
        local: SocketAddr,
        remote: SocketAddr,
        tcp: bool,
        data: &[u8],
        time: i64,
    ) -> Self {
        let mut p = Self {
            local,
            remote,
            protocol: if tcp { "TCP" } else { "UDP" },
            size: data.len(),
            headers: String::new(),
            payload: String::new(),
            time,
            hidden: false,
            truncated: data.len() > LIMIT,
        };
        let chunk = &data[..data.len().min(LIMIT)];
        let encrypted = matches!(remote.port(), 443 | 853 | 465 | 993 | 995 | 8443)
            || matches!(chunk, [20..=24, 3, 0..=4, ..]);
        let raw = std::str::from_utf8(chunk).or_else(|e| {
            if e.error_len().is_none() && p.truncated {
                std::str::from_utf8(&chunk[..e.valid_up_to()])
            } else {
                Err(e)
            }
        });
        let Ok(raw) = raw else {
            p.hidden = true;
            return p;
        };
        if encrypted
            || raw
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
        {
            p.hidden = true;
            return p;
        }
        let mut body = raw;
        if raw.lines().next().is_some_and(|s| s.contains(" HTTP/1.")) {
            p.protocol = "HTTP";
            let (headers, rest) = raw.split_once("\r\n\r\n").unwrap_or((raw, ""));
            body = rest;
            for (i, line) in headers.lines().enumerate() {
                if i == 0 {
                    if let Some((path, _)) = line.split_once('?') {
                        p.headers.push_str(&launch::clean(path));
                        p.headers.push_str("?***")
                    } else {
                        p.headers.push_str(&launch::clean(line))
                    }
                } else if let Some((name, _)) = line.split_once(':') {
                    if matches!(
                        name.trim().to_ascii_lowercase().as_str(),
                        "host"
                            | "user-agent"
                            | "accept"
                            | "content-length"
                            | "content-type"
                            | "connection"
                            | "accept-encoding"
                    ) {
                        p.headers.push_str(&launch::clean(line))
                    } else {
                        p.headers.push_str(name);
                        p.headers.push_str(": ***")
                    }
                }
                p.headers.push('\n')
            }
        }
        p.payload = body
            .lines()
            .map(launch::clean)
            .collect::<Vec<_>>()
            .join("\n");
        p
    }
    pub fn text(&self) -> String {
        format!(
            "{}  {} → {}\n{}{}",
            self.protocol, self.local, self.remote, self.headers, self.payload
        )
    }
    pub fn hex(&self) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        let data = format!("{}{}", self.headers, self.payload);
        for (i, chunk) in data.as_bytes().chunks(8).enumerate() {
            let _ = write!(out, "{:04X}   ", i * 8);
            for b in chunk {
                let _ = write!(out, "{b:02X} ");
            }
            out.push('\n')
        }
        out
    }
}

#[derive(Default)]
struct Buffer {
    rows: VecDeque<(i64, Arc<Packet>)>,
    next_row: i64,
    status: &'static str,
}
impl Buffer {
    fn push(&mut self, p: Packet) {
        if self.rows.len() == CAPACITY {
            self.rows.pop_back();
        }
        // Several previews can share one timestamp. Selection follows the buffered row.
        self.next_row += 1;
        self.rows.push_front((self.next_row, Arc::new(p)))
    }
}
#[derive(Default)]
pub struct Session {
    pub owner: Option<Process>,
    active: Arc<AtomicBool>,
    buffer: Arc<Mutex<Buffer>>,
}

impl Session {
    pub fn running(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
    pub fn stop(&self) {
        self.active.store(false, Ordering::Release)
    }
    pub fn status(&self) -> &'static str {
        if self.running() {
            "Recording"
        } else {
            let status = self.buffer.lock().unwrap().status;
            if self.owner.is_some() && status.is_empty() {
                "Stopped"
            } else {
                status
            }
        }
    }
    pub fn start(&mut self, p: &Process) {
        *self = Self::default();
        self.owner = Some(p.clone());
        self.active.store(true, Ordering::Release);
        let active = self.active.clone();
        let buffer = self.buffer.clone();
        let key = p.key;
        let result = std::thread::Builder::new()
            .name("packets".into())
            .spawn(move || {
                let end = native::capture(key, &active, |p| {
                    if active.load(Ordering::Acquire) {
                        buffer.lock().unwrap().push(p)
                    }
                });
                buffer.lock().unwrap().status = end.err().unwrap_or("Stopped");
                active.store(false, Ordering::Release)
            });
        if result.is_err() {
            self.stop();
            self.buffer.lock().unwrap().status = "Capture unavailable"
        }
    }
    pub fn rows(&self, v: &View) -> Vec<Process> {
        let Some(p) = &self.owner else {
            return Vec::new();
        };
        if v.run.is_some_and(|k| k != p.key) {
            return Vec::new();
        }
        let items = self.buffer.lock().unwrap().rows.clone();
        items
            .into_iter()
            .filter_map(|(row, packet)| {
                let target = packet.remote.to_string();
                if v.filter.kind != 0 && activity::PROTOCOLS[v.filter.kind] != packet.protocol {
                    return None;
                }
                if v.filter.exact_target {
                    if v.query != target {
                        return None;
                    }
                } else if !v.query.is_empty()
                    && ![
                        p.name.as_str(),
                        &target,
                        packet.protocol,
                        &packet.headers,
                        &packet.payload,
                        &p.key.0.to_string(),
                    ]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&v.query))
                {
                    return None;
                }
                Some(Process {
                    entry: activity::Entry {
                        row,
                        kind: packet.protocol.into(),
                        count: 1,
                        ..Default::default()
                    },
                    target,
                    rx: 0,
                    tx: packet.size as i64,
                    seen: packet.time,
                    packet: Some(packet),
                    active: self.running(),
                    ..p.clone()
                })
            })
            .collect()
    }
    #[cfg(feature = "preview")]
    pub fn demo(&mut self, p: Process) {
        self.owner = Some(p);
        let mut b = self.buffer.lock().unwrap();
        b.status = "Stopped";
        for i in 1..16 {
            b.push(Packet::decode("192.0.2.1:51312".parse().unwrap(),format!("192.0.2.{i}:80").parse().unwrap(),true,
                b"POST /reports HTTP/1.1\r\nHost: example.org\r\nAuthorization: Bearer private\r\nContent-Type: application/json\r\n\r\n{\"status\":\"ready\"}",crate::now()+i*10000000))
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn packet(port: u16, bytes: &[u8]) -> Packet {
        Packet::decode(
            "127.0.0.1:1234".parse().unwrap(),
            ([127, 0, 0, 1], port).into(),
            true,
            bytes,
            1,
        )
    }
    #[test]
    fn previews_never_hex_encode_original_secrets() {
        let a=packet(80,b"POST /?a=xyz HTTP/1.1\r\nCookie: xyz\r\nAuthorization: Bearer xyz\r\nHost: example.org\r\n\r\n{\"token\":\"xyz\"}");
        assert!(!a.text().contains("xyz"));
        assert!(!a.hex().replace(['\n', ' '], "").contains("78797A"));
        assert!(a.headers.contains("example.org"));
        for b in [
            packet(443, b"xyz"),
            packet(321, b"\x16\x03\x03xyz"),
            packet(80, b"\xffxyz"),
        ] {
            assert!(b.hidden && b.hex().is_empty())
        }
    }
    #[test]
    fn preview_rows_keep_distinct_selection_ids_at_the_same_time() {
        let mut session = Session::default();
        session.owner = Some(Process::default());
        let mut v = View::default();
        for port in [80, 81] {
            session
                .buffer
                .lock()
                .unwrap()
                .push(packet(port, b"example"));
        }
        let rows = session.rows(&v);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].seen, rows[1].seen);
        assert_ne!(rows[0].entry.row, rows[1].entry.row);
        let selected = rows[1].entry.row;
        session.buffer.lock().unwrap().push(packet(82, b"next"));
        v.filter_target("127.0.0.1:80");
        let filtered = session.rows(&v);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].entry.row, selected);
    }

    #[test]
    fn bounded_and_filterable() {
        let mut session = Session::default();
        session.owner = Some(Process::default());
        for _ in 0..150 {
            session
                .buffer
                .lock()
                .unwrap()
                .push(packet(80, &[b'x'; 5000]))
        }
        let mut v = View::default();
        let rows = session.rows(&v);
        assert_eq!(rows.len(), 128);
        assert_eq!(rows[0].packet.as_ref().unwrap().payload.len(), 2048);
        v.filter_target("127.0.0.1:81");
        assert!(session.rows(&v).is_empty());
        v.filter_target("127.0.0.1:80");
        assert_eq!(session.rows(&v).len(), 128);
        v.filter.kind = 4;
        assert!(session.rows(&v).is_empty());
    }
}
