# Build hlrn_disk.exe. Extra arguments go to cargo, e.g.: .\build.ps1 test
# The GNU toolchain needs a dlltool; llvm-ar acts as one when it is named dlltool.exe.
param([Parameter(ValueFromRemainingArguments=$true)][string[]]$CargoArgs)
$bin = "$env:USERPROFILE\.cargo\bin"
$rust = "$env:USERPROFILE\.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin"
$ar = "$rust\llvm-ar.exe"
$tools = "$PSScriptRoot\target\tools"
if (-not (Test-Path $ar)) { Write-Error "llvm-ar.exe not found, run: rustup component add llvm-tools"; exit 1 }
New-Item -ItemType Directory -Force $tools | Out-Null
if (-not (Test-Path "$tools\dlltool.exe")) { Copy-Item $ar "$tools\dlltool.exe" }
$env:Path = "$tools;$rust;$bin;$env:Path"
# Same flags as .cargo/config.toml, plus: keep the builder's user name and folders out of the exe.
$env:CARGO_ENCODED_RUSTFLAGS = @("-Clinker-flavor=ld.lld", "--remap-path-prefix=$env:USERPROFILE=~", "--remap-path-prefix=$PSScriptRoot=hlrn_disk") -join [char]0x1f
if (-not $CargoArgs) { $CargoArgs = @('build') }
& cargo @CargoArgs --release -j 14 --manifest-path "$PSScriptRoot\Cargo.toml"
exit $LASTEXITCODE
