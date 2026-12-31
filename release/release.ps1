<#
.SYNOPSIS
    Compila Metra en modo release, empaqueta todos los binarios (+ surreal.exe si está disponible)
    en un ZIP portable y en un instalador único de Inno Setup con compresión LZMA2 Ultra64,
    y genera dist\latest.json con el hash SHA-256 para el auto-actualizador.
#>
param(
    [switch]$SkipBuild,
    [string]$DownloadBaseUrl = ""
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

# 1. Leer versión desde Cargo.toml
$cargo = Get-Content "$Root\Cargo.toml" -Raw
if ($cargo -notmatch 'version\s*=\s*"([^"]+)"') {
    throw "No se pudo leer la versión desde Cargo.toml"
}
$Version = $Matches[1]
if ([string]::IsNullOrWhiteSpace($DownloadBaseUrl)) {
    $DownloadBaseUrl = "https://github.com/JHERSONMANUEL/metra/releases/download/v$Version"
}
Write-Host "=== Metra Release v$Version ===" -ForegroundColor Cyan

# 2. Compilar el ejecutable único de Metra en release
if (-not $SkipBuild) {
    Write-Host "Compilando metra en modo release (LTO + opt-level=3)..." -ForegroundColor Yellow
    cargo build --release -p metra
    if ($LASTEXITCODE -ne 0) { throw "Falló cargo build --release -p metra" }
}

$ReleaseDir = "$Root\target\release"
$Bins = @("metra.exe")
foreach ($b in $Bins) {
    if (-not (Test-Path "$ReleaseDir\$b")) {
        throw "Falta el binario compilado: $ReleaseDir\$b"
    }
}

# 3. Preparar carpeta release\dist y ZIP portable (sin surreal.exe: Metra usa SurrealKV embebido + Remoto/Nube)
$DistDir = "$PSScriptRoot\dist"
$StageDir = "$DistDir\stage"
New-Item -ItemType Directory -Force $DistDir | Out-Null
if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
New-Item -ItemType Directory -Force $StageDir | Out-Null

foreach ($b in $Bins) { Copy-Item "$ReleaseDir\$b" "$StageDir\$b" }

$ZipPath = "$DistDir\Metra-$Version-portable.zip"
if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
Compress-Archive -Path "$StageDir\*" -DestinationPath $ZipPath -CompressionLevel Optimal
$ZipMB = [math]::Round((Get-Item $ZipPath).Length / 1MB, 2)
Write-Host "ZIP portable creado: $ZipPath ($ZipMB MB)" -ForegroundColor Green

# 4. Compilar instalador único con Inno Setup (compresión LZMA2 Ultra64 sólida)
$Iscc = @(
    (Get-Command ISCC.exe -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue),
    "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1

if ($Iscc) {
    Write-Host "Compilando instalador Inno Setup (LZMA2 Ultra64)..." -ForegroundColor Yellow
    $isccArgs = @(
        "/DMyAppVersion=$Version",
        "/DSourceDir=$ReleaseDir",
        "/DOutputDir=$DistDir",
        "$PSScriptRoot\metra.iss"
    )
    & $Iscc @isccArgs
    if ($LASTEXITCODE -ne 0) { throw "Falló ISCC.exe" }
    $SetupPath = "$DistDir\Metra-Setup-$Version.exe"
    $SetupMB = [math]::Round((Get-Item $SetupPath).Length / 1MB, 2)
    Write-Host "Instalador creado: $SetupPath ($SetupMB MB)" -ForegroundColor Green
} else {
    Write-Host "Inno Setup 6 no está instalado. Instálalo con:" -ForegroundColor DarkYellow
    Write-Host "  winget install JRSoftware.InnoSetup" -ForegroundColor White
    Write-Host "y vuelve a ejecutar: .\release\release.ps1 -SkipBuild" -ForegroundColor White
}

# 6. Copiar binario versionado para el auto-actualizador y generar latest.json con SHA-256
$VersionedExe = "$DistDir\metra-$Version.exe"
Copy-Item "$ReleaseDir\metra.exe" $VersionedExe -Force
$Sha256 = (Get-FileHash "$ReleaseDir\metra.exe" -Algorithm SHA256).Hash.ToLowerInvariant()
$LatestJson = @{
    version = $Version
    url     = "$DownloadBaseUrl/metra-$Version.exe"
    sha256  = $Sha256
    notes   = "Metra $Version"
} | ConvertTo-Json -Depth 3
[System.IO.File]::WriteAllText("$DistDir\latest.json", $LatestJson + "`n")
Remove-Item -Recurse -Force $StageDir

Write-Host "SHA-256 (metra.exe): $Sha256" -ForegroundColor Cyan
Write-Host "Manifiesto generado: $DistDir\latest.json" -ForegroundColor Green
