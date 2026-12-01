@echo off
cd /d "%~dp0"
powershell.exe -NoLogo -NoProfile -ExecutionPolicy Bypass -File "%~dp0windows-appx-x64-vm.ps1" > "%~dp0orkworks-appx.log" 2>&1
if errorlevel 1 goto failed
type "%~dp0orkworks-appx.log" > COM1
echo ORKWORKS_APPX_VM_PASS>COM1
exit /b 0
:failed
type "%~dp0orkworks-appx.log" > COM1
echo ORKWORKS_APPX_VM_FAIL>COM1
exit /b 1
