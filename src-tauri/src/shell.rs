//! Optional per-user Windows integration: Send To shortcut and autostart. No services, no elevation.

use std::path::PathBuf;
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{
    FOLDERID_SendTo, IShellLinkW, KF_FLAG_DEFAULT, SHGetKnownFolderPath, ShellLink,
};
use windows::core::{HSTRING, Interface, PCWSTR, Result, w};

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const NAME: PCWSTR = w!("PacketLink");

fn exe() -> Option<PathBuf> {
    std::env::current_exe().ok()
}

fn link_path() -> Option<PathBuf> {
    // SAFETY: the returned buffer is NUL-terminated, owned by us and freed once.
    unsafe {
        let p = SHGetKnownFolderPath(&FOLDERID_SendTo, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        Some(PathBuf::from(s?).join("Packet Link.lnk"))
    }
}

fn with_com<T>(f: impl FnOnce() -> Result<T>) -> Result<T> {
    // SAFETY: balanced with CoUninitialize only when this call initialised COM.
    let init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let r = f();
    if init.is_ok() {
        // SAFETY: see above; every interface created in `f` has been dropped.
        unsafe { CoUninitialize() };
    }
    r
}

fn target_of(link: &std::path::Path) -> Option<PathBuf> {
    with_com(|| {
        // SAFETY: standard COM calls on live interfaces; the buffer length is passed by the binding.
        unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            l.cast::<IPersistFile>()?
                .Load(&HSTRING::from(link), STGM_READ)?;
            let mut buf = [0u16; 1024];
            l.GetPath(&mut buf, std::ptr::null_mut(), 0)?;
            let n = buf.iter().position(|c| *c == 0).unwrap_or(0);
            Ok(PathBuf::from(String::from_utf16_lossy(&buf[..n])))
        }
    })
    .ok()
}

/// True only for a shortcut that points to this program.
pub fn send_to_enabled() -> bool {
    link_path()
        .filter(|p| p.is_file())
        .and_then(|p| target_of(&p))
        .is_some_and(|t| Some(t) == exe())
}

pub fn set_send_to(on: bool) -> std::result::Result<(), String> {
    let fail = || "write_failed".to_string();
    let link = link_path().ok_or_else(fail)?;
    if !on {
        // A file of the same name that is not ours stays untouched.
        return if send_to_enabled() {
            std::fs::remove_file(link).map_err(|_| fail())
        } else {
            Ok(())
        };
    }
    let exe = exe().ok_or_else(fail)?;
    if link.exists() && !target_of(&link).is_some_and(|t| t.file_name() == exe.file_name()) {
        return Err(fail());
    }
    with_com(|| {
        // SAFETY: standard COM calls on live interfaces with NUL-terminated strings.
        unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            l.SetPath(&HSTRING::from(exe.as_path()))?;
            l.SetDescription(w!("Packet Link"))?;
            l.cast::<IPersistFile>()?
                .Save(&HSTRING::from(link.as_path()), true)
        }
    })
    .map_err(|_| fail())
}

fn autostart_command() -> Option<Vec<u16>> {
    Some(
        format!("\"{}\" --hidden", exe()?.to_str()?)
            .encode_utf16()
            .chain(Some(0))
            .collect(),
    )
}

pub fn autostart_enabled() -> bool {
    let mut buf = [0u16; 2048];
    let mut size = size_of_val(&buf) as u32;
    // SAFETY: the buffer and its byte size are live and match; the value type is restricted to strings.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN,
            NAME,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    let len = size as usize / 2;
    r == ERROR_SUCCESS && autostart_command().is_some_and(|c| buf.get(..len) == Some(&c[..]))
}

pub fn set_autostart(on: bool) -> std::result::Result<(), String> {
    let r = if on {
        let c = autostart_command().ok_or("write_failed")?;
        // SAFETY: the data is a NUL-terminated UTF-16 string whose exact byte length is given.
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN,
                NAME,
                REG_SZ.0,
                Some(c.as_ptr().cast()),
                (c.len() * 2) as u32,
            )
        }
    } else {
        // SAFETY: constant NUL-terminated names.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN, NAME) }
    };
    if r == ERROR_SUCCESS || (!on && r == ERROR_FILE_NOT_FOUND) {
        Ok(())
    } else {
        Err("write_failed".into())
    }
}
