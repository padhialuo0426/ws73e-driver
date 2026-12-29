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

$registered = Get-ScheduledTask -TaskPath '\' -TaskName $name
$classes = @($registered.Triggers | Where-Object Enabled | ForEach-Object { $_.CimClass.CimClassName })
if ($registered.State -eq 'Disabled' -or $registered.Actions.Count -ne 1 -or
    $registered.Actions[0].Execute -ne "$dir\Ws73eHotplug.exe" -or
    $registered.Actions[0].WorkingDirectory -ne $dir -or
    $registered.Principal.UserId -notin 'SYSTEM','S-1-5-18','NT AUTHORITY\SYSTEM' -or
    'MSFT_TaskBootTrigger' -notin $classes -or 'MSFT_TaskEventTrigger' -notin $classes) {
    throw 'WS73E Hotplug registration did not pass verification.'
}
