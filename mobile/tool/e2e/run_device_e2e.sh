#!/usr/bin/env bash
# Cross-machine E2E on a real Android device (connected over USB/Wi-Fi adb) with the
# real desktop GPUI binary and a Rust push node on the same LAN.
# Usage: PC_LAN_IP=192.168.0.107 ADB_SERIAL=<serial> bash mobile/tool/e2e/run_device_e2e.sh
set -uo pipefail

REPO=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)
PC_LAN_IP=${PC_LAN_IP:-192.168.0.107}
ADB_SERIAL=${ADB_SERIAL:?Set ADB_SERIAL to the target adb device serial}
WORK_DIR="$REPO/target/e2e-device"
DESKTOP_DIR="$WORK_DIR/desktop"

cleanup() {
  kill "$WATCH_PID" 2>/dev/null || true
  kill "$DESKTOP_PID" 2>/dev/null || true
  kill -TERM "$COORD_PID" 2>/dev/null || true
  sleep 1
  kill -9 "$DESKTOP_PID" "$COORD_PID" 2>/dev/null || true
  pkill -x sync_peer 2>/dev/null || true
  rm -rf "$WORK_DIR"
}
trap cleanup EXIT INT TERM

pkill -x sync_peer 2>/dev/null || true
rm -rf "$WORK_DIR"
mkdir -p "$DESKTOP_DIR"

(cd "$REPO" && cargo build --bin safe-writing-rs && cargo build -p safe-writing-core --example sync_peer) || exit 1

cat > "$DESKTOP_DIR/sync_settings.json" <<JSON
{"port":47391,"name":"桌面GPUI实机","device_id":"desktop-gpui-e2e-fixed"}
JSON

export E2E_WORK_DIR="$WORK_DIR"
LOG="$WORK_DIR/flutter.log"
mkdir -p "$WORK_DIR"
touch "$LOG"

"$REPO/target/debug/safe-writing-rs" --data-dir "$DESKTOP_DIR" > "$WORK_DIR/desktop.log" 2>&1 &
DESKTOP_PID=$!
python3 "$REPO/mobile/tool/e2e/coordinator.py" > "$WORK_DIR/coord.log" 2>&1 &
COORD_PID=$!

(
  step1_done=0
  step2_done=0
  for _ in $(seq 1 600); do
    if [ "$step1_done" -eq 0 ] && grep -q "E2E_STEP1_READY" "$LOG" 2>/dev/null; then
      matched=0
      for _ in $(seq 1 30); do
        adb -s "$ADB_SERIAL" shell uiautomator dump /sdcard/e2e_ui.xml >/dev/null 2>&1
        if adb -s "$ADB_SERIAL" shell cat /sdcard/e2e_ui.xml 2>/dev/null | grep -q "指纹验证"; then matched=1; break; fi
        sleep 0.4
      done
      echo "step1_text_matched=$matched" >> "$WORK_DIR/biometric.txt"
      adb -s "$ADB_SERIAL" shell input keyevent 4
      adb -s "$ADB_SERIAL" shell rm -f /sdcard/e2e_ui.xml >/dev/null 2>&1
      step1_done=1
    fi
    if [ "$step2_done" -eq 0 ] && grep -q "E2E_STEP2_READY" "$LOG" 2>/dev/null; then
      matched=0
      for _ in $(seq 1 30); do
        adb -s "$ADB_SERIAL" shell uiautomator dump /sdcard/e2e_ui.xml >/dev/null 2>&1
        if adb -s "$ADB_SERIAL" shell cat /sdcard/e2e_ui.xml 2>/dev/null | grep -q "第 2 步 / 共 2 步"; then matched=1; break; fi
        sleep 0.4
      done
      echo "step2_text_matched=$matched" >> "$WORK_DIR/biometric.txt"
      adb -s "$ADB_SERIAL" shell input keyevent 4
      adb -s "$ADB_SERIAL" shell rm -f /sdcard/e2e_ui.xml >/dev/null 2>&1
      step2_done=1
    fi
    sleep 0.5
  done
) &
WATCH_PID=$!

sleep 3
(cd "$REPO/mobile" && timeout 420s flutter test integration_test/device_full_e2e_test.dart -d "$ADB_SERIAL" --dart-define=PC_LAN_IP="$PC_LAN_IP") 2>&1 | tee "$LOG"
RC=${PIPESTATUS[0]}
cat "$WORK_DIR/biometric.txt" 2>/dev/null || true
exit "$RC"
