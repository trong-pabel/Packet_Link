//! All Win32 calls of the core. Every `unsafe` block states why it is sound.

use crate::lan::{Adapter, Net, Profile, Route, Signal};
use std::fs::File;
use std::io;
use std::net::Ipv4Addr;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::Once;
use windows::Win32::Foundation::{HANDLE, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::NET_LUID_LH;
use windows::Win32::Networking::NetworkListManager::*;
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN, SOCKADDR_INET};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::{FOLDERID_Downloads, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::PCWSTR;

static SIGNAL: Signal = Signal::new();

/// The production source of network facts.
pub struct WinNet;

impl WinNet {
    pub fn new() -> Self {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            let mut h = HANDLE::default();
            // SAFETY: the callbacks are 'static functions that touch only a static atomic, no context
            // is passed, and the registrations stay valid until process exit.
            let ok = unsafe {
                [
                    NotifyIpInterfaceChange(AF_INET, Some(on_interface), None, false, &mut h),
                    NotifyUnicastIpAddressChange(AF_INET, Some(on_address), None, false, &mut h),
                    NotifyRouteChange2(AF_INET, Some(on_route), std::ptr::null(), false, &mut h),
                ]
            };
            if ok.iter().any(|e| *e != NO_ERROR) {
                tracing::warn!(
                    "network change notifications are incomplete; the periodic check still runs"
                );
            }
        });
        Self
    }
}

impl Default for WinNet {
    fn default() -> Self {
        Self::new()
    }
}

unsafe extern "system" fn on_interface(
    _: *const core::ffi::c_void,
    _: *const MIB_IPINTERFACE_ROW,
    _: MIB_NOTIFICATION_TYPE,
) {
    SIGNAL.raise();
}
unsafe extern "system" fn on_address(
    _: *const core::ffi::c_void,
    _: *const MIB_UNICASTIPADDRESS_ROW,
    _: MIB_NOTIFICATION_TYPE,
) {
    SIGNAL.raise();
}
unsafe extern "system" fn on_route(
    _: *const core::ffi::c_void,
    _: *const MIB_IPFORWARD_ROW2,
    _: MIB_NOTIFICATION_TYPE,
) {
    SIGNAL.raise();
}

impl Net for WinNet {
    fn adapters(&self) -> Vec<Adapter> {
        list_adapters().unwrap_or_default()
    }

    fn route(&self, from: Ipv4Addr, to: Ipv4Addr) -> Option<Route> {
        let (src, dst) = (sockaddr(from), sockaddr(to));
        let mut row = MIB_IPFORWARD_ROW2::default();
        let mut best = SOCKADDR_INET::default();
        // SAFETY: all pointers refer to live, properly typed locals for the duration of the call.
        // No interface is given, so Windows reports the route it would really use.
        let e = unsafe { GetBestRoute2(None, 0, Some(&src), &dst, 0, &mut row, &mut best) };
        if e != NO_ERROR {
            return None;
        }
        // SAFETY: on success with IPv4 input every returned address is IPv4 and the unions are plain data.
        unsafe {
            Some(Route {
                luid: row.InterfaceLuid.Value,
                source: ipv4(&best.Ipv4),
                on_link: row.NextHop.si_family == AF_INET
                    && ipv4(&row.NextHop.Ipv4).is_unspecified(),
            })
        }
    }

    fn signal(&self) -> &Signal {
        &SIGNAL
    }
}

fn sockaddr(ip: Ipv4Addr) -> SOCKADDR_INET {
    let mut a = SOCKADDR_INET::default();
    a.Ipv4.sin_family = AF_INET;
    a.Ipv4.sin_addr.S_un.S_addr = u32::from_ne_bytes(ip.octets());
    a
}

fn ipv4(a: &SOCKADDR_IN) -> Ipv4Addr {
    // SAFETY: every view of this union is plain bytes.
    Ipv4Addr::from(unsafe { a.sin_addr.S_un.S_addr }.to_ne_bytes())
}

fn list_adapters() -> Option<Vec<Adapter>> {
    let networks = networks();
    let flags = GAA_FLAG_INCLUDE_GATEWAYS
        | GAA_FLAG_SKIP_ANYCAST
        | GAA_FLAG_SKIP_MULTICAST
        | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 32 * 1024u32;
    let mut buf: Vec<u64> = Vec::new(); // u64 keeps the 8-byte alignment the structures need
    for _ in 0..4 {
        buf = vec![0; (size as usize).div_ceil(8)];
        // SAFETY: `buf` is aligned and at least `size` bytes long.
        let e = unsafe {
            GetAdaptersAddresses(
                AF_INET.0.into(),
                flags,
                None,
                Some(buf.as_mut_ptr().cast()),
                &mut size,
            )
        };
        match e {
            0 => break,
            111 => buf.clear(), // ERROR_BUFFER_OVERFLOW: `size` now holds the required length
            _ => return None,
        }
    }
    if buf.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    let mut p: *const IP_ADAPTER_ADDRESSES_LH = buf.as_ptr().cast();
    // SAFETY: Windows filled `buf` with linked lists whose pointers are null or point into `buf`,
    // which outlives this loop. Only the IPv4 family was requested, so socket addresses are SOCKADDR_IN.
    unsafe {
        while let Some(a) = p.as_ref() {
            p = a.Next;
            let guid = a.AdapterName.to_string().unwrap_or_default().to_uppercase();
            let mut addrs = Vec::new();
            let mut u = a.FirstUnicastAddress;
            while let Some(x) = u.as_ref() {
                u = x.Next;
                let sa = x.Address.lpSockaddr.cast::<SOCKADDR_IN>().as_ref();
                // 4 = IpDadStatePreferred: tentative or duplicate addresses are not usable.
                if let Some(sa) = sa.filter(|s| s.sin_family == AF_INET && x.DadState.0 == 4) {
                    addrs.push((ipv4(sa), x.OnLinkPrefixLength));
                }
            }
            let mut gateways = Vec::new();
            let mut g = a.FirstGatewayAddress;
            while let Some(x) = g.as_ref() {
                g = x.Next;
                if let Some(sa) = x
                    .Address
                    .lpSockaddr
                    .cast::<SOCKADDR_IN>()
                    .as_ref()
                    .filter(|s| s.sin_family == AF_INET)
                {
                    gateways.push(ipv4(sa));
                }
            }
            addrs.sort();
            gateways.sort();
            let net = networks.iter().find(|n| n.0 == guid);
            out.push(Adapter {
                luid: a.Luid.Value,
                name: a.FriendlyName.to_string().unwrap_or_default(),
                if_type: a.IfType,
                hardware: is_physical(a.Luid, a.IfType),
                up: a.OperStatus.0 == 1,
                profile: net.map_or(Profile::Unknown, |n| n.2),
                network_id: net.map(|n| n.1.clone()).unwrap_or_default(),
                guid,
                addrs,
                gateways,
            });
        }
    }
    Some(out)
}

/// NDIS must report a hardware interface with a physical connector and the matching physical medium.
/// TAP drivers, Hyper-V, WSL, Docker, VMware and VirtualBox adapters fail at least one of these.
fn is_physical(luid: NET_LUID_LH, if_type: u32) -> bool {
    let mut row = MIB_IF_ROW2 {
        InterfaceLuid: luid,
        ..Default::default()
    };
    // SAFETY: `row` is a live MIB_IF_ROW2 identified by its LUID as the API requires.
    if unsafe { GetIfEntry2(&mut row) } != NO_ERROR {
        return false;
    }
    let flags = row.InterfaceAndOperStatusFlags._bitfield;
    let (hardware, connector) = (flags & 1 != 0, flags & 4 != 0);
    let medium = row.PhysicalMediumType.0;
    hardware
        && connector
        && if if_type == 71 {
            medium == 9 || medium == 1
        } else {
            medium == 14
        }
}

/// (adapter GUID, network GUID, category) for every connected network.
fn networks() -> Vec<(String, String, Profile)> {
    let mut out = Vec::new();
    // SAFETY: COM is initialised on this thread before use and released afterwards only if this call
    // initialised it; interface pointers are dropped before CoUninitialize.
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let mut collect = || -> windows::core::Result<()> {
            let mgr: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
            let list = mgr.GetNetworkConnections()?;
            loop {
                let mut item = [None];
                let mut n = 0;
                list.Next(&mut item, Some(&mut n))?;
                let Some(c) = item[0].take().filter(|_| n == 1) else {
                    return Ok(());
                };
                let net = c.GetNetwork()?;
                let profile = match net.GetCategory()? {
                    NLM_NETWORK_CATEGORY_PRIVATE => Profile::Private,
                    NLM_NETWORK_CATEGORY_PUBLIC => Profile::Public,
                    NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED => Profile::Domain,
                    _ => Profile::Unknown,
                };
                out.push((
                    format!("{{{:?}}}", c.GetAdapterId()?).to_uppercase(),
                    format!("{:?}", net.GetNetworkId()?),
                    profile,
                ));
            }
        };
        let r = collect();
        if init.is_ok() {
            CoUninitialize();
        }
        if r.is_err() {
            out.clear(); // unverifiable means refused
        }
    }
    out
}

// ---------------------------------------------------------------- files

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}
/// windows-rs reports HRESULTs; `io::Error` needs the plain Win32 code to classify them.
fn io_err(e: windows::core::Error) -> io::Error {
    let h = e.code().0 as u32;
    io::Error::from_raw_os_error(if h >> 16 == 0x8007 {
        (h & 0xFFFF) as i32
    } else {
        h as i32
    })
}
fn handle(f: &File) -> HANDLE {
    HANDLE(f.as_raw_handle())
}

pub fn downloads_dir() -> Option<PathBuf> {
    // SAFETY: the returned string is a valid NUL-terminated buffer owned by us and freed once.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok()?;
        let path = PathBuf::from(std::ffi::OsString::from_wide(p.as_wide()));
        CoTaskMemFree(Some(p.0.cast()));
        Some(path)
    }
}

/// Identity of an open file: volume serial number and file index.
pub fn file_id(f: &File) -> io::Result<(u32, u64)> {
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the handle is open for the lifetime of `f` and `i` is a live output buffer.
    unsafe { GetFileInformationByHandle(handle(f), &mut i)? };
    Ok((
        i.dwVolumeSerialNumber,
        u64::from(i.nFileIndexHigh) << 32 | u64::from(i.nFileIndexLow),
    ))
}

/// Path of an open handle after resolving links, substituted drives and junctions.
pub fn final_path(f: &File) -> io::Result<PathBuf> {
    let mut buf = vec![0u16; 32768];
    // SAFETY: the handle is open and the buffer length is passed by the binding.
    let n = unsafe {
        GetFinalPathNameByHandleW(handle(f), &mut buf, GETFINALPATHNAMEBYHANDLE_FLAGS(0))
    } as usize;
    if n == 0 || n >= buf.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(PathBuf::from(std::ffi::OsString::from_wide(&buf[..n])))
}

/// `\\?\C:\...` on a fixed, removable or RAM disk. Everything else (UNC, mapped, optical) is `None`.
pub fn local_root(final_path: &Path) -> Option<String> {
    let s = final_path.to_str()?.strip_prefix(r"\\?\")?;
    let b = s.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || &b[1..3] != b":\\" {
        return None;
    }
    let root = s[..3].to_string();
    // SAFETY: a valid NUL-terminated string that lives for the call.
    let kind = unsafe { GetDriveTypeW(PCWSTR(wide(Path::new(&root)).as_ptr())) };
    matches!(kind, 2 | 3 | 6).then_some(root)
}

pub fn free_space(dir: &Path) -> io::Result<u64> {
    let mut free = 0;
    // SAFETY: valid NUL-terminated string and a live output integer.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide(dir).as_ptr()), Some(&mut free), None, None)? };
    Ok(free)
}

pub fn filesystem(root: &str) -> io::Result<String> {
    let mut name = [0u16; 64];
    // SAFETY: valid NUL-terminated string and a live output buffer whose length the binding passes.
    unsafe {
        GetVolumeInformationW(
            PCWSTR(wide(Path::new(root)).as_ptr()),
            None,
            None,
            None,
            None,
            Some(&mut name),
        )?
    };
    let n = name.iter().position(|c| *c == 0).unwrap_or(0);
    Ok(String::from_utf16_lossy(&name[..n]))
}

/// While set, Windows removes the file when its last handle closes, including after a crash.
pub fn set_delete_on_close(f: &File, on: bool) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: on };
    // SAFETY: the structure matches the information class and its exact size is passed.
    unsafe {
        SetFileInformationByHandle(
            handle(f),
            FileDispositionInfo,
            (&raw const info).cast(),
            size_of_val(&info) as u32,
        )?;
    }
    Ok(())
}

/// Renames through the open handle and fails with `AlreadyExists` instead of replacing anything.
pub fn rename_no_replace(f: &File, to: &Path) -> io::Result<()> {
    let name: Vec<u16> = to.as_os_str().encode_wide().collect();
    let head = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let bytes = head + (name.len() + 1) * 2;
    let mut buf = vec![0u64; bytes.div_ceil(8)];
    let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: `buf` is zeroed, 8-aligned and large enough for the header plus the name and its NUL.
    // Zero means ReplaceIfExists = false and no root directory.
    unsafe {
        (*info).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            (&raw mut (*info).FileName).cast::<u16>(),
            name.len(),
        );
        SetFileInformationByHandle(handle(f), FileRenameInfo, info.cast(), bytes as u32)
            .map_err(io_err)?;
    }
    Ok(())
}

/// Listens on exactly this address. Exclusive use stops another local program from binding the
/// same port with SO_REUSEADDR and stealing connections.
pub fn listen_exclusive(at: std::net::SocketAddrV4) -> io::Result<std::net::TcpListener> {
    use std::os::windows::io::AsRawSocket;
    use windows::Win32::Networking::WinSock::{
        SO_EXCLUSIVEADDRUSE, SOCKET, SOL_SOCKET, setsockopt,
    };
    let s = tokio::net::TcpSocket::new_v4()?;
    // SAFETY: the socket is open and owned by `s`; the option value is a 4-byte BOOL.
    if unsafe {
        setsockopt(
            SOCKET(s.as_raw_socket() as usize),
            SOL_SOCKET,
            SO_EXCLUSIVEADDRUSE,
            Some(&1u32.to_ne_bytes()),
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    s.bind(at.into())?;
    s.listen(64)?.into_std()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads this machine's own tables only; nothing is sent to the network.
    #[test]
    fn windows_facts_are_readable() {
        let net = WinNet::new();
        let all = net.adapters();
        assert!(
            all.iter().any(|a| a.if_type == 24),
            "the loopback adapter always exists"
        );
        let (ok, refused) = net.bindings();
        assert!(ok.iter().all(|b| b.adapter.hardware && b.ip.is_private()));
        assert!(refused.iter().any(|r| r.1 == crate::lan::Deny::AdapterType));
        for b in ok {
            assert!(net.still_valid(&b));
            // A public address always leaves through the gateway (or has no route).
            let r = net.route(b.ip, Ipv4Addr::new(192, 0, 2, 1));
            assert!(r.is_none_or(|r| !r.on_link));
        }
    }
}
