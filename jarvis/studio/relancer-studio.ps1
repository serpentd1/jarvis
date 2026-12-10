# Réinstalle JarvisStudio puis le relance. À lancer DÉTACHÉ (c'est lui qui ferme Studio, donc l'agent qui l'appelle) :
#   Start-Process powershell -WindowStyle Hidden -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-File','<racine>\jarvis\studio\relancer-studio.ps1'
# Étapes : attendre -Attente secondes, fermer Studio proprement (WM_CLOSE), copier l'ancien exe en .old, copier le nouveau, relancer.
param(
    [int]$Attente = 8,
    [string]$Exe = '',   # défaut : target\release\JarvisStudio.exe à côté de ce script
    [string]$Dest = ''   # défaut : %LOCALAPPDATA%\Programs\Jarvis\JarvisStudio.exe
)
$racine = Split-Path -Parent $PSCommandPath
if (-not $Exe) { $Exe = Join-Path $racine 'target\release\JarvisStudio.exe' }
if (-not $Dest) { $Dest = Join-Path $env:LOCALAPPDATA 'Programs\Jarvis\JarvisStudio.exe' }
$journal = Join-Path $env:APPDATA 'Jarvis\studio\relance.log'
function Ecrire-Journal([string]$t) { try { Add-Content -Path $journal -Value ("{0:HH:mm:ss} {1}" -f (Get-Date), $t) -Encoding UTF8 } catch {} }

if (-not (Test-Path $Exe)) { Ecrire-Journal "exe introuvable : $Exe"; exit 2 }
Start-Sleep -Seconds $Attente

# fermeture propre (WM_CLOSE) de la copie installée ; arret force seulement si elle ne part pas en 30 s
$procs = @(Get-Process JarvisStudio -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $Dest })
foreach ($p in $procs) { [void]$p.CloseMainWindow() }
foreach ($p in $procs) {
    if (-not $p.WaitForExit(30000)) { Ecrire-Journal "fermeture trop lente, arret force du pid $($p.Id)"; Stop-Process -Id $p.Id -Force }
}

# copie (réessaie un moment : Windows peut garder l'exe verrouillé quelques secondes)
$ok = $false
for ($i = 0; $i -lt 20 -and -not $ok; $i++) {
    try {
        if (Test-Path $Dest) { Copy-Item $Dest ($Dest + '.old') -Force -ErrorAction Stop }
        Copy-Item $Exe $Dest -Force -ErrorAction Stop
        $ok = $true
    } catch { Start-Sleep -Seconds 1 }
}
if (-not $ok) { Ecrire-Journal "copie impossible vers $Dest"; exit 3 }
Start-Process -FilePath $Dest -WorkingDirectory (Split-Path -Parent $Dest)
Ecrire-Journal "JarvisStudio reinstalle et relance ($Exe)"
