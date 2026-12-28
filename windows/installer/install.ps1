#Requires -RunAsAdministrator
# SPDX-License-Identifier: GPL-2.0-only
param([switch]$CheckOnly)

$ErrorActionPreference = 'Stop'
if (![Environment]::Is64BitProcess) { throw 'Use 64-bit Windows PowerShell.' }
$exe = "$PSScriptRoot\ws73e.exe"
$helper = "$PSScriptRoot\Ws73eHotplug.exe"
if (Test-Path -LiteralPath $exe) {
    $firmware = $PSScriptRoot
} else {
    $exe = "$PSScriptRoot\..\bin\ws73e.exe"
    $firmware = "$PSScriptRoot\..\..\firmware\ws73e"
}
if (!(Test-Path -LiteralPath $exe)) { throw 'Run build.cmd first.' }
foreach ($file in @($exe, (Join-Path (Split-Path $exe) 'Ws73eUsb.dll'))) {
    [void][Reflection.AssemblyName]::GetAssemblyName($file)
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
    $start = [System.Diagnostics.ProcessStartInfo]::new($exe, 'boot')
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
& $exe probe
if ($LASTEXITCODE -ne 0) { throw 'WS73E controller probe failed.' }
