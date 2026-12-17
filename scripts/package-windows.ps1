# Builds the release binary and the per-user setup .exe:
#   ./scripts/package-windows.ps1 -Tag v0.1.0   ->  out/kuvert-v0.1.0-windows-x64-setup.exe
# Needs Inno Setup 6 (iscc); installs it with Chocolatey when missing.
param(
    [Parameter(Mandatory = $true)][string]$Tag
)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
Set-Location -LiteralPath $root

cargo build --release --locked -p kuvert-app
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }

# Bundled with the app (see packaging/windows/kuvert.iss).
cargo about generate --locked --fail -c packaging/about.toml packaging/about.hbs -o target/THIRD_PARTY_NOTICES.txt
if ($LASTEXITCODE -ne 0) { throw 'cargo about failed' }

$version = ((Get-Content Cargo.toml) -match '^version = "(.+)"' | Select-Object -First 1) -replace '^version = "(.+)"$', '$1'

function Find-Iscc {
    $cmd = Get-Command iscc -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    foreach ($dir in ${env:ProgramFiles(x86)}, $env:ProgramFiles) {
        $p = Join-Path $dir 'Inno Setup 6\ISCC.exe'
        if (Test-Path -LiteralPath $p) { return $p }
    }
    return $null
}

$iscc = Find-Iscc
if (-not $iscc) {
    choco install innosetup -y --no-progress
    if ($LASTEXITCODE -ne 0) { throw 'choco install innosetup failed' }
    $iscc = Find-Iscc
}
if (-not $iscc) { throw 'ISCC.exe not found' }

$out = Join-Path $root 'out'
New-Item -ItemType Directory -Force -Path $out | Out-Null
$name = "kuvert-$Tag-windows-x64-setup"
& $iscc /Qp "/DAppVersion=$version" "/DOutputName=$name" "/O$out" (Join-Path $root 'packaging\windows\kuvert.iss')
if ($LASTEXITCODE -ne 0) { throw 'iscc failed' }

$exe = Get-Item -LiteralPath (Join-Path $out "$name.exe")
'{0}  {1} bytes  version {2}' -f $exe.Name, $exe.Length, $exe.VersionInfo.ProductVersion
