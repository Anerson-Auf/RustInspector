use super::Packet;
use crate::{Key, windows};
use etherparse::{NetSlice, SlicedPacket, TransportSlice};
use libloading::os::windows::Library;
use std::{
    collections::{BTreeSet, HashSet},
    ffi::{CStr, CString, c_char, c_void},
    net::{IpAddr, SocketAddr},
    ptr,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
type Result<T> = std::result::Result<T, &'static str>;
const MISSING: &str = "Install Npcap to inspect packets";
const UNAVAILABLE: &str = "Npcap unavailable · check permissions";
type Handle = *mut c_void;
#[repr(C)]
struct Device {
    next: *mut Device,
    name: *const c_char,
    description: *const c_char,
    addresses: *mut Address,
    flags: u32,
}
#[repr(C)]
struct Address {
    next: *mut Address,
    addr: *const u8,
    mask: Handle,
    broadcast: Handle,
    destination: Handle,
}
#[repr(C)]
struct Program {
    length: u32,
    code: Handle,
}
#[repr(C)]
struct Header {
    seconds: i32,
    micros: i32,
    captured: u32,
    length: u32,
}

// Npcap's wpcap.dll uses the Windows C ABI, including 32-bit timeval fields on x64.
macro_rules! api{
    ($($name:ident($($arg:ty),*) -> $ret:ty;)*)=>{
        struct Api{
            $($name:unsafe extern "C" fn($($arg),*)->$ret,)*
            _dll:Library
        }
        impl Api{
            fn load()->Result<Self>{
                use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
                let mut path=[0u16;512];
                let n=unsafe{GetSystemDirectoryW(path.as_mut_ptr(),512)} as usize;
                if n==0||n>=path.len(){return Err(MISSING)}
                let path=format!(r"{}\Npcap\wpcap.dll",String::from_utf16(&path[..n]).map_err(|_|MISSING)?);
                unsafe{
                    let dll=Library::load_with_flags(path,0x100|0x800).map_err(|_|MISSING)?;
                    Ok(Self{$($name:*dll.get(concat!(stringify!($name),"\0").as_bytes()).map_err(|_|MISSING)?,)*_dll:dll})
                }
            }
        }
    }
}
api! {
    pcap_findalldevs(*mut *mut Device,*mut c_char)->i32;
    pcap_freealldevs(*mut Device)->();
    pcap_open_live(*const c_char,i32,i32,i32,*mut c_char)->Handle;
    pcap_datalink(Handle)->i32;
    pcap_setnonblock(Handle,i32,*mut c_char)->i32;
    pcap_compile(Handle,*mut Program,*const c_char,i32,u32)->i32;
    pcap_setfilter(Handle,*mut Program)->i32;
    pcap_freecode(*mut Program)->();
    pcap_next_ex(Handle,*mut *const Header,*mut *const u8)->i32;
    pcap_close(Handle)->();
}

struct Adapter {
    name: CString,
    ips: HashSet<IpAddr>,
}
impl Api {
    fn adapters(&self) -> Result<Vec<Adapter>> {
        let mut head = ptr::null_mut();
        let mut result = Vec::new();
        unsafe {
            if (self.pcap_findalldevs)(&mut head, [0; 256].as_mut_ptr()) != 0 {
                return Err(UNAVAILABLE);
            }
            let mut cursor = head;
            while let Some(d) = cursor.as_ref() {
                cursor = d.next;
                if d.name.is_null() {
                    continue;
                }
                let name = CStr::from_ptr(d.name).to_owned();
                let mut ips = HashSet::new();
                if name.to_bytes().ends_with(b"NPF_Loopback") {
                    ips.insert(IpAddr::from([127, 0, 0, 1]));
                    ips.insert(IpAddr::V6(std::net::Ipv6Addr::LOCALHOST));
                } else if d.flags & 2 == 0 {
                    continue;
                }
                let mut addr = d.addresses;
                while let Some(a) = addr.as_ref() {
                    addr = a.next;
                    if !a.addr.is_null() {
                        match a.addr.cast::<u16>().read_unaligned() {
                            2 => {
                                ips.insert(IpAddr::from(
                                    a.addr.add(4).cast::<[u8; 4]>().read_unaligned(),
                                ));
                            }
                            23 => {
                                ips.insert(IpAddr::from(
                                    a.addr.add(8).cast::<[u8; 16]>().read_unaligned(),
                                ));
                            }
                            _ => (),
                        }
                    }
                }
                if !ips.is_empty() {
                    result.push(Adapter { name, ips })
                }
            }
            if !head.is_null() {
                (self.pcap_freealldevs)(head)
            }
        }
        if result.is_empty() {
            Err(UNAVAILABLE)
        } else {
            Ok(result)
        }
    }
}

#[derive(Default)]
struct Bindings {
    tcp: HashSet<(SocketAddr, SocketAddr)>,
    udp: HashSet<SocketAddr>,
}
impl Bindings {
    fn read(pid: u32) -> Result<Self> {
        let mut b = Self::default();
        let mut shared = HashSet::new();
        for udp in [false, true] {
            windows::sockets(udp, |owner, local, remote| {
                if owner == pid {
                    if let Some(remote) = remote {
                        b.tcp.insert((local, remote));
                    } else {
                        b.udp.insert(local);
                    }
                } else if udp {
                    shared.insert(local.port());
                }
            })
            .map_err(|_| "Socket table unavailable")?;
        }
        b.udp.retain(|a| !shared.contains(&a.port()));
        Ok(b)
    }
    fn matches(&self, local: SocketAddr, remote: SocketAddr, tcp: bool) -> bool {
        if tcp {
            return self.tcp.contains(&(local, remote));
        }
        let wildcard = if local.is_ipv4() {
            IpAddr::from([0; 4])
        } else {
            IpAddr::from([0; 16])
        };
        self.udp.contains(&local) || self.udp.contains(&SocketAddr::new(wildcard, local.port()))
    }
    fn ports(&self, adapter: &Adapter) -> BTreeSet<(bool, u16)> {
        self.tcp
            .iter()
            .map(|(a, _)| (true, a))
            .chain(self.udp.iter().map(|a| (false, a)))
            .filter(|(_, a)| a.ip().is_unspecified() || adapter.ips.contains(&a.ip()))
            .map(|(tcp, a)| (tcp, a.port()))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .take(128)
            .collect()
    }
}

struct Reader<'a> {
    api: &'a Api,
    adapter: &'a Adapter,
    handle: Handle,
    link: i32,
    ports: BTreeSet<(bool, u16)>,
}
impl Drop for Reader<'_> {
    fn drop(&mut self) {
        unsafe { (self.api.pcap_close)(self.handle) }
    }
}
impl<'a> Reader<'a> {
    fn open(api: &'a Api, adapter: &'a Adapter) -> Result<Self> {
        unsafe {
            let mut err = [0; 256];
            let h = (api.pcap_open_live)(adapter.name.as_ptr(), 65535, 0, 50, err.as_mut_ptr());
            if h.is_null() {
                return Err(UNAVAILABLE);
            }
            let reader = Self {
                api,
                adapter,
                handle: h,
                link: (api.pcap_datalink)(h),
                ports: Default::default(),
            };
            if !matches!(reader.link, 0 | 1 | 12)
                || (api.pcap_setnonblock)(h, 1, err.as_mut_ptr()) != 0
            {
                return Err(UNAVAILABLE);
            }
            Ok(reader)
        }
    }
    fn restrict(&mut self, ports: BTreeSet<(bool, u16)>) -> Result<()> {
        if self.ports == ports {
            return Ok(());
        }
        let filter = ports
            .iter()
            .map(|(tcp, p)| format!("{} src port {p}", if *tcp { "tcp" } else { "udp" }))
            .collect::<Vec<_>>()
            .join(" or ");
        let filter = CString::new(filter).unwrap();
        let mut program = Program {
            length: 0,
            code: ptr::null_mut(),
        };
        unsafe {
            if (self.api.pcap_compile)(self.handle, &mut program, filter.as_ptr(), 1, u32::MAX) != 0
            {
                return Err(UNAVAILABLE);
            }
            let res = (self.api.pcap_setfilter)(self.handle, &mut program);
            (self.api.pcap_freecode)(&mut program);
            if res != 0 {
                return Err(UNAVAILABLE);
            }
        }
        self.ports = ports;
        Ok(())
    }
    fn drain(&mut self, b: &Bindings, consume: &mut impl FnMut(Packet)) -> Result<()> {
        for _ in 0..32 {
            let mut head = ptr::null();
            let mut data = ptr::null();
            let (time, bytes) = unsafe {
                match (self.api.pcap_next_ex)(self.handle, &mut head, &mut data) {
                    0 => break,
                    1 => (),
                    _ => return Err(UNAVAILABLE),
                }
                let h = &*head;
                if h.captured > 65535 || h.captured != h.length || data.is_null() {
                    continue;
                }
                (
                    crate::EPOCH + h.seconds as i64 * 10000000 + h.micros as i64 * 10,
                    std::slice::from_raw_parts(data, h.captured as usize),
                )
            };
            let sliced = match self.link {
                1 => SlicedPacket::from_ethernet(bytes),
                0 if bytes.len() > 4 => SlicedPacket::from_ip(&bytes[4..]),
                12 => SlicedPacket::from_ip(bytes),
                _ => continue,
            };
            let Ok(s) = sliced else { continue };
            let (src, dst): (IpAddr, IpAddr) = match s.net {
                Some(NetSlice::Ipv4(h)) => (
                    h.header().source_addr().into(),
                    h.header().destination_addr().into(),
                ),
                Some(NetSlice::Ipv6(h)) => (
                    h.header().source_addr().into(),
                    h.header().destination_addr().into(),
                ),
                _ => continue,
            };
            if !self.adapter.ips.contains(&src) {
                continue;
            }
            let (tcp, local, remote, body) = match s.transport {
                Some(TransportSlice::Tcp(t)) => {
                    (true, t.source_port(), t.destination_port(), t.payload())
                }
                Some(TransportSlice::Udp(t)) => {
                    (false, t.source_port(), t.destination_port(), t.payload())
                }
                _ => continue,
            };
            let local = SocketAddr::new(src, local);
            let remote = SocketAddr::new(dst, remote);
            if !body.is_empty() && b.matches(local, remote, tcp) {
                consume(Packet::decode(local, remote, tcp, body, time))
            }
        }
        Ok(())
    }
}
pub(super) fn capture(
    key: Key,
    active: &AtomicBool,
    mut consume: impl FnMut(Packet),
) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(120);
    let api = Api::load()?;
    let adapters = api.adapters()?;
    let mut readers: Vec<Option<Reader>> = adapters.iter().map(|_| None).collect();
    while active.load(Ordering::Acquire) && Instant::now() < until {
        if !windows::same_run(key) {
            return Err("Process ended or inaccessible");
        }
        let b = Bindings::read(key.0)?;
        let mut count = 0;
        let mut attempted = false;
        for (r, adapter) in readers.iter_mut().zip(&adapters) {
            let ports = b.ports(adapter);
            if ports.is_empty() || count >= 4 {
                *r = None;
                continue;
            }
            attempted = true;
            if r.is_none() {
                *r = Reader::open(&api, adapter).ok()
            }
            if let Some(reader) = r {
                reader.restrict(ports)?;
                count += 1;
            }
        }
        if attempted && count == 0 {
            return Err(UNAVAILABLE);
        }
        for _ in 0..6 {
            if !active.load(Ordering::Acquire) || Instant::now() >= until {
                return Ok(());
            }
            if count != 0 && !windows::same_run(key) {
                return Err("Process ended or inaccessible");
            }
            for reader in readers.iter_mut().flatten() {
                reader.drain(&b, &mut consume)?
            }
            std::thread::sleep(Duration::from_millis(90));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restricts_peers_and_protocols() {
        let mut b = Bindings::default();
        let local = "127.0.0.1:41234".parse().unwrap();
        let peer = "127.0.0.1:80".parse().unwrap();
        b.tcp.insert((local, peer));
        assert!(b.matches(local, peer, true));
        assert!(!b.matches(local, local, true));
        assert!(!b.matches(local, peer, false));
        b.udp.insert("0.0.0.0:41234".parse().unwrap());
        assert!(b.matches(local, peer, false));
        assert!(!b.matches(peer, local, false));
    }
    #[test]
    #[ignore = "requires local Npcap loopback"]
    fn loopback_only() {
        use std::net::UdpSocket;
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        let sink = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = sender.local_addr().unwrap();
        let peer = sink.local_addr().unwrap();
        assert!(
            Bindings::read(std::process::id())
                .unwrap()
                .matches(addr, peer, false)
        );
        let b = Bindings {
            udp: HashSet::from([addr]),
            ..Default::default()
        };
        let api = Api::load().unwrap();
        let adapters = api.adapters().unwrap();
        let a = adapters
            .iter()
            .find(|a| a.ips.contains(&addr.ip()))
            .unwrap();
        let mut r = Reader::open(&api, a).unwrap();
        r.restrict(b.ports(a)).unwrap();
        for _ in 0..12 {
            sender.send_to(b"inspector-local", peer).unwrap();
            std::thread::sleep(Duration::from_millis(125));
            let mut ok = false;
            r.drain(&b, &mut |p| {
                ok |= p.local == addr && p.remote == peer && p.payload == "inspector-local"
            })
            .unwrap();
            if ok {
                return;
            }
        }
        panic!("no local datagram")
    }
}
