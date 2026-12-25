"""Check literal call names across the desktop IPC and Android JNI boundaries."""
from pathlib import Path
import re
import sys
root = Path(__file__).resolve().parents[1]
desktop = root / "apps/desktop-ui"
android = root / "platforms/android/native-bridge/app/src/main/java/org/tunakvm/bridge"
core = root / "crates/tunakvm-core/src"
ffi = root / "crates/tunakvm-android-ffi/src/android.rs"
frontend = "\n".join(p.read_text() for p in (desktop / "src").rglob("*.ts*"))
handler = (desktop / "src-tauri/src/lib.rs").read_text().split("generate_handler![", 1)[1].split("]", 1)[0]
ipc = (core / "ipc.rs").read_text().split("let known =", 1)[1].split("app.test_rpc", 1)[0]
def names(pat, text):
    return set(re.findall(pat, text))
def calls(name):
    return names(r"\b"+name+r"(?:<[^;()]*?>)?\(\s*['\"]([\w.-]+)['\"]", frontend)
failed = False
def compare(label, calls, exports):
    global failed
    if not calls:
        raise ValueError("No callsites for " + label)
    missing = calls-exports
    failed |= bool(missing)
    print(f"{label}: {len(calls)} literal names, missing {sorted(missing)}")
compare("Tauri",calls("invoke"),names(r"\b\w+\b",handler))
compare("IPC",calls("rpc"),names(r'"([\w.-]+)"',ipc))
kotlin = (android / "NativeBridge.kt").read_text()
compare("JNI", names(r"external fun (\w+)",kotlin), names(r"Java_org_tunakvm_bridge_NativeBridge_(\w+)",ffi.read_text()))
sys.exit(int(failed))
