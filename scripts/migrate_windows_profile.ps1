$ErrorActionPreference = 'Stop'
$account = [Security.Principal.WindowsIdentity]::GetCurrent()
if ([Security.Principal.WindowsPrincipal]::new($account).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run this step from a non-elevated PowerShell.'
}
if (Get-Process -Name tunakvm-daemon,tunakvm-desktop-ui -ErrorAction SilentlyContinue) {
    throw 'Exit TunaKVM and stop its service before migration.'
}
$source = Join-Path $env:APPDATA 'TunaKVM'
$dest = Join-Path $env:ProgramData "TunaKVM\users\$($account.User.Value)"
if (!(Test-Path -LiteralPath $dest -PathType Container)) { throw 'Provision this account first.' }
if (Test-Path -LiteralPath "$dest\profile.ready") { Write-Output 'Already migrated'; return }
foreach ($name in 'config.toml','.identity\device.der','.identity\device.key.dpapi') {
    if (!(Test-Path -LiteralPath "$source\$name" -PathType Leaf)) { throw "Missing source file $name" }
}
if (!(Select-String -LiteralPath "$source\config.toml" -Pattern '^\s*identity_dir\s*=\s*["'']\.identity["'']\s*$' -Quiet)) {
    throw 'Non-default identity directory. Manual review required.'
}
# Copy only the state needed by the user worker. Leave the original profile intact.
foreach ($name in 'config.toml','.identity','peers','favorites.json','ui_prefs.json') {
    $path = Join-Path $source $name
    if (!(Test-Path -LiteralPath $path)) { continue }
    $items = @(Get-Item -LiteralPath $path -Force)
    if ($items[0].PSIsContainer) { $items += @(Get-ChildItem -LiteralPath $path -Recurse -Force) }
    if ($items | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }) {
        throw "Refusing to migrate reparse point under $name"
    }
    Copy-Item -LiteralPath $path -Destination $dest -Recurse -Force
    foreach ($item in $items) {
        if (!$item.PSIsContainer) {
            $copy = Join-Path $dest $item.FullName.Substring($source.Length+1)
            if ((Get-FileHash -LiteralPath $copy).Hash -ne (Get-FileHash -LiteralPath $item.FullName).Hash) {
                throw 'Profile verification failed'
            }
        }
    }
}
[void](New-Item -ItemType File -Path "$dest\profile.ready")
Write-Output 'TunaKVM user profile verified.'
