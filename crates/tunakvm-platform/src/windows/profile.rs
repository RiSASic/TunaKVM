//! The service never loads user-writable settings. Only UI and user worker use this module.
use anyhow::{Context, Result};
use std::path::PathBuf;
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Security::{Authorization::*, *},
        System::Threading::*,
    },
};
struct Token(HANDLE);
impl Drop for Token {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
pub fn current_sid() -> Result<String> {
    unsafe {
        let mut handle = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut handle)?;
        let _token = Token(handle);
        let mut n = 0;
        // TOKEN_USER plus a maximum-size SID fits comfortably in this aligned buffer.
        let mut buf = [0usize; 128];
        GetTokenInformation(
            handle,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            std::mem::size_of_val(&buf) as u32,
            &mut n,
        )?;
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(user.User.Sid, &mut text)?;
        let s = text.to_string();
        LocalFree(Some(HLOCAL(text.0.cast())));
        Ok(s?)
    }
}

pub fn provisioned() -> bool {
    use windows::Win32::System::Registry::*;
    let mut flag = 0u32;
    let mut size = 4;
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\TunaKVM"),
            w!("Provisioned"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut flag as *mut u32).cast()),
            Some(&mut size),
        ) == ERROR_SUCCESS
            && flag == 1
    }
}

pub fn data_dir() -> Result<PathBuf> {
    let root = PathBuf::from(std::env::var_os("ProgramData").context("ProgramData")?)
        .join("TunaKVM/users")
        .join(current_sid()?);
    // Only use profiles provisioned by the administrator after verified migration.
    if provisioned() && root.join("profile.ready").try_exists()? {
        return Ok(root);
    }
    Ok(PathBuf::from(std::env::var_os("APPDATA").context("APPDATA")?).join("TunaKVM"))
}
