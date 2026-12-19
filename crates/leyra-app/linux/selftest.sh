#!/bin/sh
# Inside the leyra-linux container: builds the app, runs its self-test on a virtual X display
# (Xvfb; nothing reaches the host's screen, pointer or clipboard) and writes to /out:
# selftest.json, stdout.txt, stderr.txt, a PNG per point the test marks, memory.txt.
#   selftest.sh [--release]
set -u
PROFILE=debug
FLAG=
if [ "${1:-}" = "--release" ]; then PROFILE=release; FLAG=--release; fi
cargo build $FLAG -p leyra-app --message-format short >/tmp/build.txt 2>&1
BUILT=$?
grep -E 'error|warning|Finished' /tmp/build.txt
[ $BUILT -eq 0 ] || exit 1
BIN=/target/$PROFILE/leyra

# Without the Composite extension: with it, Xvfb redirects GPUI's 32-bit (ARGB) window and a
# screenshot of the screen shows it black (GPUI draws fine either way).
Xvfb :99 -screen 0 1400x1000x24 -nolisten tcp -extension Composite >/dev/null 2>&1 &
export DISPLAY=:99
sleep 1
# Something on the clipboard before the test, so putting it back is really tested.
printf 'text the user had copied' | xclip -selection clipboard
export LEYRA_SELFTEST_XTEST=1

rm -f /out/*.png /out/selftest.json /out/selftest.json.shot
# Screenshots: the test writes the shot's name to <report>.shot and waits 3 s.
(last=
 while :; do
   if [ -f /out/selftest.json.shot ]; then
     n=$(cat /out/selftest.json.shot 2>/dev/null)
     if [ -n "$n" ] && [ "$n" != "$last" ]; then import -window root "/out/$n.png" 2>/dev/null; last=$n; fi
   fi
   sleep 0.3
 done) &
WATCH=$!

dbus-run-session -- "$BIN" --selftest /out/selftest.json --stay >/out/stdout.txt 2>/out/stderr.txt &
APP=$!
while [ ! -f /out/selftest.json ] && kill -0 $APP 2>/dev/null; do sleep 1; done
sleep 15
import -window root /out/end.png 2>/dev/null
# Idle memory: the app and any WebKit processes (PSS: shared libraries split fairly; private: its own).
: >/out/memory.txt
for PID in $(pgrep -x leyra) $(pgrep -f '^/usr/lib/.*/WebKit'); do
  awk -v name="$(cat /proc/$PID/comm)" '/^Pss:/ {p=$2} /^Private_(Clean|Dirty):/ {q+=$2} END {printf "%s pss %.1f MB private %.1f MB\n", name, p/1024, q/1024}' /proc/$PID/smaps_rollup >>/out/memory.txt
done
kill $APP $WATCH 2>/dev/null
tail -1 /out/stdout.txt
grep '^FAIL' /out/stdout.txt
cat /out/memory.txt 2>/dev/null
