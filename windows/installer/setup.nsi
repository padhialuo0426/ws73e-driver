# SPDX-License-Identifier: GPL-2.0-only
Unicode true
RequestExecutionLevel admin
ManifestSupportedOS all
SetCompressor /SOLID lzma

!include "MUI2.nsh"
!include "x64.nsh"
!include "WinVer.nsh"
!include "FileFunc.nsh"

!define APP "WS73E USB 驱动"
!define ARP "Software\Microsoft\Windows\CurrentVersion\Uninstall\WS73E"
Name "${APP}"
OutFile "..\bin\WS73E-Setup-x64.exe"
InstallDir "$PROGRAMFILES64\WS73E"
ShowInstDetails show

!define MUI_WELCOMEPAGE_TITLE "安装 WS73E USB 驱动"
!define MUI_WELCOMEPAGE_TEXT "请插入 WS73E 模组，关闭正在使用它们的程序。$\r$\n$\r$\n安装程序将复制驱动库、命令行工具和固件，为未安装驱动的 WS73E 绑定 Windows 自带的 WinUSB，然后为已连接的模组重新加载修正版固件并检查 BLE 和星闪控制器。$\r$\n$\r$\n安装程序会注册“WS73E Hotplug”系统计划任务，在重插设备后自动恢复驱动和固件。$\r$\n$\r$\n新版命令行采用主设备在前、从设备在后的顺序。请更新旧脚本。"
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
Var ResultText
Var CheckOnly
!define MUI_FINISHPAGE_TITLE "WS73E 安装结果"
!define MUI_FINISHPAGE_TEXT "$ResultText"
!insertmacro MUI_PAGE_FINISH
!define MUI_UNCONFIRMPAGE_TEXT_TOP "将移除 WS73E 热插拔任务、用户态驱动库、固件和工具。系统的 WinUSB 驱动和设备绑定会保留。请先关闭使用这些文件的程序。"
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

Function .onInit
    ${IfNot} ${IsNativeAMD64}
    ${OrIfNot} ${AtLeastWin10}
        MessageBox MB_ICONSTOP "需要 Windows 10 或更高版本的 x64 系统。" /SD IDOK
        SetErrorLevel 1
        Abort
    ${EndIf}
    ; Keep elevated scripts and their dependencies in the system program directory.
    StrCpy $INSTDIR "$PROGRAMFILES64\WS73E"
    ${GetParameters} $0
    ${GetOptions} $0 "/CHECKONLY" $1
    ${IfNot} ${Errors}
        SetSilent silent
        InitPluginsDir
        StrCpy $INSTDIR "$PLUGINSDIR\WS73E"
        StrCpy $CheckOnly "-CheckOnly"
    ${EndIf}
FunctionEnd

; The standard NSIS stub is 32-bit. WinUSB binding requires x64 PowerShell.
Function Configure
    nsExec::ExecToLog '"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy RemoteSigned -File "$INSTDIR\install.ps1" $CheckOnly'
    Pop $0
FunctionEnd

!macro HotplugTask args
    nsExec::ExecToLog '"$WINDIR\Sysnative\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -ExecutionPolicy RemoteSigned -File "$INSTDIR\hotplug.ps1" ${args}'
    Pop $1
    ${If} $1 != 0
        DetailPrint "无法配置 WS73E Hotplug 计划任务（$1）。"
        SetErrorLevel 1
        Abort
    ${EndIf}
!macroend

Section
    SetRegView 64
    ${If} $CheckOnly == ""
    ${AndIf} ${FileExists} "$INSTDIR\hotplug.ps1"
        DeleteRegValue HKLM "${ARP}" "HeartbeatRecovery"
        !insertmacro HotplugTask "-Remove"
    ${EndIf}
    SetOutPath "$INSTDIR"
    File "..\bin\Ws73eUsb.dll"
    File "..\bin\ws73e.exe"
    File "..\bin\ws73e.exe.sha256"
    File "..\bin\Ws73eHotplug.exe"
    File "install.ps1"
    File "hotplug.ps1"
    File "Bind.cs"
    File "..\..\firmware\ws73e\ws73.bin"
    File "..\..\firmware\ws73e\btc_cali.bin"
    File "..\..\firmware\ws73e\wifi_cali.bin"
    File "..\..\firmware\ws73e\SHA256SUMS"
    File "..\..\LICENSE"
    SetOutPath "$INSTDIR\factory"
    File "..\..\firmware\factory\ws73e\ws73.bin"
    File "..\..\firmware\factory\ws73e\wifi_cali.bin"
    File "..\..\firmware\factory\ws73e\btc_cali.bin"
    File "..\..\firmware\factory\ws73e\SHA256SUMS"
    SetOutPath "$INSTDIR"
    ${If} $CheckOnly != ""
        Call Configure
        ${If} $0 == 0
            SetErrorLevel 0
        ${Else}
            SetErrorLevel 1
        ${EndIf}
        SetOutPath "$TEMP"
        Quit
    ${EndIf}
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    WriteRegStr HKLM "${ARP}" "DisplayName" "${APP} (x64)"
    WriteRegStr HKLM "${ARP}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKLM "${ARP}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
    WriteRegDWORD HKLM "${ARP}" "NoModify" 1
    WriteRegDWORD HKLM "${ARP}" "NoRepair" 1

    DetailPrint "正在检测设备、绑定 WinUSB 并检查控制器…"
    Call Configure
    ; Keep recovery available even if a connected device failed its probe.
    DetailPrint "正在配置 WS73E 热插拔自动恢复…"
    !insertmacro HotplugTask ""
    WriteRegDWORD HKLM "${ARP}" "HeartbeatRecovery" 1
    ${If} $0 == 0
        StrCpy $ResultText "驱动已安装，BLE 和星闪控制器自检通过。$\r$\n$\r$\n工具和固件位于 $INSTDIR。应用通过 Ws73eUsb.dll 使用模组，系统蓝牙设置不会显示独立的 WS73E 控制器。"
    ${ElseIf} $0 == 2
        StrCpy $ResultText "已将工具和固件安装到 $INSTDIR。$\r$\n$\r$\n未检测到 WS73E。已启用热插拔自动恢复，插入模组后请等待几秒。"
        SetErrorLevel 2
    ${Else}
        DetailPrint "设备配置失败（$0）。请关闭占用设备的程序，检查 USB 连接和上方错误信息，再重新运行安装程序。"
        SetErrorLevel 1
        Abort
    ${EndIf}
SectionEnd

Section "Uninstall"
    SetRegView 64
    ${If} ${FileExists} "$INSTDIR\hotplug.ps1"
        DeleteRegValue HKLM "${ARP}" "HeartbeatRecovery"
        !insertmacro HotplugTask "-Remove"
    ${EndIf}
    Delete "$INSTDIR\hotplug.ps1"
    Delete "$INSTDIR\Ws73eUsb.dll"
    Delete "$INSTDIR\ws73e.exe"
    Delete "$INSTDIR\ws73e.exe.sha256"
    Delete "$INSTDIR\Ws73eHotplug.exe"
    Delete "$INSTDIR\install.ps1"
    Delete "$INSTDIR\Bind.cs"
    Delete "$INSTDIR\ws73.bin"
    Delete "$INSTDIR\btc_cali.bin"
    Delete "$INSTDIR\wifi_cali.bin"
    Delete "$INSTDIR\SHA256SUMS"
    Delete "$INSTDIR\factory\ws73.bin"
    Delete "$INSTDIR\factory\wifi_cali.bin"
    Delete "$INSTDIR\factory\btc_cali.bin"
    Delete "$INSTDIR\factory\SHA256SUMS"
    RMDir "$INSTDIR\factory"
    Delete "$INSTDIR\LICENSE"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"
    DeleteRegKey HKLM "Software\WS73E\Hotplug"
    DeleteRegKey /ifempty HKLM "Software\WS73E"
    DeleteRegKey HKLM "${ARP}"
SectionEnd
