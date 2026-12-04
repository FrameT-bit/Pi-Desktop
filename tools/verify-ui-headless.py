#!/usr/bin/env python3
"""Run native checks on a private compositor, never on the operator's desktop."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent.parent


def main():
    x11 = "--x11" in sys.argv[1:]
    arguments = [arg for arg in sys.argv[1:] if arg != "--x11"]
    for program in (("Xvfb", "xdotool", "dbus-run-session") if x11 else ("mutter", "dbus-run-session")):
        if not shutil.which(program):
            raise SystemExit(f"Headless checks require {program}; no visible-desktop fallback is allowed.")
    logs = ROOT / ".tools"
    logs.mkdir(exist_ok=True)
    log_path = logs / ("qa-headless-x11.log" if x11 else "qa-headless.log")
    base = "/tmp/opencode" if Path("/tmp/opencode").is_dir() else None
    with tempfile.TemporaryDirectory(prefix="pi-headless-", dir=base) as runtime:
        # No activation directories: portal/GVfs daemons otherwise create FUSE
        # mounts in the throwaway runtime and can outlive the test client.
        bus_config = Path(runtime) / "session.conf"
        bus_config.write_text(f"""<busconfig>
<type>session</type>
<listen>unix:tmpdir={runtime}</listen>
<auth>EXTERNAL</auth>
<policy context="default">
<allow own="*"/>
<allow send_destination="*"/>
<allow receive_sender="*"/>
</policy>
</busconfig>
""")
        env = dict(os.environ, XDG_RUNTIME_DIR=runtime, PI_DESKTOP_QA_ISOLATED="1",
                   GDK_BACKEND="wayland", LIBGL_ALWAYS_SOFTWARE="1",
                   GALLIUM_DRIVER="llvmpipe", GIO_USE_VFS="local",
                   GSETTINGS_BACKEND="memory", GTK_USE_PORTAL="0", GTK_A11Y="none",
                   GTK_IM_MODULE="simple")
        for key in ("DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS", "WAYLAND_SOCKET"):
            env.pop(key, None)
        with log_path.open("w") as log:
            display = None
            try:
                command = ["dbus-run-session", "--config-file", str(bus_config), "--"]
                if x11:
                    display = subprocess.Popen(["Xvfb", "-displayfd", "1", "-screen", "0",
                        "1920x1080x24", "-nolisten", "tcp"], stdout=subprocess.PIPE, stderr=log, text=True)
                    number = display.stdout.readline().strip()
                    if not number.isdigit():
                        raise SystemExit("Private Xvfb did not start; no desktop fallback.")
                    env.update(DISPLAY=f":{number}", GDK_BACKEND="x11")
                else:
                    command += ["mutter", "--wayland", "--headless", "--no-x11",
                        "--virtual-monitor=1920x1080", "--wayland-display=pi-qa", "--"]
                command += [sys.executable, str(ROOT / "tools/verify-ui.py"), *arguments]
                result = subprocess.run(command, cwd=ROOT, env=env, stderr=log)
            finally:
                if display is not None:
                    display.terminate()
                    try:
                        display.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        display.kill()
                        display.wait()
        if result.returncode:
            print(f"Headless checks failed; diagnostics: {log_path}", file=sys.stderr)
        return result.returncode


if __name__ == "__main__":
    raise SystemExit(main())
