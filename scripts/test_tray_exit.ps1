# Run inside the logged-in user's session with the debug preview fully stopped.
param([Parameter(Mandatory)][string]$PreviewDirectory)
$ErrorActionPreference = 'Stop'
if (Get-Process tunakvm-daemon,tunakvm-desktop-ui -ErrorAction SilentlyContinue) {
    throw 'Close the current preview before running this smoke test'
}
$dir = (Resolve-Path -LiteralPath $PreviewDirectory).Path
$diag = Join-Path $env:LOCALAPPDATA 'TunaKVM\Diagnostics'
$start = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
$ui = Start-Process -FilePath "$dir\tunakvm-desktop-ui.exe" -WorkingDirectory $dir -ArgumentList '--minimized --tray-exit-smoke' -PassThru
if (!$ui.WaitForExit(12000)) { throw 'Menu handler did not exit' }
Start-Sleep -Milliseconds 500
$tray = Get-Content "$diag\tray-exit.jsonl" -Tail 1 | ConvertFrom-Json
if ($tray.pid -ne $ui.Id -or $tray.click_ms -lt $start) { throw 'No matching exit observation' }
$log = Get-ChildItem $diag -Filter 'health*.jsonl' | Sort-Object LastWriteTime -Descending | Select-Object -First 1
$cleanup = Get-Content $log.FullName -Tail 100 | ForEach-Object { $_ | ConvertFrom-Json } |
    Where-Object { $_.event -eq 'input_shutdown' -and $_.ms -ge $start } | Select-Object -Last 1
if (!$cleanup) { throw 'No input cleanup record' }
$elapsed = $cleanup.ms - $tray.click_ms
[PSCustomObject]@{InputMs=$elapsed; NativeUs=$cleanup.elapsed_us; ExitMs=$tray.elapsed_ms; ExitCode=$ui.ExitCode}
if ($elapsed -lt 0 -or $elapsed -gt 50 -or $tray.elapsed_ms -gt 300 -or $ui.ExitCode -ne 0) {
    throw 'Exit missed its time budget'
}
if (Get-Process tunakvm-daemon -ErrorAction SilentlyContinue) { throw 'Daemon still running' }
