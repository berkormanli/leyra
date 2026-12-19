#!/bin/sh
# On a Mac (CI's macOS runner, or yours): runs the desktop app's self-test and writes to $1
# (default out/): selftest.json, stdout.txt, stderr.txt, a PNG per point the test marks (when
# screen capture is allowed), memory.txt. Builds nothing: pass the binary as $2
# (default target/release/leyra).
#   crates/leyra-app/macos/selftest.sh [outdir] [binary]
set -u
OUT=${1:-out}
BIN=${2:-target/release/leyra}
mkdir -p "$OUT"
rm -f "$OUT"/*.png "$OUT/selftest.json" "$OUT/selftest.json.shot"

# Something on the clipboard before the test, so putting it back is really tested. The user's
# own clipboard is saved first and restored at the end.
SAVED=$(pbpaste 2>/dev/null)
printf 'text the user had copied' | pbcopy

# Screenshots: the test writes the shot's name to <report>.shot and waits 3 s.
(last=
 while :; do
   if [ -f "$OUT/selftest.json.shot" ]; then
     n=$(cat "$OUT/selftest.json.shot" 2>/dev/null)
     if [ -n "$n" ] && [ "$n" != "$last" ]; then screencapture -x "$OUT/$n.png" 2>/dev/null; last=$n; fi
   fi
   sleep 0.3
 done) &
WATCH=$!

"$BIN" --selftest "$OUT/selftest.json" --stay >"$OUT/stdout.txt" 2>"$OUT/stderr.txt" &
APP=$!
# At most 10 minutes for the test.
i=0
while [ ! -f "$OUT/selftest.json" ] && kill -0 $APP 2>/dev/null && [ $i -lt 600 ]; do sleep 1; i=$((i + 1)); done
sleep 15
screencapture -x "$OUT/end.png" 2>/dev/null
# Idle memory: resident and the footprint macOS reports (Activity Monitor's "Memory").
{
  ps -o rss= -p $APP | awk '{printf "leyra rss %.1f MB\n", $1/1024}'
  footprint $APP 2>/dev/null | grep -E '^ *(Footprint|phys_footprint)' | head -2
  for P in $(pgrep -f 'com.apple.WebKit' 2>/dev/null); do ps -o rss=,comm= -p $P | awk '{printf "%s rss %.1f MB\n", $2, $1/1024}'; done
} >"$OUT/memory.txt" 2>/dev/null
kill $APP $WATCH 2>/dev/null
printf '%s' "$SAVED" | pbcopy
tail -1 "$OUT/stdout.txt"
grep '^FAIL' "$OUT/stdout.txt"
cat "$OUT/memory.txt"
