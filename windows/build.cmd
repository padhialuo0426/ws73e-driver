@echo off
setlocal
cd /d "%~dp0" || exit /b 1
set "CSC=%SystemRoot%\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
if not exist bin\ (
    mkdir bin || exit /b 1
)
"%CSC%" /nologo /platform:x64 /target:library /out:bin\Ws73eUsb.dll /optimize+ driver\Usb.cs driver\Boot.cs driver\Radio.cs driver\AclFlow.cs driver\Recovery.cs
if errorlevel 1 exit /b 1
"%CSC%" /nologo /platform:x64 /out:bin\ws73e.exe /reference:bin\Ws73eUsb.dll /optimize+ cli\PairTest.cs cli\Stress.cs cli\Program.cs
if errorlevel 1 exit /b 1
"%CSC%" /nologo /platform:x64 /target:winexe /out:bin\Ws73eHotplug.exe /reference:bin\Ws73eUsb.dll /optimize+ installer\Hotplug.cs installer\Bind.cs
if errorlevel 1 exit /b 1
