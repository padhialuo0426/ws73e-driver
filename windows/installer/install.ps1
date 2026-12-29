#Requires -RunAsAdministrator
# SPDX-License-Identifier: GPL-2.0-only
param([switch]$CheckOnly, [switch]$Bundled)

$ErrorActionPreference = 'Stop'
if (![Environment]::Is64BitProcess) { throw 'Use 64-bit Windows PowerShell.' }
$helper = "$PSScriptRoot\Ws73eHotplug.exe"
if (Test-Path -LiteralPath $helper) {
    $bin = $firmware = $PSScriptRoot
} else {
    if ($Bundled) { throw 'Missing bundled hotplug component.' }
    $bin = "$PSScriptRoot\..\bin"
    $firmware = "$PSScriptRoot\..\..\firmware\ws73e"
}
$exe = if ($Bundled) { "$PSScriptRoot\..\cli\ws73e.exe" } else { "$bin\ws73e.exe" }
if (!(Test-Path -LiteralPath $exe)) { throw 'Missing Rust CLI. Run build.cmd first.' }
[void][Reflection.AssemblyName]::GetAssemblyName("$bin\Ws73eUsb.dll")
if ((Get-FileHash -Algorithm SHA256 -LiteralPath $exe).Hash -ne (Get-Content -LiteralPath "$exe.sha256" -Raw).Trim()) {
    throw 'WS73E CLI checksum mismatch.'
}
$version = & $exe version --json | ConvertFrom-Json
if ($LASTEXITCODE -ne 0 -or !$version.ok -or $version.schema_version -ne 1 -or
    $version.data.arch -ne 'x86_64' -or $version.data.platform -ne 'windows' -or
    $version.data.version -ne '0.2.0') {
    throw 'Expected WS73E CLI 0.2.0 for Windows x64.'
}
$sums = Join-Path $firmware 'SHA256SUMS'
foreach ($name in 'ws73.bin', 'wifi_cali.bin', 'btc_cali.bin') {
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $firmware $name)).Hash
    if ((Test-Path -LiteralPath $sums) -and (Get-Content -LiteralPath $sums) -notcontains "$hash  $name") {
        throw "Firmware checksum mismatch: $name"
    }
}
if (!('WS73E.Bind' -as [type])) { Add-Type -Path "$PSScriptRoot\Bind.cs" }

function Get-Ws73eDevices {
    Get-CimInstance Win32_PnPEntity -Filter "PNPDeviceID LIKE 'USB%VID_FFFF&PID_3733%'" |
        Where-Object { $_.PNPDeviceID -like 'USB\VID_FFFF&PID_3733\*' -and $_.Present }
}

function Install-Ws73eDevice($device, [switch]$ValidateOnly) {
    if ($device.Service -eq 'WinUSB' -and $device.ConfigManagerErrorCode -eq 0) { return }
    if ($device.Service -or $device.ConfigManagerErrorCode -ne 28 -or
        $device.CompatibleID -notcontains 'USB\Class_E0&SubClass_02&Prot_02') {
        throw 'Unexpected interface or existing driver. Check Device Manager before installing.'
    }
    if ($ValidateOnly) { return }
    [WS73E.Bind]::Install($device.PNPDeviceID)
    Write-Host 'Installed Microsoft WinUSB for WS73E'
}

$devices = @(Get-Ws73eDevices)
foreach ($device in $devices) { Install-Ws73eDevice $device -ValidateOnly }
Write-Host "WS73E count: $($devices.Count)"
if ($CheckOnly) {
    if (Test-Path -LiteralPath $helper) {
        $check = Start-Process -FilePath $helper -ArgumentList '--check' -PassThru -Wait
        if ($check.ExitCode -ne 0) { throw 'Hotplug preflight failed.' }
    }
    return
}
if (!$devices.Count) {
    Write-Host 'Connect a WS73E and run setup again.'
    exit 2
}
foreach ($device in $devices) { Install-Ws73eDevice $device }

if (Test-Path -LiteralPath $helper) {
    # Setup has temporarily removed the task. The helper handles both
    # re-enumerations and validates the new configuration for each stick.
    $load = Start-Process -FilePath $helper -ArgumentList '--install' -PassThru -Wait
    if ($load.ExitCode) { throw 'Firmware refresh failed. Close applications and check USB ownership.' }
    $cache = Get-Item 'HKLM:\SOFTWARE\WS73E\Hotplug'
    $digest = (Get-FileHash -Algorithm SHA256 -LiteralPath "$firmware\ws73.bin").Hash
    foreach ($device in $devices) {
        if ($cache.GetValue("Firmware:" + $device.PNPDeviceID) -ne $digest) {
            throw 'No confirmed firmware upload for this WS73E.'
        }
    }
} else {
    # Windows can treat the runtime revision as a new installation after QUIT.
    $start = [System.Diagnostics.ProcessStartInfo]::new($exe, 'boot --all')
    $start.UseShellExecute = $false
    $loader = [System.Diagnostics.Process]::Start($start)
    try {
        while (!$loader.WaitForExit(250)) {
            foreach ($device in Get-Ws73eDevices) {
                if ($device.ConfigManagerErrorCode -eq 28 -and
                    $device.HardwareID -contains 'USB\VID_FFFF&PID_3733&REV_0318') {
                    Install-Ws73eDevice $device
                }
            }
        }
        if ($loader.ExitCode -ne 0) { throw 'Boot failed. Check USB ownership and reconnect the device.' }
    } finally { $loader.Dispose() }
}

$ready = @(Get-Ws73eDevices | Where-Object {
    $_.Service -eq 'WinUSB' -and $_.ConfigManagerErrorCode -eq 0 -and
    $_.HardwareID -contains 'USB\VID_FFFF&PID_3733&REV_0318'
})
if ($ready.Count -ne $devices.Count) { throw 'Runtime device count changed. Check USB ownership.' }
$probe = & $exe probe --all --no-boot --json | ConvertFrom-Json
if ($LASTEXITCODE -ne 0 -or !$probe.ok -or @($probe.data.results).Count -ne $ready.Count) { throw 'WS73E controller probe failed.' }
