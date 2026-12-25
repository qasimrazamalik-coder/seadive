# SeaDive installer for Windows.
#   irm https://raw.githubusercontent.com/qasimrazamalik-coder/seadive/main/install.ps1 | iex
# Options (set before running):
#   $env:SEADIVE_DIR = "D:\SeaDive"              # install and keep all data on another drive
#   $env:SEADIVE_CONNECT = "claude-code,codex"   # also wire up these AI tools
# By default it installs to %LOCALAPPDATA%\SeaDive and adds it to your PATH (current user only, no admin).

$ErrorActionPreference = 'Stop'
$repo = 'qasimrazamalik-coder/seadive'
$root = if ($env:SEADIVE_DIR) { $env:SEADIVE_DIR } else { Join-Path $env:LOCALAPPDATA 'SeaDive' }
$bin = Join-Path $root 'bin'
$data = Join-Path $root 'data'
New-Item -ItemType Directory -Force -Path $bin, $data | Out-Null
# Settings, vault, memory, schedules, logs and the browser profile all go here.
[Environment]::SetEnvironmentVariable('SEADIVE_HOME', $data, 'User')
$env:SEADIVE_HOME = $data

function Say($m) { Write-Host "  $m" -ForegroundColor Cyan }

Say 'Installing SeaDive...'
$installed = $false
$badFile = $false
try {
    $rel = Invoke-RestMethod -UseBasicParsing "https://api.github.com/repos/$repo/releases/latest"
    $asset = $rel.assets | Where-Object { $_.name -like '*x86_64-pc-windows-msvc.zip' } | Select-Object -First 1
    if ($asset) {
        $zip = Join-Path $env:TEMP 'seadive.zip'
        Say "Downloading $($rel.tag_name)"
        Invoke-WebRequest -UseBasicParsing $asset.browser_download_url -OutFile $zip
        $sums = $rel.assets | Where-Object { $_.name -eq 'SHA256SUMS' } | Select-Object -First 1
        if ($sums) {
            $sumFile = Join-Path $env:TEMP 'seadive-SHA256SUMS'
            Invoke-WebRequest -UseBasicParsing $sums.browser_download_url -OutFile $sumFile
            $line = Get-Content $sumFile | Where-Object { $_ -like "*$($asset.name)" } | Select-Object -First 1
            $hash = (Get-FileHash $zip -Algorithm SHA256).Hash
            if (-not $line -or ($line -split '\s+')[0] -ne $hash) { $badFile = $true; throw 'checksum' }
            Say 'Checksum matches.'
        }
        $tmp = Join-Path $env:TEMP 'seadive-unpack'
        if (Test-Path $tmp) { Remove-Item -Recurse -Force $tmp }
        Expand-Archive $zip -DestinationPath $tmp -Force
        Copy-Item (Join-Path $tmp 'seadive.exe') $bin -Force
        # It may be running; the old one does the same.
        Copy-Item (Join-Path $tmp 'seadive-app.exe') $bin -Force -ErrorAction SilentlyContinue
        Copy-Item (Join-Path $tmp 'seadive.example.toml') $root -Force -ErrorAction SilentlyContinue
        $installed = $true
    }
} catch {
    if ($badFile) { throw 'The download does not match its published checksum. Nothing was installed.' }
    Say 'No prebuilt release could be installed.'
}

if (-not $installed) {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        throw 'No release to download and no Rust toolchain. Install Rust from https://rustup.rs and run this again.'
    }
    Say 'Building from source with cargo (a few minutes)...'
    cargo install --locked --git "https://github.com/$repo" --root $root
}

$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if (($userPath -split ';') -notcontains $bin) {
    [Environment]::SetEnvironmentVariable('Path', "$userPath;$bin", 'User')
    $env:Path = "$env:Path;$bin"
    Say "Added $bin to your PATH (new terminals pick it up)."
}

$exe = Join-Path $bin 'seadive.exe'
Say "Program: $bin"
Say "Data:    $data"
& $exe doctor

if ($env:SEADIVE_CONNECT) {
    foreach ($c in $env:SEADIVE_CONNECT.Split(',')) {
        $c = $c.Trim()
        if ($c) { & $exe connect $c --apply }
    }
    & $exe skill --install all
}

Write-Host ''
Write-Host '  SeaDive is ready. Try:' -ForegroundColor Green
Write-Host '    seadive app                     # open the app'
Write-Host '    seadive run "open notepad and write a poem about the sea"'
Write-Host '    seadive connect claude-code --apply'
