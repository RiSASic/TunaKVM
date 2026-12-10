//! Real QUIC transport test host with an explicitly synthetic H264 source.
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{path::PathBuf, time::Duration};
use tunakvm_protocol::{capability::Codec, media::VideoUnit, transport::*};
#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let option = |key: &str| -> Result<&str> {
        let i = args
            .iter()
            .position(|s| s == key)
            .context("missing argument")?;
        Ok(args.get(i + 1).context("missing value")?)
    };
    let seconds: u64 = option("--auto-exit-secs")?.parse()?;
    anyhow::ensure!(
        (1..=60).contains(&seconds),
        "test host requires <=60 seconds"
    );
    let root = PathBuf::from(option("--fixtures")?);
    std::fs::create_dir_all(&root)?;
    for role in ["host", "sink"] {
        let dir = root.join(role);
        std::fs::create_dir_all(&dir)?;
        if !dir.join("device.der").exists() {
            let (c, k) = generate_identity()?;
            std::fs::write(dir.join("private.der"), k)?;
            std::fs::write(dir.join("device.der"), c)?;
        }
    }
    let cert = std::fs::read(root.join("host/device.der"))?;
    let key = std::fs::read(root.join("host/private.der"))?;
    let trusted = std::fs::read(root.join("sink/device.der"))?;
    let endpoint = endpoint("0.0.0.0:24876".parse()?, &cert, &key, &[trusted])?;
    let media = std::fs::read(root.join("synthetic.h264"))?;
    // ffmpeg's access-unit delimiters mark real independently timestamped units.
    let mut starts = Vec::new();
    for i in 0..media.len().saturating_sub(5) {
        if media[i..i + 5] == [0, 0, 0, 1, 9] {
            starts.push(i);
        }
    }
    anyhow::ensure!(
        starts.len() > 1,
        "synthetic fixture must contain AUD-delimited frames"
    );
    starts.push(media.len());
    println!(
        "{}",
        json!({"event":"listening","source":"synthetic_test_pattern","address":"0.0.0.0:24876","access_units":starts.len()-1})
    );
    let serve = async {
        let connection = endpoint.accept().await.context("endpoint closed")?.await?;
        let (mut writer, mut reader) = connection.accept_bi().await?;
        let hello: Value = read_frame(&mut reader).await?;
        anyhow::ensure!(hello["version"] == 2, "invalid hello");
        write_frame(&mut writer,&json!({"type":"hello","version":2,"node_id":fingerprint(&cert),"topology":[],"capabilities":{"platform":"linux","roles":["host"],"features":{"virtual_display":false,"hardware_encode":false,"hardware_decode":false,"touch":false,"stylus":false,"audio_capture":false,"usb_ip":false},"codecs":["h264"],"max_displays":1}})).await?;
        println!(
            "{}",
            json!({"event":"authenticated","peer":peer_fingerprint(&connection)?})
        );
        let video = async {
            let mut stream = connection.open_uni().await?;
            write_frame(
                &mut stream,
                &json!({"channel":"video/2","display_id":"synthetic","generation":1}),
            )
            .await?;
            let mut frame = 0u64;
            let mut timer = tokio::time::interval(Duration::from_millis(33));
            loop {
                timer.tick().await;
                let index = frame as usize % (starts.len() - 1);
                let data = &media[starts[index]..starts[index + 1]];
                let unit = VideoUnit {
                    display_id: "synthetic".into(),
                    generation: 1,
                    codec: Codec::H264,
                    pts_us: frame * 33333,
                    config: false,
                    keyframe: index == 0,
                    bytes: data.len() as u32,
                };
                unit.validate()?;
                write_frame(&mut stream, &unit).await?;
                tokio::io::AsyncWriteExt::write_all(&mut stream, data).await?;
                frame += 1;
            }
            #[allow(unreachable_code)]
            Ok::<(), anyhow::Error>(())
        };
        let control = async {
            let mut tick = tokio::time::interval(Duration::from_millis(250));
            let mut seq = 0;
            loop {
                tokio::select! {_=tick.tick()=>{write_frame(&mut writer,&json!({"type":"heartbeat","seq":seq})).await?;seq+=1;},v=read_frame::<_,Value>(&mut reader)=>{let v=v?;if v["type"]!="heartbeat"{println!("{}",v);}}}
            }
            #[allow(unreachable_code)]
            Ok::<(), anyhow::Error>(())
        };
        tokio::select! {r=video=>r,r=control=>r}
    };
    let result = tokio::time::timeout(Duration::from_secs(seconds), serve).await;
    endpoint.close(0u32.into(), b"bounded synthetic host exit");
    match result {
        Ok(r) => r,
        Err(_) => Ok(()),
    }
}
