@echo off
setlocal
cd /d "%~dp0.." || exit /b 1
if not exist bin\ mkdir bin
"%SystemRoot%\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /platform:x64 /out:bin\ConfigurationTest.exe driver\Radio.cs driver\AclFlow.cs tests\Configuration.cs || exit /b 1
bin\ConfigurationTest.exe
