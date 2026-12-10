#Requires -RunAsAdministrator
param([switch]$Install, [string]$PackageDirectory, [switch]$TrustApprovedPublisher, [switch]$DetachIdleDisplay)
$ErrorActionPreference='Stop'
Add-Type -Path (Join-Path $PSScriptRoot 'virtual_display_native.cs')
if($DetachIdleDisplay){
 if(-not [TunaKvmIddInstall]::Detach()){throw 'Managed display unavailable in this session.'}
 [pscustomobject]@{idle_display_detached=$true}|ConvertTo-Json
 exit 0
}
$existing=@(Get-PnpDevice -Class Display -PresentOnly | Where-Object FriendlyName -eq 'Virtual Display Driver')
if(-not $Install){
 [pscustomobject]@{ready=($existing.Count -eq 1);devices=$existing;secure_boot=(Confirm-SecureBootUEFI);install='Run this script with -Install; official catalog signature must be valid.'}|ConvertTo-Json -Depth 5
 exit 0
}
if($existing.Count){throw 'Managed driver already installed; refusing to replace or duplicate it.'}
$root=Split-Path $PSScriptRoot -Parent
if(-not $PackageDirectory){
 $PackageDirectory=Join-Path $root '.toolchain\vdd_26_12_3'
 New-Item -ItemType Directory -Force $PackageDirectory|Out-Null
 $zip=Join-Path $PackageDirectory 'official.zip'
 Invoke-WebRequest -UseBasicParsing 'https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/download/26.12.3/VirtualDisplayDriver-x64.Driver.Only.zip' -OutFile $zip
 Expand-Archive -LiteralPath $zip -DestinationPath $PackageDirectory -Force
}
$catalog=Join-Path $PackageDirectory 'MttVDD.cat'
$signature=Get-AuthenticodeSignature $catalog
if($signature.Status -ne 'Valid'){throw "Official driver catalog validation failed: $($signature.Status)"}
[pscustomobject]@{signature_status=$signature.Status;signer=$signature.SignerCertificate.Subject;thumbprint=$signature.SignerCertificate.Thumbprint}|ConvertTo-Json
# Opt-in only: exact publisher leaf explicitly approved by the operator.
$publisher="Cert:\LocalMachine\TrustedPublisher\$($signature.SignerCertificate.Thumbprint)"
$addedPublisher=$false
if($TrustApprovedPublisher -and -not(Test-Path $publisher)){
 if($signature.SignerCertificate.Thumbprint -ne '3CF8CF26D8BA266C3A483AB7D26D4A818E317D76'){throw 'Publisher differs from approved certificate.'}
 $certificatePath=Join-Path $PackageDirectory 'validated_publisher.cer'
 [IO.File]::WriteAllBytes($certificatePath,$signature.SignerCertificate.Export([Security.Cryptography.X509Certificates.X509ContentType]::Cert))
 Import-Certificate -FilePath $certificatePath -CertStoreLocation Cert:\LocalMachine\TrustedPublisher|Out-Null
 $addedPublisher=$true
}
# Windows validates the catalog and all covered files again during driver installation.
& pnputil.exe /add-driver (Join-Path $PackageDirectory 'MttVDD.inf') /install
if($LASTEXITCODE -ne 0){if($addedPublisher){Remove-Item $publisher};throw "pnputil failed: $LASTEXITCODE"}
$settings='C:\VirtualDisplayDriver'
if(Test-Path $settings){throw 'Existing third-party driver settings directory; refusing to overwrite.'}
New-Item -ItemType Directory $settings|Out-Null
[xml]$xml=Get-Content (Join-Path $PackageDirectory 'vdd_settings.xml')
$xml.vdd_settings.monitors.count='1'
# Composite the primary cursor into the indirect desktop surface for duplication.
$xml.vdd_settings.cursor.HardwareCursor='false'
$xml.Save((Join-Path $settings 'vdd_settings.xml'))

[TunaKvmIddInstall]::Install((Join-Path $PackageDirectory 'MttVDD.inf'))
$detached=$false
if([Diagnostics.Process]::GetCurrentProcess().SessionId -eq 0){
 # Display APIs see the interactive desktop only from its session, never from sshd Session 0.
 $user=(Get-CimInstance Win32_ComputerSystem).UserName
 if(-not $user){throw 'Driver installed; sign in to Windows, then run -DetachIdleDisplay from that desktop.'}
 $name="TunaKVM-VirtualDisplay-Detach-$PID"
 $action=New-ScheduledTaskAction -Execute powershell.exe -Argument ('-NoProfile -ExecutionPolicy Bypass -File "'+$PSCommandPath+'" -DetachIdleDisplay') -WorkingDirectory $PSScriptRoot
 $principal=New-ScheduledTaskPrincipal -UserId $user -LogonType Interactive -RunLevel Highest
 $settings=New-ScheduledTaskSettingsSet -ExecutionTimeLimit (New-TimeSpan -Seconds 30)
 try{
  Register-ScheduledTask -TaskName $name -Action $action -Principal $principal -Settings $settings|Out-Null
  Start-ScheduledTask $name
  for($i=0;$i -lt 100;$i++){
   Start-Sleep -Milliseconds 200
   $task=Get-ScheduledTask -TaskName $name
   $info=Get-ScheduledTaskInfo -TaskName $name
   if($task.State -ne 'Running' -and $info.LastRunTime.Year -gt 2000){$detached=($info.LastTaskResult -eq 0);break}
  }
 }finally{
  if(Get-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue){
   if((Get-ScheduledTask $name).State -eq 'Running'){Stop-ScheduledTask $name}
   Unregister-ScheduledTask $name -Confirm:$false
  }
 }
}else{
 for($i=0;$i -lt 40;$i++){if([TunaKvmIddInstall]::Detach()){$detached=$true;break};Start-Sleep -Milliseconds 250}
}
if(-not $detached){throw 'Driver installed but interactive idle display could not be detached; takeover not ready.'}
[pscustomobject]@{ready=$true;idle_display_detached=$detached;secure_boot=(Confirm-SecureBootUEFI);catalog_sha256=(Get-FileHash $catalog).Hash;catalog_signer=$signature.SignerCertificate.Subject}|ConvertTo-Json
