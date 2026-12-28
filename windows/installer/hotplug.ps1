#Requires -RunAsAdministrator
# SPDX-License-Identifier: GPL-2.0-only
param([switch]$Remove)

$ErrorActionPreference = 'Stop'
$dir = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'WS73E'
if ($PSScriptRoot -ne $dir) { throw 'Run from the installed WS73E program directory only.' }
$name = 'WS73E Hotplug'
$description = 'WS73E USB: restore WinUSB and RAM firmware for unbound VID_FFFF&PID_3733 devices.'
$existing = Get-ScheduledTask -TaskPath '\' -TaskName $name -ErrorAction SilentlyContinue
if ($existing -and $existing.Description -ne $description) { throw 'Task name already in use.' }
if ($Remove) {
    if ($existing) {
        Unregister-ScheduledTask -TaskPath '\' -TaskName $name -Confirm:$false
    }
    return
}

# When Windows discards a manual binding it records a null driver. Never
# substitute event data into the command. Ws73eHotplug.exe checks the live device.
$subscription = @'
<QueryList><Query Id="0" Path="Microsoft-Windows-Kernel-PnP/Configuration">
<Select Path="Microsoft-Windows-Kernel-PnP/Configuration">*[System[EventID=400] and EventData[Data[@Name='DriverName']='null']]</Select>
</Query></QueryList>
'@
$triggerClass = Get-CimClass -Namespace Root/Microsoft/Windows/TaskScheduler -ClassName MSFT_TaskEventTrigger
$arrival = New-CimInstance -CimClass $triggerClass -ClientOnly -Property @{
    Enabled = $true
    Subscription = $subscription
}
$boot = New-ScheduledTaskTrigger -AtStartup
$action = New-ScheduledTaskAction -Execute "$dir\Ws73eHotplug.exe" -WorkingDirectory $dir
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -MultipleInstances Queue -ExecutionTimeLimit (New-TimeSpan -Minutes 1)
Register-ScheduledTask -TaskPath '\' -TaskName $name -Description $description -Action $action -Trigger @($arrival, $boot) -Settings $settings -User 'SYSTEM' -RunLevel Highest -Force | Out-Null
