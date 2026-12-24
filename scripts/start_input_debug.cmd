@echo off
setlocal
cd /d "%~dp0"
set "CFG=%APPDATA%\TunaKVM\config.toml"
if not exist "%CFG%" (
  echo Open tunakvm-desktop-ui.exe to set up this PC, then exit from the tray and retry.
  pause
  exit /b 1
)
tasklist /fi "imagename eq tunakvm-daemon.exe" /nh | find /i "tunakvm-daemon.exe" >nul && (
  echo Exit the existing TunaKVM daemon and tray app first.
  pause
  exit /b 2
)
if not exist logs mkdir logs
set "RUN=logs\%COMPUTERNAME%-%RANDOM%"
set "RUST_LOG=info"
echo Physical Ctrl+Alt+F12 releases control. Input disabled after 120s until restart.
echo Log prefix %RUN%
".\tunakvm-daemon.exe" --config "%CFG%" --debug-watchdog-secs 120 1>"%RUN%.jsonl" 2>"%RUN%.stderr.txt"
set "RC=%ERRORLEVEL%"
echo Daemon exited with code %RC%. See %RUN%.stderr.txt
pause
exit /b %RC%
