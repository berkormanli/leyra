"""Summarises a desktop self-test report (selftest.json) and fails when a check failed or the
report is missing: the app itself always exits 0."""

import json
import sys

path = sys.argv[1] if len(sys.argv) > 1 else "out/selftest.json"
try:
    with open(path, encoding="utf-8") as f:
        report = json.load(f)
except (OSError, ValueError) as e:
    print(f"no self-test report at {path}: {e}")
    sys.exit(1)

checks = report.get("checks", [])
failed = [c for c in checks if not c.get("ok")]
print(f"{len(checks) - len(failed)}/{len(checks)} checks passed in {report.get('seconds', 0):.0f} s")
for c in failed:
    print(f"FAIL {c.get('check')}: {str(c.get('detail', ''))[:300]}")
sys.exit(1 if failed or not checks else 0)
