#!/usr/bin/env bash
# Runs tests/ui/ios/*.uitest in target/ios/simulator/Ductus.app (built with TEST_HOOKS=1) on an iPad
# simulator; screenshots and logs go to target/ui-shots/ios.
set -euo pipefail

cd "$(dirname "$0")/../.."
app=app.ductus.Ductus
bundle=target/ios/simulator/Ductus.app
reports=$HOME/Library/Logs/DiagnosticReports
out=$PWD/target/ui-shots/ios
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
rm -rf "$out"
mkdir -p "$out" "$reports"
device=$(xcrun simctl list devices available | grep -E 'iPad (Pro|Air)' | head -1 | grep -oE '[0-9A-F-]{36}')
failed=0

# Runs one script; the app has to end by itself, with status 0 and without a crash.
run() { # NAME VARIABLE=VALUE...
  local name=$1 log=$out/$1.log status=0 problem='' process
  shift
  sed "s|@ROOT@|$PWD|" "tests/ui/ios/$name.uitest" > "$work/$name.uitest"
  touch "$work/started"
  env "${@/#/SIMCTL_CHILD_}" SIMCTL_CHILD_DUCTUS_UI_SCRIPT="$work/$name.uitest" \
    SIMCTL_CHILD_DUCTUS_UI_SHOTS="$out/$name" SIMCTL_CHILD_QT_LOGGING_TO_CONSOLE=1 \
    xcrun simctl launch --console-pty --terminate-running-process "$device" "$app" > "$log" 2>&1 &
  process=$!
  for _ in $(seq "${TIMEOUT:-600}"); do
    kill -0 "$process" 2> /dev/null || break
    sleep 1
  done
  if kill -0 "$process" 2> /dev/null; then
    problem='still running'
    xcrun simctl io "$device" screenshot "$out/$name-stuck.png" || true
    xcrun simctl terminate "$device" "$app" || true
    kill "$process" 2> /dev/null || true
  fi
  wait "$process" || status=$?
  [ -n "$problem" ] || [ "$status" = 0 ] || problem="exit status $status"
  # uitest.cpp writes it: the console can lose the last lines.
  [ "$(cat "$out/$name/status" 2> /dev/null)" = 0 ] || problem=${problem:-the script did not finish}
  # The system writes these a moment after a crash.
  sleep "${REPORT_WAIT:-5}"
  if find "$reports" -name 'Ductus*' -newer "$work/started" -exec cp {} "$out/" \; -print | grep -q .; then
    problem="crashed${problem:+, $problem}"
  fi
  cat "$log"
  if [ -z "$problem" ]; then
    echo "PASS $name"
  else
    echo "FAIL $name ($problem)"
    failed=1
  fi
}

sandboxed() { # NAME
  local box=$work/$1
  mkdir -p "$box"
  run "$1" DUCTUS_LIBRARY="$box/Notes" DUCTUS_CONFIG_DIR="$box/config" \
    DUCTUS_DATA_DIR="$box/data" DUCTUS_CACHE_DIR="$box/cache"
}

container() {
  xcrun simctl get_app_container "$device" "$app" data
}

xcrun simctl boot "$device" || true
xcrun simctl bootstatus "$device" -b > /dev/null
xcrun simctl uninstall "$device" "$app" || true
xcrun simctl install "$device" "$bundle"
sandboxed start
sandboxed handwriting

# An update gives the app's folder another path; notes and their versions stay.
run before-update LANG=C
before=$(container)
xcrun simctl install "$device" "$bundle"
after=$(container)
echo "The app's folder was $before and is $after"
if [ "$before" = "$after" ]; then
  echo "FAIL the update did not move the app's folder, so nothing was tested"
  failed=1
fi
run after-update LANG=C
exit "$failed"
