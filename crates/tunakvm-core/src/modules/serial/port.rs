use anyhow::{ensure, Result};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::unix::{
        fs::{FileTypeExt, OpenOptionsExt},
        io::AsRawFd,
    },
};
use tokio::io::unix::AsyncFd;
#[cfg(all(test, target_os = "linux"))]
thread_local! { pub(crate) static MOCK:std::cell::RefCell<Option<String>>=const{std::cell::RefCell::new(None)}; }
pub(super) fn ports() -> Result<Vec<String>> {
    let mut names = vec![];
    for entry in std::fs::read_dir("/dev")?.flatten() {
        let name = entry.file_name();
        let Some(n) = name.to_str() else { continue };
        let usb = if cfg!(target_os = "macos") {
            n.starts_with("cu.usbserial")
                || n.starts_with("cu.usbmodem")
                || n.starts_with("cu.wchusbserial")
        } else {
            n.starts_with("ttyUSB") || n.starts_with("ttyACM")
        };
        if usb && entry.file_type().is_ok_and(|t| t.is_char_device()) {
            names.push(entry.path().to_string_lossy().into_owned())
        }
    }
    #[cfg(all(test, target_os = "linux"))]
    MOCK.with(|v| names.extend(v.borrow().clone()));
    names.sort();
    Ok(names)
}
pub(super) struct Port {
    io: AsyncFd<File>,
    original: libc::termios,
}
impl Drop for Port {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(self.io.get_ref().as_raw_fd(), libc::TCSANOW, &self.original);
        }
    }
}
pub(super) fn open(path: &str, baud: u64) -> Result<Port> {
    ensure!(
        ports()?.iter().any(|p| p == path),
        "串口未连接或不属于 USB 串口"
    );
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    ensure!(
        file.metadata()?.file_type().is_char_device(),
        "not a serial port"
    );
    configure(file, baud)
}
fn configure(file: File, baud: u64) -> Result<Port> {
    let rate = match baud {
        9600 => libc::B9600,
        19200 => libc::B19200,
        38400 => libc::B38400,
        57600 => libc::B57600,
        115200 => libc::B115200,
        _ => anyhow::bail!("unsupported baud"),
    };
    // SAFETY: File owns this nonblocking descriptor and is never replaced or closed early.
    let io = unsafe { AsyncFd::register(file) }.map_err(|e| e.into_parts().1)?;
    let fd = io.get_ref().as_raw_fd();
    unsafe {
        let mut original = std::mem::zeroed();
        ensure!(libc::tcgetattr(fd, &mut original) == 0, "read termios");
        let mut t = original;
        libc::cfmakeraw(&mut t);
        t.c_cflag &= !(libc::CSTOPB | libc::CRTSCTS);
        t.c_cflag |= libc::CLOCAL | libc::CREAD;
        t.c_cc[libc::VMIN] = 1;
        t.c_cc[libc::VTIME] = 0;
        ensure!(
            libc::cfsetspeed(&mut t, rate) == 0 && libc::tcsetattr(fd, libc::TCSANOW, &t) == 0,
            "apply serial settings"
        );
        Ok(Port { io, original })
    }
}
impl Port {
    async fn read(&self, b: &mut [u8]) -> Result<usize> {
        loop {
            let mut r = self.io.readable().await?;
            if let Ok(n) = r.try_io(|inner| inner.get_ref().read(b)) {
                return Ok(n?);
            }
        }
    }
    async fn write(&self, mut b: &[u8]) -> Result<()> {
        while !b.is_empty() {
            let mut w = self.io.writable().await?;
            if let Ok(n) = w.try_io(|inner| inner.get_ref().write(b)) {
                let n = n?;
                ensure!(n > 0, "serial stalled");
                b = &b[n..]
            }
        }
        Ok(())
    }
}
pub(super) async fn bridge(
    file: Port,
    mut tx: quinn::SendStream,
    mut rx: quinn::RecvStream,
) -> Result<()> {
    tokio::select! {
       result=async{let mut b=[0;4096];loop{let n=file.read(&mut b).await?;if n==0{return Ok(())}tx.write_all(&b[..n]).await?;}}=>result,
       result=async{let mut b=[0;4096];while let Some(n)=rx.read(&mut b).await?{file.write(&b[..n]).await?;}Ok(())}=>result
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn reject_other_paths() {
        assert!(open("/dev/null", 9600).is_err());
    }
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn pty_round_trip() -> Result<()> {
        use std::os::fd::FromRawFd;
        let (mut m, mut s) = (-1, -1);
        let (mut master, slave) = unsafe {
            ensure!(
                libc::openpty(
                    &mut m,
                    &mut s,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null()
                ) == 0,
                "pty"
            );
            (File::from_raw_fd(m), File::from_raw_fd(s))
        };
        let port = configure(slave, 115200)?;
        master.write_all(b"abc")?;
        let mut buf = [0; 3];
        assert_eq!(
            tokio::time::timeout(std::time::Duration::from_secs(1), port.read(&mut buf)).await??,
            3
        );
        assert_eq!(&buf, b"abc");
        port.write(b"xyz").await?;
        master.read_exact(&mut buf)?;
        assert_eq!(&buf, b"xyz");
        Ok(())
    }
}
