<#
  Builds and self-tests the desktop app on Linux in Docker (headless: Xvfb + software Vulkan), from
  the repository root. Needs Docker Desktop running. Results go to -OutDir (end.png: the screen 15 s after the test).

  pwsh crates/leyra-app/linux/run.ps1 -OutDir <dir> [-Release]
#>
param(
  [Parameter(Mandatory)] [string]$OutDir,
  [switch]$Release
)
$root = (Resolve-Path "$PSScriptRoot/../../..").Path
New-Item -ItemType Directory -Force $OutDir | Out-Null
docker build -q -t leyra-linux "$root/crates/leyra-app/linux" | Out-Null
$flag = if ($Release) { "--release" } else { "" }
# LEYRA_SELFTEST_EMBED (play/real/skip) and LEYRA_LOG pass through when set.
docker run --rm -e LEYRA_SELFTEST_EMBED -e LEYRA_LOG `
  -v "${root}:/src:ro" -v leyra-linux-target:/target -v leyra-linux-cargo:/usr/local/cargo/registry `
  -v "$((Resolve-Path $OutDir).Path):/out" `
  leyra-linux sh /src/crates/leyra-app/linux/selftest.sh $flag
