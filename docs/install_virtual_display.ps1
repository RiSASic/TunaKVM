#Requires -RunAsAdministrator
param([switch]$Install, [string]$PackageDirectory, [switch]$TrustApprovedPublisher, [switch]$ReserveOutput)
$ErrorActionPreference='Stop'
Add-Type -Path (Join-Path $PSScriptRoot 'virtual_display_native.cs')
$interactive = [Diagnostics.Process]::GetCurrentProcess().SessionId -ne 0
$settings = 'C:\VirtualDisplayDriver'
$xmlPath = Join-Path $settings 'vdd_settings.xml'
$publisherPin = '3CF8CF26D8BA266C3A483AB7D26D4A818E317D76'
$outputs = @([TunaKvmIddInstall]::Outputs())
$idle = @($outputs | Where-Object { ($_.flags -band 1) -eq 0 })
$existing=@(Get-PnpDevice -Class Display -PresentOnly | Where-Object FriendlyName -eq 'Virtual Display Driver')
if($ReserveOutput -and $Install){throw 'Choose either a fresh install or a reservation.'}
if(-not $Install -and -not $ReserveOutput){
 [pscustomobject]@{
  ready=($interactive -and $idle.Count -gt 0 -and $existing.Count -eq 1)
  devices=$existing
  interactive=$interactive
  idle_outputs=$idle.Count
  outputs=$outputs
 } | ConvertTo-Json -Depth 5
 exit 0
}
if(-not $interactive){throw 'Run from the signed-in Windows desktop using normal UAC.'}
if($ReserveOutput){
 if($existing.Count -ne 1 -or $existing[0].Status -ne 'OK'){throw 'Expected one working MttVDD adapter.'}
 if($idle.Count -gt 0){throw 'A spare output is already available.'}
 $driver = @(Get-CimInstance Win32_PnPSignedDriver | Where-Object DeviceID -eq $existing[0].InstanceId)
 if($driver.Count -ne 1 -or $driver[0].DriverVersion -ne '26.12.3.103'){throw 'Unverified MttVDD version.'}
 $package = Get-WindowsDriver -Online -Driver $driver[0].InfName
 $inf = $package.OriginalFileName
 if((Split-Path $inf -Leaf) -ne 'MttVDD.inf'){throw 'Unexpected adapter package.'}
 $cat = Get-AuthenticodeSignature (Join-Path (Split-Path $inf) 'MttVDD.cat')
 if($cat.Status -ne 'Valid' -or $cat.SignerCertificate.Thumbprint -ne $publisherPin){throw 'Unverified installed publisher.'}
 foreach($path in @($settings,$xmlPath)){
  if((Get-Item -LiteralPath $path).Attributes -band [IO.FileAttributes]::ReparsePoint){throw 'Unexpected settings link.'}
 }
 $doc = New-Object System.Xml.XmlDocument
 $doc.XmlResolver = $null
 $doc.PreserveWhitespace = $true
 $doc.Load($xmlPath)
 $count = $doc.SelectSingleNode('/vdd_settings/monitors/count')
 if($null -eq $count -or $count.InnerText -ne '1'){throw 'Only the one-output configuration is supported for expansion.'}
 $backup = $xmlPath+'.'+[guid]::NewGuid().ToString('N')+'.bak'
 $tmp = $backup+'.tmp'
 $count.InnerText = '2'
 $doc.Save($tmp)
 [IO.File]::Replace($tmp,$xmlPath,$backup)
 [pscustomobject]@{ready=$false;backup=$backup;requires_restart=$true;message='After restart verify the two outputs. Disconnect only the newly added output in Windows Display Settings if both are attached.'} | ConvertTo-Json
 exit 0
}
if($existing.Count -or $outputs.Count){throw 'Existing display driver detected. Refusing to replace it.'}
if(Test-Path $settings){throw 'Existing driver settings directory. Refusing to overwrite it.'}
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
if($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Thumbprint -ne $publisherPin){throw "Official driver catalog validation failed: $($signature.Status)"}
[pscustomobject]@{signature_status=$signature.Status;signer=$signature.SignerCertificate.Subject;thumbprint=$signature.SignerCertificate.Thumbprint}|ConvertTo-Json
# Opt-in only: exact publisher leaf explicitly approved by the operator.
$publisher="Cert:\LocalMachine\TrustedPublisher\$($signature.SignerCertificate.Thumbprint)"
$addedPublisher=$false
if($TrustApprovedPublisher -and -not(Test-Path $publisher)){
 $certificatePath=Join-Path $PackageDirectory 'validated_publisher.cer'
 [IO.File]::WriteAllBytes($certificatePath,$signature.SignerCertificate.Export([Security.Cryptography.X509Certificates.X509ContentType]::Cert))
 Import-Certificate -FilePath $certificatePath -CertStoreLocation Cert:\LocalMachine\TrustedPublisher|Out-Null
 $addedPublisher=$true
}
# Windows validates the catalog and all covered files again during driver installation.
& pnputil.exe /add-driver (Join-Path $PackageDirectory 'MttVDD.inf') /install
if($LASTEXITCODE -ne 0){if($addedPublisher){Remove-Item $publisher};throw "pnputil failed: $LASTEXITCODE"}
if(Test-Path $settings){throw 'Existing third-party driver settings directory; refusing to overwrite.'}
New-Item -ItemType Directory $settings|Out-Null
[xml]$xml=Get-Content (Join-Path $PackageDirectory 'vdd_settings.xml')
$xml.vdd_settings.monitors.count='1'
# Composite the primary cursor into the indirect desktop surface for duplication.
$xml.vdd_settings.cursor.HardwareCursor='false'
$xml.Save((Join-Path $settings 'vdd_settings.xml'))

[TunaKvmIddInstall]::Install((Join-Path $PackageDirectory 'MttVDD.inf'))
$detached=$false
for($i=0;$i -lt 40;$i++){
 if([TunaKvmIddInstall]::DetachNewOutput()){$detached=$true;break}
 Start-Sleep -Milliseconds 250
}
if(-not $detached){throw 'Driver installed but interactive idle display could not be detached; takeover not ready.'}
[pscustomobject]@{ready=$true;idle_display_detached=$detached;secure_boot=(Confirm-SecureBootUEFI);catalog_sha256=(Get-FileHash $catalog).Hash;catalog_signer=$signature.SignerCertificate.Subject}|ConvertTo-Json
