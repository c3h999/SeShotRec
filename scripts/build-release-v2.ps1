param(
    [string]$Version = "2.0.4",
    [string]$FfmpegZstUrl = "https://github.com/c3h999/SeShotRec/releases/download/ffmpeg-runtime/ffmpeg-mini-win-x64.zst",
    [switch]$NoEmbeddedFfmpeg
)

$ErrorActionPreference = "Stop"
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"

$Root = Split-Path -Parent $PSScriptRoot
Push-Location $Root

try {
    $ReleaseDir = Join-Path $Root "release"
    $CacheDir = Join-Path $Root "cache"
    $PayloadDir = Join-Path $Root "crates\seshotrec-setup\payload"
    $PayloadZst = Join-Path $PayloadDir "SeShotRec.exe.zst"
    $FfmpegPayloadZst = Join-Path $PayloadDir "ffmpeg.exe.zst"
    $CachedFfmpegZst = Join-Path $CacheDir "ffmpeg-mini-win-x64.zst"

    New-Item -ItemType Directory -Force -Path $ReleaseDir | Out-Null
    New-Item -ItemType Directory -Force -Path $PayloadDir | Out-Null

    Write-Host "[1/4] Building SeShotRec Portable (release, LTO, opt-level=z)..." -ForegroundColor Cyan
    cargo build --release -p seshotrec
    if ($LASTEXITCODE -ne 0) { throw "Failed to build seshotrec" }

    $AppExe = Join-Path $Root "target\release\seshotrec.exe"
    $PortableOut = Join-Path $ReleaseDir "SeShotRec-Portable-$Version-win-x64.exe"
    Copy-Item -Force $AppExe $PortableOut

    Write-Host "[2/4] Building payload packer & compressing SeShotRec.exe with zstd-19..." -ForegroundColor Cyan
    if (Test-Path $PayloadZst) { Remove-Item -Force $PayloadZst }
    if (Test-Path $FfmpegPayloadZst) { Remove-Item -Force $FfmpegPayloadZst }
    cargo build --release -p seshotrec-setup
    if ($LASTEXITCODE -ne 0) { throw "Failed to build seshotrec-setup packer" }

    & (Join-Path $Root "target\release\seshotrec-setup.exe") --pack-payload $AppExe $PayloadZst
    if ($LASTEXITCODE -ne 0) { throw "Failed to compress payload" }

    if (-not $NoEmbeddedFfmpeg) {
        New-Item -ItemType Directory -Force -Path $CacheDir | Out-Null
        if (-not (Test-Path $CachedFfmpegZst)) {
            Write-Host "      Downloading mini-FFmpeg runtime from $FfmpegZstUrl..." -ForegroundColor Cyan
            Invoke-WebRequest -Uri $FfmpegZstUrl -OutFile $CachedFfmpegZst -UseBasicParsing
        }
        Copy-Item -Force $CachedFfmpegZst $FfmpegPayloadZst
        Write-Host "      Embedding mini-FFmpeg ($([math]::Round((Get-Item $FfmpegPayloadZst).Length / 1MB, 2)) MB zstd)" -ForegroundColor Cyan
    }

    Write-Host "[3/4] Rebuilding SeShotRec Setup with embedded payload..." -ForegroundColor Cyan
    cargo build --release -p seshotrec-setup
    if ($LASTEXITCODE -ne 0) { throw "Failed to build seshotrec-setup with payload" }

    $SetupOut = Join-Path $ReleaseDir "SeShotRec-Setup-$Version-win-x64.exe"
    Copy-Item -Force (Join-Path $Root "target\release\seshotrec-setup.exe") $SetupOut

    Write-Host "[4/4] Done! Output binaries:" -ForegroundColor Green
    $items = @($PortableOut, $SetupOut, $PayloadZst)
    if (Test-Path $FfmpegPayloadZst) { $items += $FfmpegPayloadZst }
    Get-Item $items | Select-Object Name, @{N='SizeMB';E={[math]::Round($_.Length / 1MB, 2)}}, @{N='SizeKB';E={[math]::Round($_.Length / 1KB, 0)}} | Format-Table -AutoSize
}
finally {
    Pop-Location
}
