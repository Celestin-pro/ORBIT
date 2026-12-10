<#
.SYNOPSIS
    Construit les deux installeurs ORBIT :
      installeur\sortie\ORBIT-Recepteur-Setup.exe   (PC portable : appli + lecteur + pont)
      installeur\sortie\ORBIT-Hote-Setup.exe        (PC fixe : agent + orbit-sender)

.DESCRIPTION
    Utilisé tel quel par GitHub Actions (.github/workflows/installeurs.yml). Pour le lancer à
    la main sur un PC Windows, il faut :
      - scripts\setup.ps1 déjà passé (SDL3 + FFmpeg LGPL dans third_party, .cargo\config.toml) ;
      - Python 3.12 64 bits dans le PATH (python.org), Node.js LTS, Inno Setup 6.

    Étapes :
      1. cargo build --release : orbit-player (racine) et orbit-sender (crates/) ;
      2. regroupement des exe avec les seules DLL dont ils ont besoin, puis test de démarrage
         (`--help`) : une DLL manquante fait échouer la construction ;
      3. deux Python embarqués (installeur\python-embarque.ps1) : pont du portable, agent du fixe ;
      4. appli Tauri + installeur NSIS (tauri build, avec tauri.installeur.conf.json) ;
      5. installeur Inno Setup du fixe (installeur\hote.iss).

.PARAMETER Version
    Numéro affiché par les installeurs. Par défaut : celui de orbit/src-tauri/tauri.conf.json.
#>
[CmdletBinding()]
param(
    [string] $Version
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$Racine = Split-Path -Parent $PSScriptRoot
$Sortie = Join-Path $PSScriptRoot 'sortie'
$PaquetTauri = Join-Path $Racine 'orbit\src-tauri\paquet'
$PaquetHote = Join-Path $Sortie 'hote'
$Release = Join-Path $Racine 'target\release'
$Ffmpeg = Join-Path $Racine 'third_party\ffmpeg'
$Sdl = Join-Path $Racine 'third_party\sdl3'

if (-not $Version) {
    $Version = (Get-Content (Join-Path $Racine 'orbit\src-tauri\tauri.conf.json') -Raw | ConvertFrom-Json).version
}

function Write-Etape([string] $Texte) { Write-Host "`n=== $Texte ===" -ForegroundColor Cyan }

function Invoke-Commande {
    param([string] $Exe, [string[]] $Arguments)
    & $Exe @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Exe $($Arguments -join ' ') : code $LASTEXITCODE" }
}

# Copie un exe et ses DLL (motifs FFmpeg/SDL) dans $Dest, puis vérifie qu'il démarre.
function New-DossierExe {
    param([string] $Exe, [string[]] $Dll, [string] $Dest)
    New-Item -ItemType Directory -Force -Path $Dest | Out-Null
    Copy-Item (Join-Path $Release $Exe) $Dest
    foreach ($motif in $Dll) {
        $trouves = @(Get-ChildItem $Release -Filter $motif)
        if ($trouves.Count -eq 0) { throw "DLL introuvable dans target\release : $motif" }
        $trouves | Copy-Item -Destination $Dest
    }
    # Test de démarrage : Windows charge toutes les DLL avant main(). S'il en manque une,
    # le code de sortie est 0xC0000135 (-1073741515) au lieu de 0.
    & (Join-Path $Dest $Exe) --help | Out-Null
    if ($LASTEXITCODE -ne 0) {
        throw "$Exe ne démarre pas depuis $Dest (code $LASTEXITCODE) : DLL manquante ?"
    }
    Write-Host "  $Exe + $($Dll.Count) DLL : démarre correctement" -ForegroundColor Green
}

Write-Host "Construction des installeurs ORBIT $Version" -ForegroundColor White
foreach ($d in @($Sortie, $PaquetTauri)) {
    if (Test-Path $d) { Remove-Item -Recurse -Force $d }
    New-Item -ItemType Directory -Force -Path $d | Out-Null
}

# ---------------------------------------------------------------------------
Write-Etape '1. Compilation Rust (orbit-player, orbit-sender)'
Push-Location $Racine
try {
    Invoke-Commande cargo @('build', '--release', '--locked', '-p', 'orbit-player', '-p', 'orbit-sender')
}
finally { Pop-Location }

# ---------------------------------------------------------------------------
Write-Etape '2. Exécutables et DLL'
# FFmpeg : seulement les bibliothèques utilisées (pas avfilter, avdevice, swscale...).
New-DossierExe -Exe 'orbit-player.exe' -Dest (Join-Path $PaquetTauri 'player') `
    -Dll @('SDL3.dll', 'avcodec-*.dll', 'avformat-*.dll', 'avutil-*.dll', 'swresample-*.dll')
New-DossierExe -Exe 'orbit-sender.exe' -Dest (Join-Path $PaquetHote 'orbit-sender') `
    -Dll @('avcodec-*.dll', 'avutil-*.dll', 'swresample-*.dll')

# Licences distribuées avec les binaires (FFmpeg LGPL, SDL3 zlib, liste des dépendances).
$licences = Join-Path $PaquetTauri 'licences'
New-Item -ItemType Directory -Force -Path $licences | Out-Null
Copy-Item (Join-Path $Ffmpeg 'LICENSE.txt') (Join-Path $licences 'FFmpeg-LGPL.txt')
$licenceSdl = @(Get-ChildItem $Sdl -Filter 'LICENSE*' -Recurse | Select-Object -First 1)
if ($licenceSdl.Count -gt 0) { Copy-Item $licenceSdl[0].FullName (Join-Path $licences 'SDL3-zlib.txt') }
Copy-Item (Join-Path $Racine 'THIRD_PARTY.md') $licences
Copy-Item (Join-Path $PSScriptRoot 'LISEZMOI-licences.txt') (Join-Path $licences 'LISEZMOI.txt')
Copy-Item $licences (Join-Path $PaquetHote 'licences') -Recurse
# Le fixe n'a pas SDL3
Remove-Item (Join-Path $PaquetHote 'licences\SDL3-zlib.txt') -ErrorAction SilentlyContinue
Copy-Item (Join-Path $Ffmpeg 'LICENSE.txt') (Join-Path $PaquetHote 'orbit-sender\LICENSE-FFmpeg.txt')

# ---------------------------------------------------------------------------
Write-Etape '3. Python embarqués'
& (Join-Path $PSScriptRoot 'python-embarque.ps1') -Destination (Join-Path $PaquetTauri 'python') `
    -Requirements (Join-Path $Racine 'orbit\bridge\requirements.txt') `
    -Verifier @('fastapi', 'uvicorn', 'zeroconf', 'spake2', 'sounddevice')
& (Join-Path $PSScriptRoot 'python-embarque.ps1') -Destination (Join-Path $PaquetHote 'python') `
    -Requirements (Join-Path $PSScriptRoot 'requirements-hote.txt') `
    -Verifier @('fastapi', 'uvicorn', 'zeroconf', 'cryptography', 'spake2', 'psutil',
                'pyaudiowpatch', 'numpy', 'tkinter')

# Fichiers de l'agent : tout le dossier host\ (sauf l'ancien script d'installation à la main)
Get-ChildItem (Join-Path $Racine 'host') -Filter '*.py' | Copy-Item -Destination $PaquetHote
Copy-Item (Join-Path $PSScriptRoot 'hote-config.ps1') $PaquetHote

# Vérification : le Python embarqué du fixe doit pouvoir importer l'agent (et ses modules).
Push-Location $PaquetHote
try {
    Invoke-Commande (Join-Path $PaquetHote 'python\python.exe') @('-s', '-c',
        'import ast, pathlib; ast.parse(pathlib.Path("agent.py").read_text("utf-8")); import art, games, security, protocol; print("agent : modules OK")')
}
finally { Pop-Location }

# ---------------------------------------------------------------------------
Write-Etape '4. Appli Tauri + installeur du portable (NSIS)'
Push-Location (Join-Path $Racine 'orbit')
try {
    # @tauri-apps/api doit rester sur la même version mineure que la crate tauri de
    # src-tauri/Cargo.lock (sinon `tauri build` refuse) : d'où le « ~2.12.0 » de package.json.
    Invoke-Commande npm @('install', '--no-audit', '--no-fund')
    Invoke-Commande npx @('tauri', 'build', '--config', 'src-tauri/tauri.installeur.conf.json')
}
finally { Pop-Location }
$nsis = @(Get-ChildItem (Join-Path $Racine 'orbit\src-tauri\target\release\bundle\nsis') -Filter '*-setup.exe')
if ($nsis.Count -ne 1) { throw "installeur NSIS introuvable (ou plusieurs) : $($nsis.FullName)" }
Copy-Item $nsis[0].FullName (Join-Path $Sortie 'ORBIT-Recepteur-Setup.exe')

# ---------------------------------------------------------------------------
Write-Etape '5. Installeur du PC fixe (Inno Setup)'
$iscc = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'
if (-not (Test-Path $iscc)) {
    $cmd = Get-Command iscc.exe -ErrorAction SilentlyContinue
    if ($cmd) { $iscc = $cmd.Source } else { throw 'Inno Setup 6 introuvable (winget install JRSoftware.InnoSetup)' }
}
Invoke-Commande $iscc @("/DVersion=$Version", (Join-Path $PSScriptRoot 'hote.iss'))

# ---------------------------------------------------------------------------
Write-Etape 'Résultat'
Get-ChildItem $Sortie -Filter '*.exe' | ForEach-Object {
    Write-Host ("  {0}  ({1:N0} Mo)" -f $_.Name, ($_.Length / 1MB)) -ForegroundColor Green
}
