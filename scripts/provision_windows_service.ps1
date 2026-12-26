#Requires -RunAsAdministrator
# Run from Windows PowerShell 5.1 as the account that owns the existing pairing.
$ErrorActionPreference = 'Stop'
$base = Join-Path $env:ProgramData 'TunaKVM'
$key = 'HKLM:\SOFTWARE\TunaKVM'
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$source = Join-Path $env:APPDATA 'TunaKVM'
if (Get-Process -Name tunakvm-daemon,tunakvm-desktop-ui -ErrorAction SilentlyContinue) {
    throw 'Exit TunaKVM and stop its service before provisioning.'
}
if (!(Test-Path -LiteralPath "$source\config.toml" -PathType Leaf)) {
    throw 'Initialize this account in the desktop app before provisioning.'
}
function New-TunaDirectory([string]$Path, [bool]$Private) {
    $acl = New-Object Security.AccessControl.DirectorySecurity
    $acl.SetAccessRuleProtection($true, $false)
    $acl.SetOwner([Security.Principal.SecurityIdentifier]'S-1-5-32-544')
    $rights = @{'S-1-5-18'='FullControl';'S-1-5-32-544'='FullControl'}
    if ($Private) { $rights[$sid]='Modify' } else { $rights['S-1-5-32-545']='ReadAndExecute' }
    foreach ($who in $rights.Keys) {
        $rule = [Security.AccessControl.FileSystemAccessRule]::new(
            [Security.Principal.SecurityIdentifier]$who, $rights[$who], 'ContainerInherit,ObjectInherit', 'None','Allow')
        $acl.AddAccessRule($rule)
    }
    if (Test-Path -LiteralPath $Path) { throw "Refusing to reuse existing directory: $Path" }
    [void][IO.Directory]::CreateDirectory($Path, $acl)
    $item = Get-Item -LiteralPath $Path -Force
    $actual = Get-Acl -LiteralPath $Path
    if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or
        $actual.GetOwner([Security.Principal.SecurityIdentifier]).Value -ne 'S-1-5-32-544' -or
        $actual.GetSecurityDescriptorSddlForm('Access') -ne $acl.GetSecurityDescriptorSddlForm('Access')) {
        throw "Directory security mismatch: $Path"
    }
}
if ((Get-ItemProperty -Path $key -Name Provisioned -ErrorAction SilentlyContinue).Provisioned -ne 1) {
    New-TunaDirectory $base $false
    New-TunaDirectory "$base\users" $false
    New-TunaDirectory "$base\logs" $false
    [void](New-Item -Path $key -Force)
    [void](New-ItemProperty -Path $key -Name Provisioned -PropertyType DWord -Value 1)
}
$dest = "$base\users\$sid"
if (Test-Path -LiteralPath "$dest\profile.ready") { Write-Output 'Already provisioned'; return }
New-TunaDirectory "$base\logs\$sid" $true
New-TunaDirectory $dest $true
Write-Output 'Run migrate_windows_profile.ps1 from a non-elevated shell as the pairing owner.'
