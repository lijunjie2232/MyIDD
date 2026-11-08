<#
.SYNOPSIS
    Uninstalls the MyIddDriver virtual display device and removes it from the Driver Store.
#>
$ErrorActionPreference = "Stop"

if (-not ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw "Please run this script as Administrator."
}

$devcon = Get-Command devcon.exe -ErrorAction SilentlyContinue
if (-not $devcon) {
    $wdkDevcon = Get-ChildItem "C:\Program Files (x86)\Windows Kits\10\Tools\*\x64\devcon.exe" -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($wdkDevcon) { $devcon = $wdkDevcon.FullName }
}

if ($devcon) {
    Write-Host "Removing Root\MyIddDisplay device..." -ForegroundColor Cyan
    & $devcon remove "Root\MyIddDisplay"
} else {
    Write-Warning "devcon.exe not found; remove 'MyIDD Virtual Display Adapter' in Device Manager if still present."
}

Write-Host "Checking Driver Store for MyIddDriver.inf..." -ForegroundColor Cyan
$oemInfs = pnputil /enum-drivers | Select-String -Pattern "MyIddDriver\.inf" -Context 2,0
foreach ($m in $oemInfs) {
    $published = ($m.Context.PreContext | Where-Object { $_ -match "oem\d+\.inf" })
    if ($published -match "(oem\d+\.inf)") {
        Write-Host "Deleting $($Matches[1])..." -ForegroundColor Cyan
        pnputil /delete-driver $Matches[1] /uninstall /force
    }
}
Write-Host "Uninstall complete." -ForegroundColor Green
