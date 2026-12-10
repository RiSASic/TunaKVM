use crate::traits::{LocalIo, LocalListener};
use anyhow::Result;
use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use windows::{
    core::*,
    Win32::{
        Foundation::*,
        Security::{Authorization::*, *},
        System::Threading::*,
    },
};
pub const PIPE: &str = r"\\.\pipe\tunakvm-daemon";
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
fn create(name: &str, first: bool) -> Result<NamedPipeServer> {
    unsafe {
        let sddl: Vec<u16> = format!("D:P(A;;GA;;;{})", current_sid()?)
            .encode_utf16()
            .chain(Some(0))
            .collect();
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )?;
        let mut attributes = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: BOOL(0),
        };
        let result = ServerOptions::new()
            .first_pipe_instance(first)
            .reject_remote_clients(true)
            .in_buffer_size(262144)
            .out_buffer_size(262144)
            .create_with_security_attributes_raw(
                name,
                (&mut attributes as *mut SECURITY_ATTRIBUTES).cast(),
            );
        LocalFree(Some(HLOCAL(descriptor.0)));
        Ok(result?)
    }
}
pub struct PipeListener {
    pending: Option<NamedPipeServer>,
    name: String,
}
impl PipeListener {
    pub fn new() -> Result<Self> {
        Self::named(PIPE)
    }
    pub fn named(name: &str) -> Result<Self> {
        Ok(Self {
            pending: Some(create(name, true)?),
            name: name.into(),
        })
    }
}
impl LocalListener for PipeListener {
    fn accept(
        &mut self,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Box<dyn LocalIo>>> + Send + '_>>
    {
        Box::pin(async move {
            let pending = self.pending.as_mut().expect("pending pipe invariant");
            pending.connect().await?;
            let next = create(&self.name, false)?;
            let current = self.pending.replace(next).unwrap();
            Ok(Box::new(current) as Box<dyn LocalIo>)
        })
    }
}
pub async fn client() -> Result<NamedPipeClient> {
    let until = tokio::time::Instant::now() + std::time::Duration::from_secs(2);
    loop {
        match ClientOptions::new().open(PIPE) {
            Ok(p) => return Ok(p),
            Err(e) if e.raw_os_error() == Some(231) && tokio::time::Instant::now() < until => {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await
            }
            Err(e) => return Err(e.into()),
        }
    }
}
