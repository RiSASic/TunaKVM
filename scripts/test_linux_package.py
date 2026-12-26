"""Exercise the actual Debian desktop build in a disposable X11 session."""
import json, os, pathlib, signal, subprocess, tempfile, time

root = pathlib.Path(__file__).resolve().parents[1]
deb = root / "artifacts/usb-rc/linux/TunaKVM-Linux-amd64.deb"
with tempfile.TemporaryDirectory(prefix="tunakvm-x11-") as scratch:
    base = pathlib.Path(scratch)
    subprocess.run(["dpkg-deb", "-x", deb, base], check=True)
    base.chmod(0o700)  # dpkg-deb restores the archive root permissions
    install = base / "usr/lib/tunakvm"
    env = {**os.environ, "HOME":scratch, "TMPDIR":scratch, "XDG_RUNTIME_DIR":scratch,
           "XDG_CONFIG_HOME":scratch+"/.config","XDG_CACHE_HOME":scratch+"/.cache",
           "XDG_DATA_HOME":scratch+"/.local/share", "XDG_SESSION_TYPE":"x11",
           "GIO_USE_VFS":"local", "NO_AT_BRIDGE":"1", "GDK_BACKEND":"x11", "TUNAKVM_SOCKET":scratch+"/daemon.sock"}
    env.pop("WAYLAND_DISPLAY",None)
    x = subprocess.Popen(["Xvfb","-displayfd","1","-screen","0","1366x768x24","-nolisten","tcp"],
                         env=env,stdout=subprocess.PIPE,text=True)
    ui = None
    try:
        number=x.stdout.readline().strip()
        assert number.isdigit()
        env["DISPLAY"]=":"+number
        cfg=base/".config/TunaKVM/config.toml"
        cfg.parent.mkdir(parents=True)
        cfg.write_text((install/"default_node.toml").read_text().replace("0.0.0.0:24872","127.0.0.1:35272"))
        ui=subprocess.Popen(["dbus-run-session","--",base/"usr/bin/tunakvm"],env=env,start_new_session=True)
        def call(method):
            result=subprocess.run([base/"usr/bin/tunakvm-cli","rpc",method],env=env,timeout=8,check=True,capture_output=True,text=True)
            return json.loads(result.stdout)["result"]
        for _ in range(360):
            if ui.poll() is not None: raise RuntimeError(f"GUI exit {ui.returncode}")
            if pathlib.Path(env["TUNAKVM_SOCKET"]).exists():break
            time.sleep(.25)
        else: raise RuntimeError("missing daemon socket")
        for method in ["status","permissions.get","topology","display.enumerate","capabilities.get","usb.list","usb.serial.ports","usb.serial.status","clipboard.status"]:
            result=call(method)
            if method=="display.enumerate": assert "60000" in str(result), result
            if method=="usb.list": assert result["environment"]["usb_ip"] is False
            print(method, str(result)[:150] if method in ("permissions.get","usb.serial.ports","usb.serial.status") else "OK",flush=True)
        time.sleep(3)
        windows = subprocess.check_output(["xwininfo","-root","-tree"],env=env,text=True)
        print([s.strip()[:120] for s in windows.splitlines() if "tunakvm" in s.lower()][:8])
        assert "tunakvm" in windows.lower() and ui.poll() is None
        call("daemon.shutdown")
        for _ in range(40):
            if not pathlib.Path(env["TUNAKVM_SOCKET"]).exists():break
            time.sleep(.1)
        assert not pathlib.Path(env["TUNAKVM_SOCKET"]).exists()
        print("Linux desktop smoke passed")
    finally:
        if ui:
            try:os.killpg(ui.pid,signal.SIGTERM)
            except ProcessLookupError:pass
            ui.wait(timeout=8)
        x.terminate()
        x.wait(timeout=8)
