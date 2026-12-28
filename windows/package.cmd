@echo off
setlocal
cd /d "%~dp0" || exit /b 1
set "NSIS=makensis.exe"
if exist "%ProgramFiles(x86)%\NSIS\makensis.exe" set "NSIS=%ProgramFiles(x86)%\NSIS\makensis.exe"
call build.cmd || exit /b 1
"%NSIS%" /INPUTCHARSET UTF8 installer\setup.nsi || exit /b 1
echo Created %CD%\bin\WS73E-Setup-x64.exe
