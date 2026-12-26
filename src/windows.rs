use crate::{Key, Process};
use ntapi::ntexapi::{
    NtQuerySystemInformation, SYSTEM_PROCESS_INFORMATION, SystemProcessInformation,
};
use std::{
    io,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, FILETIME, HANDLE},
    NetworkManagement::IpHelper::*,
    Networking::WinSock::{AF_INET, AF_INET6},
    System::Threading::*,
};

#[derive(Default)]
pub struct Census(Vec<u64>);

impl Census {
    pub fn snapshot(&mut self) -> io::Result<Vec<Process>> {
        let mut size = 0;
        if self.0.is_empty() {
            self.0.resize(131072, 0);
        }
        loop {
            let status = unsafe {
                NtQuerySystemInformation(
                    SystemProcessInformation,
                    self.0.as_mut_ptr().cast(),
                    (self.0.len() * 8) as u32,
                    &mut size,
                )
            };
            if status >= 0 {
                break;
            }
            if status as u32 != 0xc0000004 || size > 128 * 1024 * 1024 {
                return Err(io::Error::other(format!("NTSTATUS {status:x}")));
            }
            self.0.resize(size as usize / 8 + 32768, 0);
        }
        let mut result = Vec::new();
        let mut offset = 0;
        loop {
            // Records and UTF-16 names belong to this aligned buffer until the next query.
            let p = unsafe {
                &*self
                    .0
                    .as_ptr()
                    .byte_add(offset)
                    .cast::<SYSTEM_PROCESS_INFORMATION>()
            };
            let pid = p.UniqueProcessId as u32;
            if pid != 0 {
                let name = if p.ImageName.Length == 0 {
                    format!("PID {pid}")
                } else {
                    String::from_utf16_lossy(unsafe {
                        std::slice::from_raw_parts(
                            p.ImageName.Buffer,
                            p.ImageName.Length as usize / 2,
                        )
                    })
                };
                unsafe {
                    result.push(Process {
                        key: Key(pid, *p.CreateTime.QuadPart()),
                        parent: p.InheritedFromUniqueProcessId as u32,
                        name,
                        rss: p.WorkingSetSize as i64,
                        private: p.PrivatePageCount as i64,
                        ticks: *p.UserTime.QuadPart() + *p.KernelTime.QuadPart(),
                        read: *p.ReadTransferCount.QuadPart(),
                        write: *p.WriteTransferCount.QuadPart(),
                        threads: p.NumberOfThreads,
                        handles: p.HandleCount,
                        ..Default::default()
                    });
                }
            }
            if p.NextEntryOffset == 0 {
                break;
            }
            offset += p.NextEntryOffset as usize;
        }
        Ok(result)
    }
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn open(key: Key, rights: u32) -> io::Result<Handle> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | rights, 0, key.0);
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        let h = Handle(h);
        let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
        if GetProcessTimes(h.0, &mut start, &mut end, &mut kernel, &mut user) == 0 {
            return Err(io::Error::last_os_error());
        }
        if (i64::from(start.dwHighDateTime) << 32 | i64::from(start.dwLowDateTime)) != key.1 {
            return Err(io::Error::other(crate::locale::t(
                "This PID now belongs to another process",
            )));
        }
        Ok(h)
    }
}

pub fn command(key: Key) -> Option<String> {
    let process = open(key, 0).ok()?;
    crate::launch::query(process.0)
}

pub fn path(key: Key) -> Option<String> {
    let h = open(key, 0).ok()?;
    let mut buffer = [0u16; 4096];
    let mut size = buffer.len() as u32;
    (unsafe { QueryFullProcessImageNameW(h.0, 0, buffer.as_mut_ptr(), &mut size) } != 0)
        .then(|| String::from_utf16_lossy(&buffer[..size as usize]))
}

pub fn terminate(key: Key) -> io::Result<()> {
    if key.0 <= 4 || key.0 == std::process::id() {
        return Err(io::Error::other(crate::locale::t("Protected process")));
    }
    let h = open(key, PROCESS_TERMINATE)?;
    let mut critical = 0;
    unsafe {
        if IsProcessCritical(h.0, &mut critical) == 0 || critical != 0 {
            return Err(io::Error::other(crate::locale::t(
                "Cannot rule out a critical system process",
            )));
        }
        if TerminateProcess(h.0, 1) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

pub fn connections() -> io::Result<Vec<(u32, SocketAddr)>> {
    let mut result = Vec::new();
    sockets(false, |pid, _, remote| {
        if let Some(remote) = remote {
            result.push((pid, remote))
        }
    })?;
    Ok(result)
}

pub fn same_run(key: Key) -> bool {
    open(key, 0).is_ok()
}

pub fn sockets(
    udp: bool,
    mut visit: impl FnMut(u32, SocketAddr, Option<SocketAddr>),
) -> io::Result<()> {
    let addr = |ip, port: u32| SocketAddr::new(ip, u16::from_be(port as u16));
    for family in [AF_INET, AF_INET6] {
        let mut size = 16384u32;
        let mut buf = Vec::<u32>::new();
        loop {
            buf.resize(size.div_ceil(4) as usize, 0);
            let code = unsafe {
                if udp {
                    GetExtendedUdpTable(
                        buf.as_mut_ptr().cast(),
                        &mut size,
                        0,
                        family as u32,
                        UDP_TABLE_OWNER_PID,
                        0,
                    )
                } else {
                    GetExtendedTcpTable(
                        buf.as_mut_ptr().cast(),
                        &mut size,
                        0,
                        family as u32,
                        TCP_TABLE_OWNER_PID_CONNECTIONS,
                        0,
                    )
                }
            };
            if code == 0 {
                break;
            }
            if code != 122 || size > 64 * 1024 * 1024 {
                return Err(io::Error::from_raw_os_error(code as i32));
            }
        }
        for i in 0..buf[0] as usize {
            unsafe {
                let base = buf.as_ptr().add(1);
                match (udp, family) {
                    (false, AF_INET) => {
                        let r = &*base.cast::<MIB_TCPROW_OWNER_PID>().add(i);
                        if r.dwOwningPid != 0 && r.dwRemotePort != 0 {
                            visit(
                                r.dwOwningPid,
                                addr(
                                    Ipv4Addr::from(r.dwLocalAddr.to_ne_bytes()).into(),
                                    r.dwLocalPort,
                                ),
                                Some(addr(
                                    Ipv4Addr::from(r.dwRemoteAddr.to_ne_bytes()).into(),
                                    r.dwRemotePort,
                                )),
                            )
                        }
                    }
                    (false, _) => {
                        let r = &*base.cast::<MIB_TCP6ROW_OWNER_PID>().add(i);
                        if r.dwOwningPid != 0 && r.dwRemotePort != 0 {
                            visit(
                                r.dwOwningPid,
                                addr(Ipv6Addr::from(r.ucLocalAddr).into(), r.dwLocalPort),
                                Some(addr(Ipv6Addr::from(r.ucRemoteAddr).into(), r.dwRemotePort)),
                            )
                        }
                    }
                    (true, AF_INET) => {
                        let r = &*base.cast::<MIB_UDPROW_OWNER_PID>().add(i);
                        visit(
                            r.dwOwningPid,
                            addr(
                                Ipv4Addr::from(r.dwLocalAddr.to_ne_bytes()).into(),
                                r.dwLocalPort,
                            ),
                            None,
                        )
                    }
                    (true, _) => {
                        let r = &*base.cast::<MIB_UDP6ROW_OWNER_PID>().add(i);
                        visit(
                            r.dwOwningPid,
                            addr(Ipv6Addr::from(r.ucLocalAddr).into(), r.dwLocalPort),
                            None,
                        )
                    }
                }
            }
        }
    }
    Ok(())
}
