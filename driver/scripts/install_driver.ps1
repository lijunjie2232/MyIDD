<#
.SYNOPSIS
    Installs the built MyIddDriver (UMDF 2.x Indirect Display Driver) on Windows.
.DESCRIPTION
    Run from an elevated (Administrator) PowerShell prompt after building MyIddDriver.vcxproj
    with the Windows Driver Kit (WDK 10).
#>
param(
    [string]$DriverDir = "$PSScriptRoot\..\build\x64\Release\MyIddDriver",
    [switch]$EnableTestSigning
)

$ErrorActionPreference = "Stop"

if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw "Please run this script as Administrator."
}

if ($EnableTestSigning) {
    Write-Host "Enabling Windows Test Signing (reboot required if not already enabled)..." -ForegroundColor Yellow
    bcdedit /set testsigning on
}

$infPath = Join-Path $DriverDir "MyIddDriver.inf"
if (-not (Test-Path $infPath)) {
    throw "Built driver INF not found at: $infPath`nBuild driver\MyIddDriver.vcxproj in Visual Studio with WDK 10 first."
}

$certPath = @(
    (Join-Path $DriverDir "MyIddDriver.cer"),
    (Join-Path (Split-Path $DriverDir -Parent) "MyIddDriver.cer")
) | Where-Object { Test-Path $_ } | Select-Object -First 1

if ($certPath) {
    Write-Host "Installing test certificate ($certPath) to Trusted Root & Trusted Publishers..." -ForegroundColor Cyan
    certutil -addstore Root $certPath | Out-Null
    certutil -addstore TrustedPublisher $certPath | Out-Null
} else {
    Write-Warning "MyIddDriver.cer not found next to the driver package; signature verification may fail."
}

Write-Host "Adding driver package to Windows Driver Store..." -ForegroundColor Cyan
pnputil /add-driver $infPath /install
# 0 = success, 259 (ERROR_NO_MORE_ITEMS) = already installed & up-to-date, 3010 = reboot required
if ($LASTEXITCODE -notin @(0, 259, 3010)) {
    throw "pnputil failed with exit code $LASTEXITCODE. If this is a test-signed driver, ensure the test certificate is installed and Test Signing is enabled (run with -EnableTestSigning and reboot if needed)."
}

$devcon = (Get-Command devcon.exe -ErrorAction SilentlyContinue).Source
if (-not $devcon) {
    $nugetDevcon = Get-ChildItem "$PSScriptRoot\..\packages\Microsoft.Windows.WDK.x64.*\c\tools\*\x64\devcon.exe" -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($nugetDevcon) { $devcon = $nugetDevcon.FullName }
}
if (-not $devcon) {
    $wdkDevcon = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\Tools\*\x64\devcon.exe" -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($wdkDevcon) { $devcon = $wdkDevcon.FullName }
}

if ($devcon) {
    $existing = & $devcon find "Root\MyIddDisplay" 2>&1 | Select-String -Pattern "ROOT\\DISPLAY\\"
    if ($existing) {
        Write-Host "Updating existing virtual display device (Root\MyIddDisplay) using $devcon..." -ForegroundColor Cyan
        & $devcon update $infPath "Root\MyIddDisplay"
        if ($LASTEXITCODE -notin @(0, 1)) {
            throw "devcon update failed with exit code $LASTEXITCODE."
        }
    } else {
        Write-Host "Creating root-enumerated virtual display device (Root\MyIddDisplay) using $devcon..." -ForegroundColor Cyan
        & $devcon install $infPath "Root\MyIddDisplay"
        if ($LASTEXITCODE -notin @(0, 1)) {
            throw "devcon install failed with exit code $LASTEXITCODE."
        }
    }
    Write-Host "Done! MyIDD Virtual Display Adapter should now appear in Display Settings." -ForegroundColor Green
} else {
    Write-Warning "devcon.exe not found in PATH, NuGet WDK packages, or WDK Tools. Driver is staged in Driver Store; create the device via Device Manager -> Add Legacy Hardware -> Display adapters -> Have Disk -> $infPath"
}
