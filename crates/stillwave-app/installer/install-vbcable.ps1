# Installs the official VB-Cable virtual microphone if it is not present.
# Downloads from the vendor at install time; the installer does not redistribute it.
$ErrorActionPreference = 'Stop'
$log = Join-Path $env:TEMP 'stillwave-vbcable.log'
function Log($m) { Add-Content -Path $log -Value ("{0} {1}" -f (Get-Date -Format s), $m) }
try {
    if (Get-PnpDevice -Class MEDIA -ErrorAction SilentlyContinue | Where-Object { $_.FriendlyName -like 'CABLE*' -or $_.FriendlyName -like '*VB-Audio Virtual Cable*' }) {
        Log 'VB-Cable already present'; exit 0
    }
    $work = Join-Path $env:TEMP ('stillwave-vbc-' + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $work | Out-Null
    $zip = Join-Path $work 'pack.zip'
    [Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
    Invoke-WebRequest -Uri 'https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip' -OutFile $zip -UseBasicParsing -TimeoutSec 120
    Expand-Archive -Path $zip -DestinationPath $work -Force
    $setup = Join-Path $work 'VBCABLE_Setup_x64.exe'
    $sig = Get-AuthenticodeSignature $setup
    if ($sig.Status -ne 'Valid' -or $sig.SignerCertificate.Subject -notlike '*BUREL VINCENT*') { throw "unexpected signature: $($sig.Status) $($sig.SignerCertificate.Subject)" }
    $p = Start-Process -FilePath $setup -ArgumentList '-i','-h' -Wait -PassThru
    Log "setup exit $($p.ExitCode)"
    Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
    exit 0
} catch {
    Log "failed: $_"; exit 1
}
