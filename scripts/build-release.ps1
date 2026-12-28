param(
    [string]$Version = "1.0.0"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$releaseDir = Join-Path $root "release"
$appStage = Join-Path $releaseDir "_app_stage"
$setupPayloadDir = Join-Path $root "src\SeShotRec.Setup\Payload"
$payloadZip = Join-Path $setupPayloadDir "SeShotRec-app.zip"

New-Item -ItemType Directory -Path $releaseDir -Force | Out-Null
if (Test-Path $appStage) { Remove-Item $appStage -Recurse -Force }
New-Item -ItemType Directory -Path $setupPayloadDir -Force | Out-Null

Write-Host "1/3 Publishing SeShotRec (single-file win-x64)..." -ForegroundColor Cyan
dotnet publish (Join-Path $root "src\SeShotRec\SeShotRec.csproj") `
    -c Release -r win-x64 --self-contained true `
    -p:PublishSingleFile=true `
    -p:IncludeNativeLibrariesForSelfExtract=true `
    -p:EnableCompressionInSingleFile=true `
    -p:DebugType=none `
    -o $appStage

Copy-Item (Join-Path $appStage "SeShotRec.exe") (Join-Path $releaseDir "SeShotRec-Portable-$Version-win-x64.exe") -Force

Write-Host "2/3 Packaging application payload for installer..." -ForegroundColor Cyan
if (Test-Path $payloadZip) { Remove-Item $payloadZip -Force }
Compress-Archive -Path (Join-Path $appStage "*") -DestinationPath $payloadZip -CompressionLevel Optimal

Write-Host "3/3 Publishing SeShotRec.Setup (standalone graphical installer)..." -ForegroundColor Cyan
$setupStage = Join-Path $releaseDir "_setup_stage"
if (Test-Path $setupStage) { Remove-Item $setupStage -Recurse -Force }

dotnet publish (Join-Path $root "src\SeShotRec.Setup\SeShotRec.Setup.csproj") `
    -c Release -r win-x64 --self-contained true `
    -p:PublishSingleFile=true `
    -p:IncludeNativeLibrariesForSelfExtract=true `
    -p:EnableCompressionInSingleFile=true `
    -p:DebugType=none `
    -o $setupStage

Copy-Item (Join-Path $setupStage "SeShotRec.Setup.exe") (Join-Path $releaseDir "SeShotRec-Setup-$Version-win-x64.exe") -Force

# Clean temporary staging artifacts
Remove-Item $appStage -Recurse -Force
Remove-Item $setupStage -Recurse -Force
Remove-Item $payloadZip -Force

Write-Host "Release artifacts ready in $releaseDir" -ForegroundColor Green
Get-ChildItem $releaseDir | Select-Object Name, @{Name="SizeMB";Expression={[math]::Round($_.Length / 1MB, 1)}}
