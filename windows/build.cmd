@echo off
setlocal
cd /d "%~dp0" || exit /b 1
set "CSC=%SystemRoot%\Microsoft.NET\Framework64\v4.0.30319\csc.exe"
if not exist bin\ (
    mkdir bin || exit /b 1
)
"%CSC%" /nologo /platform:x64 /target:library /out:bin\Ws73eUsb.dll /optimize+ driver\Usb.cs driver\Boot.cs driver\Radio.cs driver\AclFlow.cs driver\Recovery.cs
if errorlevel 1 exit /b 1
set "CLI=%CD%\..\cli-tool"
cargo build --locked --release --manifest-path "%CLI%\Cargo.toml" --target-dir "%CLI%\target" --target x86_64-pc-windows-msvc --bin ws73e || exit /b 1
copy /y "%CLI%\target\x86_64-pc-windows-msvc\release\ws73e.exe" bin\ws73e.exe >nul || exit /b 1
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -Command "$ErrorActionPreference='Stop'; (Get-FileHash -Algorithm SHA256 -LiteralPath 'bin\ws73e.exe').Hash | Set-Content -Encoding Ascii -LiteralPath 'bin\ws73e.exe.sha256'" || exit /b 1
"%CSC%" /nologo /platform:x64 /target:winexe /out:bin\Ws73eHotplug.exe /reference:bin\Ws73eUsb.dll /optimize+ installer\Hotplug.cs installer\Bind.cs
if errorlevel 1 exit /b 1
