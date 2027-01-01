import json
import os
import signal
import socket
import subprocess
import sys
import threading
import time

REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..', '..'))
WORK_DIR = os.environ.get('E2E_WORK_DIR') or os.path.join(REPO, 'target', 'e2e-device')
DESKTOP_DIR = os.path.join(WORK_DIR, 'desktop')
STATE_FILE = os.path.join(WORK_DIR, 'peer_state.json')

os.makedirs(WORK_DIR, exist_ok=True)
for p in (STATE_FILE,):
    if os.path.exists(p):
        os.remove(p)

peer = subprocess.Popen(
    [
        f'{REPO}/target/debug/examples/sync_peer',
        '--port', '47393',
        '--disc', '47392',
        '--name', '电脑推送节点',
        '--id', 'sync-peer-push-e2e',
        '--state', STATE_FILE,
    ],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    stderr=open(WORK_DIR + '/peer_err.log', 'w'),
    text=True,
    bufsize=1,
)

lock = threading.Lock()
events = []
peer_done = False

def read_stdout():
    global peer_done
    for line in peer.stdout:
        line = line.strip()
        if not line:
            continue
        try:
            ev = json.loads(line)
        except Exception:
            continue
        with lock:
            events.append(ev)
    with lock:
        peer_done = True

threading.Thread(target=read_stdout, daemon=True).start()

srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
srv.bind(('0.0.0.0', 47395))
srv.listen(8)
srv.settimeout(1.0)

running = True

def cleanup(*args):
    global running
    running = False

signal.signal(signal.SIGTERM, cleanup)
signal.signal(signal.SIGINT, cleanup)

send_cursor = 0

def handle_client(conn):
    global send_cursor
    conn.settimeout(40)
    ip = conn.getpeername()[0]
    f = conn.makefile('r', encoding='utf-8', newline='\n')
    out = conn.makefile('w', encoding='utf-8', newline='\n')
    try:
        for line in f:
            line = line.strip()
            if not line:
                continue
            parts = line.split(' ')
            cmd = parts[0]
            if cmd == 'PING':
                out.write('OK\n')
                out.flush()
            elif cmd == 'SEND' and len(parts) == 4:
                _, port_s, name_hex, bytes_hex = parts
                with lock:
                    start_idx = len(events)
                peer.stdin.write(f'send {ip} {port_s} {name_hex} {bytes_hex}\n')
                peer.stdin.flush()
                deadline = time.time() + 20
                result_ev = None
                while time.time() < deadline:
                    with lock:
                        for ev in events[start_idx:]:
                            if ev.get('event') == 'send_result':
                                result_ev = ev
                                start_idx = events.index(ev) + 1
                                break
                    if result_ev is not None:
                        break
                    time.sleep(0.05)
                if result_ev and result_ev.get('ok'):
                    out.write('OK\n')
                else:
                    err = (result_ev or {}).get('error') or 'timeout'
                    out.write(f'ERR {err}\n')
                out.flush()
            elif cmd == 'CHECK_DESKTOP' and len(parts) == 3:
                _, name_hex, bytes_hex = parts
                name = bytes.fromhex(name_hex).decode('utf-8')
                expected = bytes.fromhex(bytes_hex)
                path = os.path.join(DESKTOP_DIR, f'{name}.safe')
                deadline = time.time() + 8
                ok = False
                while time.time() < deadline:
                    if os.path.exists(path):
                        with open(path, 'rb') as fp:
                            if fp.read() == expected:
                                ok = True
                                break
                    time.sleep(0.2)
                out.write('OK\n' if ok else 'MISMATCH\n')
                out.flush()
            elif cmd == 'QUIT':
                out.write('BYE\n')
                out.flush()
                return
    except Exception as e:
        print('client err', e, file=sys.stderr, flush=True)
    finally:
        try:
            conn.close()
        except Exception:
            pass

while running:
    try:
        conn, _ = srv.accept()
    except socket.timeout:
        if peer.poll() is not None:
            print('sync_peer exited unexpectedly', file=sys.stderr, flush=True)
            break
        continue
    threading.Thread(target=handle_client, args=(conn,), daemon=True).start()

srv.close()
try:
    peer.stdin.write('quit\n')
    peer.stdin.flush()
except Exception:
    pass
try:
    peer.wait(timeout=3)
except Exception:
    peer.kill()
print('COORDINATOR_EXITED', flush=True)
