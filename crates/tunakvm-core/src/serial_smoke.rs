use super::*;
use std::io::{Read, Write};
use std::os::fd::FromRawFd;
#[tokio::test]
async fn two_peers_serial_roundtrip_and_revoke() -> Result<()> {
    let (a, ak) = generate_identity()?;
    let (b, bk) = generate_identity()?;
    let fa = fingerprint(&a);
    let fb = fingerprint(&b);
    let bind = "127.0.0.1:0".parse()?;
    let ea = endpoint(bind, &a, &ak, &[b.clone()])?;
    let eb = endpoint(bind, &b, &bk, &[a.clone()])?;
    let dx = Arc::new(DummyDesktop::default());
    let x = App::new(
        fa.clone(),
        dx.clone(),
        make_config(ea.local_addr()?, eb.local_addr()?, fb.clone()),
        true,
        watch::channel(false).0,
    );
    let y = App::new(
        fb.clone(),
        Arc::new(DummyDesktop::default()),
        make_config(eb.local_addr()?, ea.local_addr()?, fa.clone()),
        true,
        watch::channel(false).0,
    );
    x.attach_endpoint_identity(ea.clone(), a, ak);
    y.attach_endpoint_identity(eb.clone(), b, bk);
    tokio::spawn(y.clone().network(eb.clone()));
    let conn = crate::endpoints::dial_pinned(&ea, eb.local_addr()?, &fb).await?;
    tokio::spawn(x.clone().connection(conn, true));
    wait_until(|| x.is_peer_connected(&fb) && y.is_peer_connected(&fa)).await?;
    let (mut m, mut s) = (-1, -1);
    let (mut master, _slave) = unsafe {
        anyhow::ensure!(
            libc::openpty(
                &mut m,
                &mut s,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null()
            ) == 0,
            "pty"
        );
        anyhow::ensure!(
            libc::fcntl(m, libc::F_SETFL, libc::O_NONBLOCK) == 0,
            "fcntl"
        );
        (std::fs::File::from_raw_fd(m), std::fs::File::from_raw_fd(s))
    };
    let path = std::fs::read_link(format!("/proc/self/fd/{s}"))?
        .display()
        .to_string();
    crate::modules::serial::MOCK.with(|v| v.replace(Some(path.clone())));
    let state = |a: &Arc<App>| a.serial_rpc("usb.serial.status", json!({})).unwrap();
    y.rpc("usb.serial.connect", json!({"peer":fa})).await?;
    wait_until(|| state(&y)["state"] == "failed").await?;
    x.rpc(
        "usb.serial.share",
        json!({"peer":fb,"port":path,"baud":115200}),
    )
    .await?;
    y.rpc("usb.serial.connect", json!({"peer":fa})).await?;
    wait_until(|| state(&y)["state"] == "connected").await?;
    master.write_all(b"hello")?;
    wait_until(|| state(&y)["output"] == "hello").await?;
    y.rpc("usb.serial.write", json!({"peer":fa,"text":"world"}))
        .await?;
    let mut received = vec![];
    wait_until(|| {
        let mut b = [0; 10];
        if let Ok(n) = master.read(&mut b) {
            received.extend_from_slice(&b[..n]);
        }
        received == b"world"
    })
    .await?;
    dx.denied.store(true, Ordering::Release);
    wait_until(|| state(&x)["state"] == "closed" && state(&y)["state"] != "connected").await?;
    assert!(y
        .rpc("usb.serial.write", json!({"peer":fa,"text":"late"}))
        .await
        .is_err());
    x.rpc("usb.serial.stop", json!({})).await?;
    crate::modules::serial::MOCK.with(|v| v.replace(None));
    Ok(())
}
