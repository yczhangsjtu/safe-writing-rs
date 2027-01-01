#!/usr/bin/env python3
"""Hardware power-key (KEYCODE_SLEEP) screen-off auto-lock E2E on a connected Android phone.
Requires phone screen unlocked and foreground. Restore screen_off_timeout afterwards."""
import os
import socket
import subprocess
import threading
import sys
import time

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..', '..'))
SERIAL = os.environ.get('ADB_SERIAL', 'CUY0219606023407')
PC_LAN_IP = os.environ.get('PC_LAN_IP', '192.168.0.107')
WORK_DIR = os.path.join(REPO, 'target', 'e2e-screenoff')
os.makedirs(WORK_DIR, exist_ok=True)

orig_timeout = subprocess.check_output(
    ['adb', '-s', SERIAL, 'shell', 'settings', 'get', 'system', 'screen_off_timeout'],
    text=True,
).strip()

srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
srv.bind(('0.0.0.0', 47396))
srv.listen(2)
srv.settimeout(90)

err = []


def adb(*args):
    return subprocess.run(['adb', '-s', SERIAL, *args], capture_output=True, text=True, timeout=15)


def server_loop():
    try:
        conn, _ = srv.accept()
        line = conn.makefile('r').readline().strip()
        if line == 'WAKE_ME':
            adb('shell', 'input', 'keyevent', '224')
            time.sleep(2.0)
            conn.sendall(b'GO\n')
            time.sleep(0.5)
            adb('shell', 'input', 'keyevent', '223')
            time.sleep(8)
            adb('shell', 'input', 'keyevent', '224')
        conn.close()
    except Exception as e:
        err.append(str(e))


try:
    subprocess.run(['adb', '-s', SERIAL, 'shell', 'settings', 'put', 'system', 'screen_off_timeout', '180000'], check=True)
    adb('shell', 'am', 'start', '-n', 'com.example.safe_writing_mobile/.MainActivity')
    time.sleep(1.5)
    t = threading.Thread(target=server_loop, daemon=True)
    t.start()
    proc = subprocess.run(
        [
            'flutter', 'test', 'integration_test/device_screen_off_test.dart',
            '-d', SERIAL, '--dart-define=PC_LAN_IP=' + PC_LAN_IP,
        ],
        cwd=os.path.join(REPO, 'mobile'),
        capture_output=True,
        text=True,
        timeout=90,
    )
    print(proc.stdout[-3000:] + proc.stderr[-1500:])
    t.join(timeout=12)
    sys.exit(proc.returncode if proc.returncode == 0 and not err else 1)
finally:
    srv.close()
    subprocess.run(['adb', '-s', SERIAL, 'shell', 'settings', 'put', 'system', 'screen_off_timeout', orig_timeout])
    import shutil
    shutil.rmtree(WORK_DIR, ignore_errors=True)
